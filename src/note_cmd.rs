//! `libellus_note` and `libellus_resolve`, one at a time or in a batch.
//!
//! Each item of a batch is checked before anything is written. A bad item
//! is refused alone: the good items are written in order, and the reply
//! opens with `partial` and lists each refused item under `refused` (its
//! index, the start of its text, the reason and the limit it broke), so
//! only those are sent again. When every item is bad, nothing is written
//! and the call fails naming each. An array that does not fit (over 50
//! items) refuses the call. A write that fails part way stops the batch,
//! and the error names the items already written.
//!
//! A new open question is compared with the agent's open questions; the
//! reply names any that look the same (`similar`), so the writer can
//! resolve one. Nothing is dropped or merged on write.
//!
//! A summary over 200 characters is not a refusal: it is cut at the end of
//! a word, the whole text becomes the body's first paragraph, and the reply
//! warns. A note can name the notes it `supersedes`; they are retired in the
//! same call (marked replaced, out of the brief, still readable by id). A
//! `context` note is the agent's one state slot: writing one retires every
//! older state note of that agent in the same call. A batch with two or more
//! `context` items writes them as plain context notes, as 1.8 did, and warns.
//! A `context` item tagged `from-compact` (a compaction line from Mem-Harness
//! 0.11 or older) is written as a `finding` and never takes the slot.

use crate::fsx;
use crate::json::Value;
use crate::note::{self, Note};
use crate::store::{Locked, Store};
use crate::tool::{field, field_list, field_str, Args, MAX_STRING};

/// Most notes or resolves in one call.
pub const MAX_BATCH: usize = 50;

/// Said once per call that wrote a compaction line as a finding.
const COMPACT_WARNING: &str = "a context note tagged from-compact is a compaction line, not a state: written as a finding, no state slot taken, nothing retired. To write your state, send a context note without that tag.";

/// Characters of an item's text quoted back in a refusal.
const START_CHARS: usize = 60;

/// One note to write, checked.
struct NewNote {
    id: Option<String>,
    kind: String,
    status: String,
    summary: String,
    body: String,
    evidence: Vec<String>,
    tags: Vec<String>,
    lane: Option<String>,
    /// Notes this one replaces, retired after it is written.
    supersedes: Vec<String>,
    /// Optional validated FailureCapsule for `kind: dead-end` notes.
    capsule: Option<crate::capsule::FailureCapsule>,
    /// Characters of the summary as sent, when it was cut to fit.
    cut_from: Option<usize>,
    /// A `context` item tagged `from-compact`: a compaction line from an
    /// older Mem-Harness, written as a `finding`, never a state.
    from_compact: bool,
}

impl NewNote {
    /// The warning for a compaction line written as a finding.
    fn compact_warning(&self) -> Option<String> {
        self.from_compact.then(|| COMPACT_WARNING.to_string())
    }

    /// The warning for a summary cut to fit.
    fn cut_warning(&self) -> Option<String> {
        self.cut_from.map(|n| {
            format!(
                "summary was {n} characters, over {}: cut at a word end; the whole text opens the body",
                note::MAX_SUMMARY
            )
        })
    }
}

/// A batch item refused before anything was written.
struct Refused {
    index: usize,
    /// The note id, for a resolve item.
    id: Option<String>,
    /// The start of the item's text (summary or outcome).
    start: String,
    reason: String,
}

impl Refused {
    fn new(index: usize, id: Option<&str>, text: Option<&str>, reason: String) -> Refused {
        Refused {
            index,
            id: id.map(str::to_string),
            start: crate::text::clip(text.unwrap_or_default(), START_CHARS),
            reason,
        }
    }

    /// The limit the item broke, when it broke one.
    fn limit(&self) -> Option<usize> {
        if self
            .reason
            .contains(&format!("longer than {} characters", note::MAX_SUMMARY))
        {
            Some(note::MAX_SUMMARY)
        } else if self
            .reason
            .contains(&format!("longer than {MAX_STRING} bytes"))
        {
            Some(MAX_STRING)
        } else {
            None
        }
    }

    fn to_value(&self) -> Value {
        let mut p = vec![("index", Value::uint(self.index as u64))];
        if let Some(id) = &self.id {
            p.push(("id", Value::str(id)));
        }
        p.push(("start", Value::str(&self.start)));
        p.push(("reason", Value::str(&self.reason)));
        if let Some(limit) = self.limit() {
            p.push(("limit", Value::uint(limit as u64)));
        }
        Value::obj(p)
    }

    /// `notes[2] "The owner noted...": reason`
    fn line(&self, what: &str) -> String {
        let label = match &self.id {
            Some(id) if !id.is_empty() => format!(" (id {id})"),
            _ => String::new(),
        };
        format!(
            "{what}[{}]{label} \"{}\": {}",
            self.index, self.start, self.reason
        )
    }
}

/// The reply's opening line for a batch with refused items.
fn partial_line(verb: &str, done: usize, total: usize, what: &str, refused: usize) -> String {
    format!(
        "{verb} {done} of {total} {what}; {refused} refused and NOT written (see refused). Send only those again, fixed."
    )
}

const SINGLE: &[&str] = &[
    "kind",
    "summary",
    "body",
    "id",
    "status",
    "evidence",
    "tags",
    "lane",
    "supersedes",
    "capsule",
];

pub fn add(a: &Args) -> Result<Value, String> {
    let (store, created) = Store::open_or_create_with(&a.root_opts())?;
    let reply = add_in(&store, a);
    crate::store::say_created(reply, &store, created)
}

fn add_in(store: &Store, a: &Args) -> Result<Value, String> {
    let agent = a.str("agent").unwrap_or_default();
    let notes_dir = store.notes_dir(agent)?;
    let Some(items) = a.objects("notes") else {
        let kind = a
            .str("kind")
            .ok_or("missing required argument: kind (or pass notes, a batch)")?;
        let summary = a
            .str("summary")
            .ok_or("missing required argument: summary (or pass notes, a batch)")?;
        let new = check_new(
            kind,
            a.str("status"),
            summary,
            a.str("body"),
            a.str("id"),
            a.list("evidence").iter().map(|s| s.to_string()).collect(),
            a.list("tags").iter().map(|s| s.to_string()).collect(),
            a.str("lane"),
            a.list("supersedes").iter().map(|s| s.to_string()).collect(),
            a.get("capsule"),
        )?;
        check_supersedes(store, agent, &new)?;
        let mut likeness = Likeness::new(store, agent, std::slice::from_ref(&new));
        let seq = crate::seq::alloc_seqs(store, agent, 1)?;
        let (id, status, stamp) = write_new(&notes_dir, agent, &new, seq, &fsx::now_iso())?;
        likeness.check(&id, &new);
        let mut after = After::default();
        after.warnings.extend(new.cut_warning());
        after.warnings.extend(new.compact_warning());
        after.retire_named(store, agent, &id, &new, "");
        if new.kind == "context" {
            after.retire_states(store, agent, &id);
        }
        let mut pairs = vec![
            ("ref".to_string(), Value::String(note::note_ref(agent, &id))),
            ("id".to_string(), Value::String(id)),
            ("kind".to_string(), Value::String(new.kind)),
            ("status".to_string(), Value::String(status)),
            ("stamp".to_string(), Value::String(stamp)),
        ];
        likeness.add_to(&mut pairs, &mut after.warnings);
        after.add_to(&mut pairs);
        return Ok(Value::Object(pairs));
    };
    if let Some(extra) = SINGLE.iter().find(|k| a.has(k)) {
        return Err(format!(
            "pass either notes (a batch) or one note's fields, not both: {extra} was given with notes"
        ));
    }
    if items.is_empty() {
        return Err("notes is empty; pass at least one note".into());
    }
    let mut batch: Vec<NewNote> = Vec::new();
    let mut at: Vec<usize> = Vec::new();
    let mut refused = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let made = crate::tool::check_item(crate::tools::NOTE_FIELDS, item)
            .and_then(|()| {
                check_new(
                    field_str(item, "kind").unwrap_or_default(),
                    field_str(item, "status"),
                    field_str(item, "summary").unwrap_or_default(),
                    field_str(item, "body"),
                    field_str(item, "id"),
                    field_list(item, "evidence").unwrap_or_default(),
                    field_list(item, "tags").unwrap_or_default(),
                    field_str(item, "lane"),
                    field_list(item, "supersedes").unwrap_or_default(),
                    field(item, "capsule"),
                )
            })
            .and_then(|n| {
                check_supersedes(store, agent, &n)?;
                if let Some(id) = &n.id {
                    if batch.iter().any(|o| o.id.as_deref() == Some(id)) {
                        return Err(format!("id \"{id}\" appears twice in this batch"));
                    }
                    let path = note::note_path(store, agent, id)?;
                    if fsx::path_exists_nofollow(&path) {
                        return Err(format!(
                            "note \"{id}\" already exists. Read it with libellus_get, or pass a new id."
                        ));
                    }
                }
                Ok(n)
            });
        match made {
            Ok(n) => {
                batch.push(n);
                at.push(i);
            }
            Err(e) => refused.push(Refused::new(i, None, summary_text(item), e)),
        }
    }
    if batch.is_empty() {
        return Err(format!(
            "nothing written: {} of {} notes are invalid. {}",
            refused.len(),
            items.len(),
            lines("notes", &refused)
        ));
    }
    let mut likeness = Likeness::new(store, agent, &batch);
    let first = crate::seq::alloc_seqs(store, agent, batch.len() as u64)?;
    let mut written = Vec::new();
    let mut rows = Vec::new();
    let mut after = After::default();
    let mut state: Option<String> = None;
    // One stamp for the whole batch: its items are one moment, so the brief
    // never counts them as later than the batch's own state.
    let at_batch = fsx::now_iso();
    // A state is one thing: only a batch with exactly one context item
    // writes a state. Several are plain context notes, as in 1.8. (Items
    // tagged from-compact are already findings here: see `check_new`.)
    let states = batch.iter().filter(|n| n.kind == "context").count();
    for (i, new) in batch.iter().enumerate() {
        match write_new(&notes_dir, agent, new, first + i as u64, &at_batch) {
            Ok((id, _, stamp)) => {
                likeness.check(&id, new);
                let label = format!("notes[{}]: ", at[i]);
                if let Some(w) = new.cut_warning() {
                    after.warnings.push(format!("{label}{w}"));
                }
                after.retire_named(store, agent, &id, new, &label);
                if new.kind == "context" && states == 1 {
                    state = Some(id.clone());
                }
                rows.push(Value::obj(vec![
                    ("id", Value::str(&id)),
                    ("ref", Value::String(note::note_ref(agent, &id))),
                    ("stamp", Value::String(stamp)),
                ]));
                written.push(id);
            }
            Err(e) => {
                let stop = Stop {
                    what: "notes",
                    verb: "written",
                    total: items.len(),
                };
                return Err(stop.message(&written, at[i], &at[i + 1..], &refused, &e));
            }
        }
    }
    let mut pairs = Vec::new();
    if !refused.is_empty() {
        pairs.push((
            "partial".to_string(),
            Value::String(partial_line(
                "wrote",
                written.len(),
                items.len(),
                "notes",
                refused.len(),
            )),
        ));
    }
    pairs.push(("written".to_string(), Value::uint(written.len() as u64)));
    pairs.push((
        "ids".to_string(),
        Value::Array(written.into_iter().map(Value::String).collect()),
    ));
    pairs.push(("notes".to_string(), Value::Array(rows)));
    if !refused.is_empty() {
        pairs.push((
            "refused".to_string(),
            Value::Array(refused.iter().map(Refused::to_value).collect()),
        ));
    }
    if let Some(id) = state {
        after.retire_states(store, agent, &id);
    }
    if batch.iter().any(|n| n.from_compact) {
        after.warnings.push(COMPACT_WARNING.to_string());
    }
    if states > 1 {
        after.warnings.push(format!(
            "{states} context notes in one batch: none took the state slot and nothing was retired. To write your state, send one context note (alone, or as the only context item of a batch)."
        ));
    }
    likeness.add_to(&mut pairs, &mut after.warnings);
    after.add_to(&mut pairs);
    Ok(Value::Object(pairs))
}

/// Every id a new note `supersedes` must be one of the agent's notes.
fn check_supersedes(store: &Store, agent: &str, n: &NewNote) -> Result<(), String> {
    for id in &n.supersedes {
        if !note::valid_note_id(id) {
            return Err(format!(
                "supersedes: invalid id \"{}\"",
                crate::text::clip(id, 60)
            ));
        }
        if n.id.as_deref() == Some(id.as_str()) {
            return Err(format!("supersedes names the note itself (\"{id}\")"));
        }
        note::load_one(store, agent, id).map_err(|e| format!("supersedes: {e}"))?;
    }
    Ok(())
}

/// What a note call did after writing: the notes it retired and its
/// warnings.
#[derive(Default)]
struct After {
    retired: Vec<String>,
    warnings: Vec<String>,
}

impl After {
    /// Retire the notes `new` (written as `by`) names in `supersedes`.
    fn retire_named(&mut self, store: &Store, agent: &str, by: &str, new: &NewNote, label: &str) {
        for id in &new.supersedes {
            match retire(store, agent, id, by) {
                Ok(true) => self.retired.push(id.clone()),
                Ok(false) => {}
                Err(e) => self
                    .warnings
                    .push(format!("{label}wrote {by} but did not retire {id}: {e}")),
            }
        }
    }

    /// The state slot: retire every older state (`context`) note of the
    /// agent that is still current, now that `by` holds the slot.
    fn retire_states(&mut self, store: &Store, agent: &str, by: &str) {
        let loaded = match note::load_all(store, agent) {
            Ok(l) => l,
            Err(e) => {
                self.warnings
                    .push(format!("older state notes not retired: {e}"));
                return;
            }
        };
        let Some(at) = loaded.notes.iter().position(|n| n.id == by) else {
            return;
        };
        let older: Vec<String> = loaded.notes[..at]
            .iter()
            .filter(|n| n.is_state() && !n.superseded)
            .map(|n| n.id.clone())
            .collect();
        for id in older {
            match retire(store, agent, &id, by) {
                Ok(true) => self.retired.push(id),
                Ok(false) => {}
                Err(e) => self
                    .warnings
                    .push(format!("older state {id} not retired: {e}")),
            }
        }
    }

    fn add_to(self, pairs: &mut Vec<(String, Value)>) {
        if !self.retired.is_empty() {
            pairs.push((
                "retired".to_string(),
                Value::Array(self.retired.into_iter().map(Value::String).collect()),
            ));
        }
        if !self.warnings.is_empty() {
            pairs.push((
                "warnings".to_string(),
                Value::Array(self.warnings.into_iter().map(Value::String).collect()),
            ));
        }
    }
}

/// Retire one note: resolved, marked replaced, with the outcome
/// `SUPERSEDED: by <by>`. False when it was already replaced.
fn retire(store: &Store, agent: &str, id: &str, by: &str) -> Result<bool, String> {
    let path = note::note_path(store, agent, id)?;
    let _lock = store.lock(Locked::Notes(agent))?;
    let mut n = note::load_one(store, agent, id)?;
    if n.superseded {
        return Ok(false);
    }
    n.status = "resolved".to_string();
    n.superseded = true;
    n.body = note::append_outcome(&n.body, &format!("SUPERSEDED: by {by}"));
    let text = n.seal();
    fsx::write_atomic(&path, text.as_bytes(), true)
        .map_err(|e| format!("note \"{id}\" not updated: {e}"))?;
    Ok(true)
}

/// The summary of a raw batch item, when it is a string.
fn summary_text(item: &Value) -> Option<&str> {
    field_str(item, "summary")
}

fn lines(what: &str, refused: &[Refused]) -> String {
    refused
        .iter()
        .map(|r| r.line(what))
        .collect::<Vec<_>>()
        .join("; ")
}

/// New open questions compared with the agent's open questions and with
/// each other, for the `similar` hint.
struct Likeness {
    /// (id, summary, words) of every open question seen so far.
    open: Vec<(String, String, Vec<String>)>,
    hints: Vec<String>,
    error: Option<String>,
}

impl Likeness {
    /// Reads the agent's open questions only when `batch` holds one.
    fn new(store: &Store, agent: &str, batch: &[NewNote]) -> Likeness {
        let mut l = Likeness {
            open: Vec::new(),
            hints: Vec::new(),
            error: None,
        };
        if !batch.iter().any(is_open_question) {
            return l;
        }
        match note::load_all(store, agent) {
            Ok(loaded) => {
                l.open = loaded
                    .notes
                    .into_iter()
                    .rev()
                    .filter(|n| n.kind == "question" && n.status == "open")
                    .map(|n| {
                        let words = crate::similar::words(&n.summary);
                        (n.id, n.summary, words)
                    })
                    .collect();
            }
            Err(e) => l.error = Some(format!("similar open questions not checked: {e}")),
        }
        l
    }

    /// Note the open questions `new` (just written as `id`) looks like.
    fn check(&mut self, id: &str, new: &NewNote) {
        if !is_open_question(new) || self.error.is_some() {
            return;
        }
        let words = crate::similar::words(&new.summary);
        for (other, summary, w) in &self.open {
            if crate::similar::same_question(w, &words) {
                self.hints
                    .push(format!("{id}: similar open question {other}: {summary}"));
            }
        }
        self.open
            .insert(0, (id.to_string(), new.summary.clone(), words));
    }

    fn add_to(self, pairs: &mut Vec<(String, Value)>, warnings: &mut Vec<String>) {
        if !self.hints.is_empty() {
            pairs.push((
                "similar".to_string(),
                Value::Array(self.hints.into_iter().map(Value::String).collect()),
            ));
            pairs.push((
                "next".to_string(),
                Value::String(format!(
                    "If they ask the same thing, resolve one with {}.",
                    crate::tool::seen("libellus_resolve")
                )),
            ));
        }
        warnings.extend(self.error);
    }
}

fn is_open_question(n: &NewNote) -> bool {
    n.kind == "question" && n.status == "open"
}

/// The error for a batch whose write failed part way: what was written,
/// what was not tried, and what was refused before writing.
struct Stop<'a> {
    what: &'a str,
    verb: &'a str,
    total: usize,
}

impl Stop<'_> {
    fn message(
        &self,
        done: &[String],
        at: usize,
        not_tried: &[usize],
        refused: &[Refused],
        e: &str,
    ) -> String {
        let what = self.what;
        let list = if done.is_empty() {
            "none".to_string()
        } else {
            done.join(", ")
        };
        let mut msg = format!(
            "batch stopped at {what}[{at}]: {e}. {} {} of {}: {list}.",
            self.verb,
            done.len(),
            self.total
        );
        if !not_tried.is_empty() {
            let rest: Vec<String> = not_tried.iter().map(|i| format!("{what}[{i}]")).collect();
            msg.push_str(&format!(" Not tried: {}.", rest.join(", ")));
        }
        if !refused.is_empty() {
            msg.push_str(&format!(
                " Refused before writing: {}",
                lines(what, refused)
            ));
        }
        msg
    }
}

#[allow(clippy::too_many_arguments)]
fn check_new(
    kind: &str,
    status: Option<&str>,
    summary: &str,
    body: Option<&str>,
    id: Option<&str>,
    evidence: Vec<String>,
    tags: Vec<String>,
    lane: Option<&str>,
    supersedes: Vec<String>,
    capsule_val: Option<&Value>,
) -> Result<NewNote, String> {
    if !note::KINDS.contains(&kind) {
        return Err(format!("kind must be one of: {}", note::KINDS.join(", ")));
    }
    if let Some(s) = status {
        if !note::STATUSES.contains(&s) {
            return Err(format!(
                "status must be one of: {}",
                note::STATUSES.join(", ")
            ));
        }
    }
    note::validate_summary_shape(summary)?;
    let summary_red = crate::privacy_guard::redact_text(summary, "summary")?;
    let body_red = crate::privacy_guard::redact_text(body.unwrap_or_default(), "body")?;
    if let Some(l) = lane {
        if !fsx::valid_slug(l) {
            return Err(format!(
                "bad lane \"{}\": use a slug",
                crate::text::clip(l, 40)
            ));
        }
    }
    let mut redacted_evidence = Vec::with_capacity(evidence.len());
    for ptr in evidence {
        let safe_ptr = crate::privacy_guard::redact_evidence_pointer(&ptr)?;
        if !note::valid_pointer(&safe_ptr) {
            return Err(format!(
                "bad evidence pointer \"{}\": use tool:reference with no spaces, commas or brackets",
                fsx::clip(&safe_ptr, 60)
            ));
        }
        redacted_evidence.push(safe_ptr);
    }
    if let Some(bad) = tags.iter().find(|t| !fsx::valid_slug(t)) {
        return Err(format!("bad tag \"{}\": use a slug", fsx::clip(bad, 40)));
    }
    let mut seen = Vec::new();
    for tag in tags {
        if !seen.contains(&tag) {
            seen.push(tag);
        }
    }
    if let Some(id) = id {
        if !note::valid_note_id(id) {
            // join_id gives the full reason, including device names.
            fsx::join_id(std::path::Path::new("."), id, 2)?;
            return Err(format!("invalid id \"{}\"", fsx::clip(id, 60)));
        }
    }
    let mut named: Vec<String> = Vec::new();
    for s in supersedes {
        if !named.contains(&s) {
            named.push(s);
        }
    }
    let (summary, body, cut_from) = match note::fit_summary(&summary_red, &body_red) {
        Some((cut, whole)) => (cut, whole, Some(summary_red.chars().count())),
        None => (summary_red, body_red, None),
    };
    // A compaction line from an older Mem-Harness is a finding, not a state.
    let from_compact = kind == "context" && seen.iter().any(|t| t == note::FROM_COMPACT);
    let kind = if from_compact { "finding" } else { kind };
    let capsule = match capsule_val {
        None => None,
        Some(_) if kind != "dead-end" => {
            return Err(format!(
                "capsule is only valid on kind: dead-end notes, got kind \"{kind}\""
            ));
        }
        Some(v) => {
            let mut cap = crate::capsule::FailureCapsule::from_json(v)?;
            crate::privacy_guard::redact_capsule(&mut cap)?;
            cap.validate()?;
            Some(cap)
        }
    };
    Ok(NewNote {
        id: id.map(str::to_string),
        kind: kind.to_string(),
        status: status
            .unwrap_or(if kind == "question" {
                "open"
            } else {
                "resolved"
            })
            .to_string(),
        summary,
        body,
        evidence: redacted_evidence,
        tags: seen,
        lane: lane.map(str::to_string),
        supersedes: named,
        capsule,
        cut_from,
        from_compact,
    })
}

/// Write one new note with `overwrite = false`. An id made from the summary
/// gains `-2`, `-3` and so on when taken; a given id that is taken fails.
fn write_new(
    notes_dir: &std::path::Path,
    agent: &str,
    new: &NewNote,
    seq: u64,
    created: &str,
) -> Result<(String, String, String), String> {
    let attempts: u32 = if new.id.is_some() { 1 } else { 999 };
    for ntry in 1..=attempts {
        let id = match &new.id {
            Some(id) => id.clone(),
            None => fsx::slug_from(&new.summary, ntry, "note"),
        };
        let path = fsx::join_id(notes_dir, &id, 2)?.with_extension("md");
        if let Some(dir) = path.parent() {
            fsx::make_private_dir(dir)?;
        }
        fsx::refuse_special(&path)?;
        let mut n = Note {
            id: id.clone(),
            kind: new.kind.clone(),
            status: new.status.clone(),
            summary: new.summary.clone(),
            agent: agent.to_string(),
            created: created.to_string(),
            evidence: new.evidence.clone(),
            tags: new.tags.clone(),
            promoted: None,
            seq: Some(seq),
            superseded: false,
            lane: new.lane.clone(),
            renewed: None,
            expired: None,
            capsule: new.capsule.clone(),
            body: new.body.clone(),
            stamp: None,
            drifted: false,
            extra: Vec::new(),
        };
        let text = n.seal();
        match fsx::write_atomic(&path, text.as_bytes(), false) {
            Ok(()) => return Ok((id, n.status, n.stamp.unwrap_or_default())),
            Err(e) if new.id.is_none() && e.contains("already exists") => continue,
            Err(e) if e.contains("already exists") => {
                return Err(format!(
                    "note \"{id}\" already exists. Read it with libellus_get, or pass a new id."
                ));
            }
            Err(e) => return Err(format!("note \"{id}\" not written: {e}")),
        }
    }
    Err("could not find a free id; pass id".into())
}

const SINGLE_RESOLVE: &[&str] = &["id", "outcome", "supersede"];

pub fn resolve(a: &Args) -> Result<Value, String> {
    let store = Store::open_with(&a.root_opts())?;
    let agent = a.str("agent").unwrap_or_default();
    if let Some(lane) = a.str("lane") {
        if let Some(extra) = ["items", "id", "supersede", "keep"]
            .iter()
            .find(|k| a.has(k))
        {
            return Err(format!(
                "lane closes a lane's open questions on its own: drop {extra}, or send it in a second call"
            ));
        }
        return close_lane(&store, agent, lane, a.str("outcome"));
    }
    if a.has("keep") {
        if let Some(extra) = ["items", "id", "outcome", "supersede"]
            .iter()
            .find(|k| a.has(k))
        {
            return Err(format!(
                "keep renews open questions on its own: drop {extra}, or send it in a second call"
            ));
        }
        return keep(&store, agent, &a.list("keep"));
    }
    let Some(items) = a.objects("items") else {
        let id = a
            .str("id")
            .ok_or("missing required argument: id (or pass items, a batch)")?;
        let outcome = a
            .str("outcome")
            .ok_or("missing required argument: outcome (or pass items, a batch)")?;
        note::validate_outcome(outcome)?;
        let n = resolve_one(&store, agent, id, outcome, a.bool("supersede"))?;
        return Ok(crate::tools::note_full(&n));
    };
    if let Some(extra) = SINGLE_RESOLVE.iter().find(|k| a.has(k)) {
        return Err(format!(
            "pass either items (a batch) or one id and outcome, not both: {extra} was given with items"
        ));
    }
    if items.is_empty() {
        return Err("items is empty; pass at least one {id, outcome}".into());
    }
    let mut refused = Vec::new();
    let mut good: Vec<usize> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let id = field_str(item, "id").unwrap_or_default();
        let outcome = field_str(item, "outcome");
        let check = (|| -> Result<(), String> {
            crate::tool::check_item(crate::tools::RESOLVE_FIELDS, item)?;
            if seen.contains(&id) {
                return Err(format!("id \"{id}\" appears twice in this batch"));
            }
            note::validate_outcome(outcome.unwrap_or_default())?;
            let n = note::load_one(&store, agent, id)?;
            let supersede = field(item, "supersede").and_then(Value::as_bool);
            if n.status == "resolved" && !wants_supersede(outcome.unwrap_or_default(), supersede) {
                return Err(already_resolved(id));
            }
            Ok(())
        })();
        match check {
            Ok(()) => {
                good.push(i);
                seen.push(id);
            }
            Err(e) => refused.push(Refused::new(i, Some(id), outcome, e)),
        }
    }
    if good.is_empty() {
        return Err(format!(
            "nothing written: {} of {} items are invalid. {}",
            refused.len(),
            items.len(),
            lines("items", &refused)
        ));
    }
    let mut done = Vec::new();
    let mut rows = Vec::new();
    for (k, &i) in good.iter().enumerate() {
        let item = &items[i];
        let id = field_str(item, "id").unwrap_or_default();
        let outcome = field_str(item, "outcome").unwrap_or_default();
        let supersede = field(item, "supersede").and_then(Value::as_bool);
        match resolve_one(&store, agent, id, outcome, supersede) {
            Ok(n) => {
                let mut row = vec![
                    ("id", Value::str(&n.id)),
                    ("ref", Value::String(note::note_ref(agent, &n.id))),
                    ("status", Value::str(&n.status)),
                    ("stamp", Value::str(n.stamp.as_deref().unwrap_or_default())),
                ];
                if n.superseded {
                    row.push(("superseded", Value::Bool(true)));
                }
                rows.push(Value::obj(row));
                done.push(n.id);
            }
            Err(e) => {
                let stop = Stop {
                    what: "items",
                    verb: "resolved",
                    total: items.len(),
                };
                return Err(stop.message(&done, i, &good[k + 1..], &refused, &e));
            }
        }
    }
    let mut pairs = Vec::new();
    if !refused.is_empty() {
        pairs.push((
            "partial",
            Value::String(partial_line(
                "resolved",
                rows.len(),
                items.len(),
                "items",
                refused.len(),
            )),
        ));
    }
    pairs.push(("resolved", Value::uint(rows.len() as u64)));
    pairs.push(("notes", Value::Array(rows)));
    if !refused.is_empty() {
        pairs.push((
            "refused",
            Value::Array(refused.iter().map(Refused::to_value).collect()),
        ));
    }
    Ok(Value::obj(pairs))
}

/// Resolve every open question of `lane` with one outcome.
fn close_lane(
    store: &Store,
    agent: &str,
    lane: &str,
    outcome: Option<&str>,
) -> Result<Value, String> {
    if !fsx::valid_slug(lane) {
        return Err(format!(
            "bad lane \"{}\": use a slug",
            crate::text::clip(lane, 40)
        ));
    }
    let outcome = outcome
        .map(str::to_string)
        .unwrap_or_else(|| format!("Closed with lane {lane}"));
    let outcome = crate::privacy_guard::redact_text(&outcome, "outcome")?;
    note::validate_outcome(&outcome)?;
    let notes = note::load_all(store, agent)?.notes;
    let open = |n: &&Note| n.kind == "question" && n.status == "open";
    let ids: Vec<String> = notes
        .iter()
        .filter(open)
        .filter(|n| n.lane.as_deref() == Some(lane))
        .map(|n| n.id.clone())
        .collect();
    if ids.is_empty() {
        let mut lanes: Vec<&str> = notes
            .iter()
            .filter(open)
            .filter_map(|n| n.lane.as_deref())
            .collect();
        lanes.sort_unstable();
        lanes.dedup();
        let known = if lanes.is_empty() {
            "No open question has a lane.".to_string()
        } else {
            format!("Lanes with open questions: {}.", lanes.join(", "))
        };
        return Err(format!("no open question in lane \"{lane}\". {known}"));
    }
    let mut done = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        if let Err(e) = resolve_one(store, agent, id, &outcome, None) {
            let rest: Vec<&str> = ids[i + 1..].iter().map(String::as_str).collect();
            return Err(format!(
                "lane {lane} stopped at {id}: {e}. Resolved {} of {}: {}. Not tried: {}.",
                done.len(),
                ids.len(),
                if done.is_empty() {
                    "none".to_string()
                } else {
                    done.join(", ")
                },
                if rest.is_empty() {
                    "none".to_string()
                } else {
                    rest.join(", ")
                }
            ));
        }
        done.push(id.clone());
    }
    Ok(Value::obj(vec![
        ("lane", Value::str(lane)),
        ("resolved", Value::uint(done.len() as u64)),
        (
            "ids",
            Value::Array(done.into_iter().map(Value::String).collect()),
        ),
        ("outcome", Value::String(outcome)),
    ]))
}

/// Keep open questions: each is asked again, its age for "answer, drop or
/// keep" starting now. A question closed by expiry is reopened the same
/// way. A bad id is refused alone.
fn keep(store: &Store, agent: &str, ids: &[&str]) -> Result<Value, String> {
    if ids.is_empty() {
        return Err("keep is empty; pass the ids of open questions to keep".into());
    }
    let mut refused = Vec::new();
    let mut good: Vec<&str> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let check = (|| -> Result<(), String> {
            if good.contains(id) {
                return Err(format!("id \"{id}\" appears twice in keep"));
            }
            let n = note::load_one(store, agent, id)?;
            let expired = n.status == "resolved" && n.expired.is_some();
            if n.kind != "question" || (n.status != "open" && !expired) {
                return Err(format!(
                    "note \"{id}\" is a {} {}; keep is for open questions and questions closed by expiry",
                    n.status, n.kind
                ));
            }
            Ok(())
        })();
        match check {
            Ok(()) => good.push(id),
            Err(e) => refused.push(Refused::new(i, Some(id), None, e)),
        }
    }
    if good.is_empty() {
        return Err(format!(
            "nothing kept: {} of {} ids are invalid. {}",
            refused.len(),
            ids.len(),
            lines("keep", &refused)
        ));
    }
    let now = fsx::now_iso();
    let mut done: Vec<String> = Vec::new();
    let mut reopened: Vec<String> = Vec::new();
    for id in &good {
        let path = note::note_path(store, agent, id)?;
        let _lock = store.lock(Locked::Notes(agent))?;
        let mut n = note::load_one(store, agent, id)?;
        n.renewed = Some(now.clone());
        if n.status == "resolved" && n.expired.is_some() {
            n.status = "open".to_string();
            n.expired = None;
            n.body = note::append_outcome(&n.body, "Reopened: kept after it expired.");
            reopened.push(id.to_string());
        }
        let text = n.seal();
        fsx::write_atomic(&path, text.as_bytes(), true).map_err(|e| {
            format!(
                "note \"{id}\" not kept: {e}. Kept before it: {}",
                if done.is_empty() {
                    "none".to_string()
                } else {
                    done.join(", ")
                }
            )
        })?;
        done.push(id.to_string());
    }
    let mut pairs = Vec::new();
    if !refused.is_empty() {
        pairs.push((
            "partial",
            Value::String(partial_line(
                "kept",
                done.len(),
                ids.len(),
                "ids",
                refused.len(),
            )),
        ));
    }
    pairs.push(("kept", Value::uint(done.len() as u64)));
    pairs.push((
        "ids",
        Value::Array(done.into_iter().map(Value::String).collect()),
    ));
    pairs.push(("renewed", Value::String(now)));
    if !reopened.is_empty() {
        pairs.push((
            "reopened",
            Value::Array(reopened.into_iter().map(Value::String).collect()),
        ));
    }
    if !refused.is_empty() {
        pairs.push((
            "refused",
            Value::Array(refused.iter().map(Refused::to_value).collect()),
        ));
    }
    Ok(Value::obj(pairs))
}

fn wants_supersede(outcome: &str, flag: Option<bool>) -> bool {
    flag.unwrap_or(false) || note::marks_replaced(outcome)
}

fn already_resolved(id: &str) -> String {
    format!(
        "note \"{id}\" is already resolved. The file was not changed. Read it with libellus_get. To mark it replaced, pass supersede or an outcome that starts with SUPERSEDED: or REVERSED:."
    )
}

/// Resolve one note under its lock: read, check, rewrite.
fn resolve_one(
    store: &Store,
    agent: &str,
    id: &str,
    outcome: &str,
    supersede: Option<bool>,
) -> Result<Note, String> {
    let path = note::note_path(store, agent, id)?;
    let _lock = if path.parent().is_some_and(|parent| parent.is_dir()) {
        Some(store.lock(Locked::Notes(agent))?)
    } else {
        None
    };
    let mut n = note::load_one(store, agent, id)?;
    let outcome = crate::privacy_guard::redact_text(outcome, "outcome")?;
    let supersede = wants_supersede(&outcome, supersede);
    if n.status == "resolved" && !supersede {
        return Err(already_resolved(id));
    }
    n.status = "resolved".to_string();
    if supersede {
        n.superseded = true;
    }
    n.body = note::append_outcome(&n.body, &outcome);
    let text = n.seal();
    fsx::write_atomic(&path, text.as_bytes(), true)
        .map_err(|e| format!("note \"{id}\" not updated: {e}"))?;
    Ok(n)
}
