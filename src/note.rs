//! A note: a short markdown file with flat frontmatter, in the same family as
//! Relatum notes (`kind`, `summary`, `author`, `tags`) plus `status`, `stamp`,
//! `evidence` pointers and `promoted`. Parsing is strict about what it knows:
//! a malformed line, a duplicate key, a bad value of a known key or a missing
//! field is an error naming the file. A damaged note is never skipped or
//! treated as absent. A well-formed key this version does not know (written
//! by a newer tool) is kept verbatim and written back on every rewrite.

use crate::fsx;
use crate::store::Store;
use std::cmp::Ordering;
use std::fs;
use std::path::Path;

/// The tag Mem-Harness 0.2.0 to 0.11.0 put on the lines it saves after a
/// compaction, and sent as kind `context`. Such a line is never a state.
pub const FROM_COMPACT: &str = "from-compact";
pub const KINDS: &[&str] = &["decision", "dead-end", "question", "finding", "context"];
pub const STATUSES: &[&str] = &["open", "resolved"];
pub const MAX_SUMMARY: usize = 200;
/// The frontmatter keys this version reads.
const KEYS: &[&str] = &[
    "kind",
    "status",
    "summary",
    "agent",
    "created",
    "seq",
    "superseded",
    "evidence",
    "tags",
    "promoted",
    "lane",
    "renewed",
    "expired",
    "attempt",
    "failure_class",
    "next_role",
    "brief_attribution_checked",
    "failing_command",
    "error_signature",
    "causal_fact",
    "forbidden_dead_end",
    "guardrail",
    "target_scope",
    "exit_code",
    "source_location",
    "root_error",
    "defect_trigger_symptom",
    "one_guardrail",
    "stamp",
];
/// Largest note file we will read. A short note is far smaller than this.
pub const MAX_NOTE_BYTES: u64 = 1_048_576;

pub struct Loaded {
    pub notes: Vec<Note>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub summary: String,
    pub agent: String,
    pub created: String,
    pub evidence: Vec<String>,
    pub tags: Vec<String>,
    pub promoted: Option<String>,
    /// Monotonic per agent. Absent on notes written before 1.2.0.
    pub seq: Option<u64>,
    /// Set when a resolved note was marked replaced: resolved with
    /// supersede, named in a later note's `supersedes`, or an older state
    /// note retired by a newer one. It leaves the brief; `get` still reads it.
    pub superseded: bool,
    /// The lane (or scope) the note belongs to; `libellus_resolve lane`
    /// closes a lane's open questions in one call. Added in 1.9.0.
    pub lane: Option<String>,
    /// When an open question was last kept (asked again). Its age for the
    /// brief's "answer, drop or keep" starts here. Added in 1.9.0.
    pub renewed: Option<String>,
    /// When an open question nobody answered or kept was closed by expiry
    /// (`LIBELLUS_EXPIRE_DAYS`). Its status is `resolved`, so an older
    /// Libellus reads it as closed; `libellus_resolve keep` reopens it.
    /// Added in 1.11.0.
    pub expired: Option<String>,
    /// Validated FailureCapsule frontmatter on `kind: dead-end` notes. Added in 1.10.0.
    pub capsule: Option<crate::capsule::FailureCapsule>,
    pub body: String,
    /// The stored `stamp` (`sha256-c1:...`). Absent on notes written before
    /// 1.6.0 until their next write.
    pub stamp: Option<String>,
    /// True when the file no longer matches its stored stamp: it was changed
    /// outside Libellus. Always false for a note with no stamp.
    pub drifted: bool,
    /// Frontmatter lines whose key this version does not know, in file order.
    pub extra: Vec<Extra>,
}

/// A frontmatter line whose key this version does not know, from a newer
/// writer. Kept verbatim and written back just after the known key it
/// followed (`after`, empty when it came first), so the file round-trips.
#[derive(Debug, Clone, PartialEq)]
pub struct Extra {
    pub key: String,
    pub after: String,
    pub line: String,
}

/// A key a newer writer may add: a lowercase letter, then lowercase letters,
/// digits, `_` or `-`, at most 64 bytes. Anything else is a malformed line.
fn valid_extra_key(k: &str) -> bool {
    let mut b = k.bytes();
    k.len() <= 64
        && b.next().is_some_and(|c| c.is_ascii_lowercase())
        && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

/// Keep `line` (key `k`, after the known key `after`) as an unknown key, or
/// refuse it as a malformed line.
pub(crate) fn extra_line(k: &str, line: &str, after: &str) -> Result<Extra, String> {
    if !valid_extra_key(k) || line.chars().any(|c| c.is_control() && c != '\t') {
        return Err(format!("bad frontmatter line \"{}\"", fsx::clip(line, 60)));
    }
    Ok(Extra {
        key: k.to_string(),
        after: after.to_string(),
        line: line.to_string(),
    })
}

/// The frontmatter lines: each known `(key, line)` in order, each followed by
/// the unknown lines that followed it when read. Unknown lines that came
/// first lead; those whose key is no longer written go last. Lines carry
/// their own newline.
pub(crate) fn weave(known: &[(&str, String)], extra: &[Extra]) -> String {
    let mut s = String::new();
    let push = |after: &str, s: &mut String| {
        for x in extra.iter().filter(|x| x.after == after) {
            s.push_str(&x.line);
            s.push('\n');
        }
    };
    push("", &mut s);
    for (k, line) in known {
        s.push_str(line);
        push(k, &mut s);
    }
    for x in extra {
        if !x.after.is_empty() && !known.iter().any(|(k, _)| *k == x.after) {
            s.push_str(&x.line);
            s.push('\n');
        }
    }
    s
}

/// The `unknown key <k>, kept` warnings for one file.
pub fn extra_warnings(what: &str, extra: &[Extra]) -> Vec<String> {
    extra
        .iter()
        .map(|x| format!("{what}: unknown key {}, kept", x.key))
        .collect()
}

/// The pointer to a note, as the swarm's registry and evidence use it.
pub fn note_ref(agent: &str, id: &str) -> String {
    format!("libellus:{agent}/{id}")
}

/// The `sha256-c1` stamp of text. Every `String` is UTF-8, so this cannot fail.
pub fn c1_stamp(text: &str) -> String {
    use crate::velum::stamp::{hash, Scheme};
    match hash(text.as_bytes(), Scheme::C1) {
        Ok(s) => s.to_string(),
        Err(_) => unreachable!("a str is valid UTF-8"),
    }
}

/// Evidence pointers name where proof lives instead of copying it:
/// `<tool>:<reference>`, for example `trammel:plan-3/step-2`.
pub fn valid_pointer(p: &str) -> bool {
    match p.split_once(':') {
        Some((tool, r)) => {
            fsx::valid_slug(tool)
                && !r.is_empty()
                && r.chars().count() <= 200
                && !r
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ',' | '[' | ']'))
        }
        None => false,
    }
}

pub fn validate_summary(s: &str) -> Result<(), String> {
    validate_line("summary", s, true)
}

/// A summary over `MAX_SUMMARY` characters, kept: the summary cut at the
/// end of a word with `...`, and the whole text as the body's first
/// paragraph, so nothing is lost. `None` when it fits.
pub fn fit_summary(summary: &str, body: &str) -> Option<(String, String)> {
    let count = summary.chars().count();
    if count <= MAX_SUMMARY {
        return None;
    }
    let room = MAX_SUMMARY - 3;
    let head: String = summary.chars().take(room).collect();
    let inside_word = summary
        .chars()
        .nth(room)
        .is_some_and(|c| !c.is_whitespace());
    let cut = match head.rfind(char::is_whitespace) {
        Some(i) if inside_word && head[..i].chars().count() >= room / 2 => &head[..i],
        _ => head.as_str(),
    };
    let cut = cut.trim_end().trim_end_matches([',', ';', ':']).trim_end();
    let body = if body.trim().is_empty() {
        summary.to_string()
    } else {
        format!("{summary}\n\n{body}")
    };
    Some((format!("{cut}..."), body))
}

/// A summary's checks other than its length, which `fit_summary` handles.
pub fn validate_summary_shape(s: &str) -> Result<(), String> {
    check_line("summary", s, None)
}

/// A one-line outcome appended by `libellus_resolve`. Same limits as a summary.
pub fn validate_outcome(s: &str) -> Result<(), String> {
    validate_line("outcome", s, false)
}

/// An outcome that records a replacement, not a first answer.
///
/// `libellus_resolve` treats these prefixes as `supersede`, including on a
/// note that is already resolved. The colon keeps ordinary sentences out.
pub fn marks_replaced(outcome: &str) -> bool {
    outcome.starts_with("SUPERSEDED:") || outcome.starts_with("REVERSED:")
}

fn validate_line(label: &str, s: &str, suggest_body: bool) -> Result<(), String> {
    check_line(label, s, Some(suggest_body))
}

/// One line's checks; the length only when `max` says how to word it.
fn check_line(label: &str, s: &str, length: Option<bool>) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err(format!("{label} is empty"));
    }
    if s.contains('\n') || s.contains('\r') {
        return Err(format!("{label} must be one line"));
    }
    if s.chars().any(|c| c.is_control()) {
        return Err(format!("{label} contains a control character"));
    }
    let count = s.chars().count();
    if let Some(suggest_body) = length.filter(|_| count > MAX_SUMMARY) {
        let extra = if suggest_body {
            "; put the detail in the body"
        } else {
            ""
        };
        return Err(format!(
            "{label} is longer than {MAX_SUMMARY} characters ({count}){extra}"
        ));
    }
    if s != s.trim() {
        return Err(format!("{label} has leading or trailing spaces"));
    }
    Ok(())
}

/// Append one outcome line. The previous body is kept, and a second call is
/// the caller's job to refuse: this only builds the text.
pub fn append_outcome(body: &str, outcome: &str) -> String {
    let line = format!("Outcome: {outcome}");
    if body.is_empty() {
        line
    } else {
        format!("{body}\n\n{line}")
    }
}

/// Path of one note. The id is checked; the file need not exist yet.
pub fn note_path(store: &Store, agent: &str, id: &str) -> Result<std::path::PathBuf, String> {
    Ok(fsx::join_id(&store.notes_dir(agent)?, id, 2)?.with_extension("md"))
}

/// One note. Missing, corrupt, a symlink, an oversized file, or a file whose
/// `agent` field is not `agent` is an error. Never an empty success.
pub fn load_one(store: &Store, agent: &str, id: &str) -> Result<Note, String> {
    let path = note_path(store, agent, id)?;
    reject_huge_note(&path)?;
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "no note \"{id}\" for agent \"{agent}\". List ids with libellus_ls, or create one with libellus_note."
            ));
        }
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symlink; refusing to follow it",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!("{} is not a note file", path.display()));
    }
    let text = fsx::read_strict(&path)?;
    let note = Note::parse(id, &text)
        .map_err(|e| format!("corrupt note {id} ({}): {e}", path.display()))?;
    if note.agent != agent {
        return Err(format!(
            "note \"{id}\" belongs to agent \"{}\", not \"{agent}\"",
            note.agent
        ));
    }
    Ok(note)
}

impl Note {
    /// The agent's state: a `context` note that is not a compaction line.
    pub fn is_state(&self) -> bool {
        self.kind == "context" && !self.tags.iter().any(|t| t == FROM_COMPACT)
    }

    /// When an open question was last asked: kept (`renewed`), else written.
    pub fn asked(&self) -> &str {
        self.renewed.as_deref().unwrap_or(&self.created)
    }

    /// The file text with a fresh `stamp` as the last frontmatter line. The
    /// stamp is the `sha256-c1` stamp of this same text without that line.
    pub fn render(&self) -> String {
        let plain = self.render_unstamped();
        let stamp = c1_stamp(&plain);
        stamp_into(&plain, &stamp)
    }

    /// Render for a write and record the new stamp on this note.
    pub fn seal(&mut self) -> String {
        let plain = self.render_unstamped();
        let stamp = c1_stamp(&plain);
        let text = stamp_into(&plain, &stamp);
        self.stamp = Some(stamp);
        self.drifted = false;
        text
    }

    fn render_unstamped(&self) -> String {
        let mut fm: Vec<(&str, String)> = vec![
            ("kind", format!("kind: {}\n", self.kind)),
            ("status", format!("status: {}\n", self.status)),
            ("summary", format!("summary: {}\n", self.summary)),
            ("agent", format!("agent: {}\n", self.agent)),
            ("created", format!("created: {}\n", self.created)),
        ];
        if let Some(seq) = self.seq {
            fm.push(("seq", format!("seq: {seq}\n")));
        }
        if self.superseded {
            fm.push(("superseded", "superseded: true\n".into()));
        }
        if !self.evidence.is_empty() {
            fm.push((
                "evidence",
                format!("evidence: [{}]\n", self.evidence.join(", ")),
            ));
        }
        if !self.tags.is_empty() {
            fm.push(("tags", format!("tags: [{}]\n", self.tags.join(", "))));
        }
        if let Some(p) = &self.promoted {
            fm.push(("promoted", format!("promoted: {p}\n")));
        }
        if let Some(l) = &self.lane {
            fm.push(("lane", format!("lane: {l}\n")));
        }
        if let Some(r) = &self.renewed {
            fm.push(("renewed", format!("renewed: {r}\n")));
        }
        if let Some(x) = &self.expired {
            fm.push(("expired", format!("expired: {x}\n")));
        }
        if let Some(c) = &self.capsule {
            fm.extend(c.frontmatter_lines());
        }
        let mut s = String::from("---\n");
        s.push_str(&weave(&fm, &self.extra));
        s.push_str("---\n");
        if !self.body.is_empty() {
            s.push('\n');
            s.push_str(self.body.trim_end_matches('\n'));
            s.push('\n');
        }
        s
    }

    pub fn parse(id: &str, text: &str) -> Result<Note, String> {
        // A note saved with CRLF line endings (an editor on Windows) is read
        // as if it had LF. The file itself is not rewritten here.
        let unix;
        let text = if text.contains("\r\n") {
            unix = text.replace("\r\n", "\n");
            unix.as_str()
        } else {
            text
        };
        let mut lines = text.split('\n');
        if lines.next() != Some("---") {
            return Err("does not start with a --- frontmatter line".into());
        }
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut closed = false;
        let mut consumed = 4; // "---\n"
                              // Byte range of the `stamp:` line, newline included.
        let mut stamp_line: Option<(usize, usize)> = None;
        let mut extra: Vec<Extra> = Vec::new();
        let mut last_known = "";
        for line in lines.by_ref() {
            let start = consumed;
            consumed += line.len() + 1;
            if line == "---" {
                closed = true;
                break;
            }
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = line
                .split_once(':')
                .ok_or_else(|| format!("bad frontmatter line \"{}\"", fsx::clip(line, 60)))?;
            let (k, v) = (k.trim(), v.trim());
            if fields.iter().any(|(fk, _)| fk == k) || extra.iter().any(|x| x.key == k) {
                return Err(format!("duplicate frontmatter key \"{k}\""));
            }
            let Some(known) = KEYS.iter().find(|&&kk| kk == k) else {
                extra.push(extra_line(k, line, last_known)?);
                continue;
            };
            last_known = known;
            if k == "stamp" {
                stamp_line = Some((start, consumed.min(text.len())));
            }
            fields.push((k.to_string(), v.to_string()));
        }
        if !closed {
            return Err("frontmatter is never closed with ---".into());
        }
        let get = |k: &str| {
            fields
                .iter()
                .find(|(fk, _)| fk == k)
                .map(|(_, v)| v.clone())
        };
        let need = |k: &str| {
            get(k)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("missing frontmatter field \"{k}\""))
        };
        let kind = need("kind")?;
        if !KINDS.contains(&kind.as_str()) {
            return Err(format!(
                "kind \"{kind}\" is not one of: {}",
                KINDS.join(", ")
            ));
        }
        let status = need("status")?;
        if !STATUSES.contains(&status.as_str()) {
            return Err(format!(
                "status \"{status}\" is not one of: {}",
                STATUSES.join(", ")
            ));
        }
        let summary = need("summary")?;
        validate_summary(&summary)?;
        let list = |k: &str| -> Result<Vec<String>, String> {
            match get(k) {
                None => Ok(Vec::new()),
                Some(v) => {
                    let inner = v
                        .strip_prefix('[')
                        .and_then(|r| r.strip_suffix(']'))
                        .ok_or_else(|| format!("{k} must be written as [a, b]"))?;
                    Ok(inner
                        .split(',')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(String::from)
                        .collect())
                }
            }
        };
        let evidence = list("evidence")?;
        if let Some(bad) = evidence.iter().find(|p| !valid_pointer(p)) {
            return Err(format!(
                "bad evidence pointer \"{bad}\" (use tool:reference)"
            ));
        }
        let tags = dedupe_tags(list("tags")?)?;
        let created = need("created")?;
        if !fsx::valid_timestamp(&created) {
            return Err(format!("created \"{created}\" is not YYYY-MM-DDTHH:MM:SSZ"));
        }
        let seq = match get("seq") {
            None => None,
            Some(v) => Some(parse_seq(&v).map_err(|e| format!("seq {e}"))?),
        };
        let superseded = match get("superseded") {
            None => false,
            Some(v) if v == "true" => true,
            Some(v) => return Err(format!("superseded \"{v}\" is not true")),
        };
        let lane = get("lane").filter(|v| !v.is_empty());
        if let Some(l) = &lane {
            if !fsx::valid_slug(l) {
                return Err(format!("lane \"{}\" is not a slug", fsx::clip(l, 60)));
            }
        }
        let renewed = get("renewed").filter(|v| !v.is_empty());
        if let Some(r) = &renewed {
            if !fsx::valid_timestamp(r) {
                return Err(format!("renewed \"{r}\" is not YYYY-MM-DDTHH:MM:SSZ"));
            }
        }
        let expired = get("expired").filter(|v| !v.is_empty());
        if let Some(x) = &expired {
            if !fsx::valid_timestamp(x) {
                return Err(format!("expired \"{x}\" is not YYYY-MM-DDTHH:MM:SSZ"));
            }
        }
        let capsule = crate::capsule::FailureCapsule::parse_from_frontmatter(&kind, get, list)?;
        let (stamp, drifted) = match (get("stamp"), stamp_line) {
            (Some(v), Some((from, to))) => {
                let stored = parse_stamp(&v)?;
                let plain = format!("{}{}", &text[..from], &text[to..]);
                let drifted = c1_stamp(&plain) != stored;
                (Some(stored), drifted)
            }
            _ => (None, false),
        };
        let body_start = consumed.min(text.len());
        let body = text[body_start..].trim_matches('\n').to_string();
        Ok(Note {
            id: id.to_string(),
            kind,
            status,
            summary,
            agent: need("agent")?,
            created,
            evidence,
            tags,
            promoted: get("promoted").filter(|p| !p.is_empty()),
            seq,
            superseded,
            lane,
            renewed,
            expired,
            capsule,
            body,
            stamp,
            drifted,
            extra,
        })
    }
}

/// Put `stamp: <stamp>` just before the closing `---` of the frontmatter.
fn stamp_into(plain: &str, stamp: &str) -> String {
    // `plain` starts "---\n" and its frontmatter closes at the first "\n---\n".
    match plain[3..].find("\n---\n") {
        Some(at) => {
            let cut = 3 + at + 1;
            format!("{}stamp: {stamp}\n{}", &plain[..cut], &plain[cut..])
        }
        None => unreachable!("render always closes the frontmatter"),
    }
}

/// A stored stamp must be a whole `sha256-c1:<64 hex>` Sigillum stamp. An
/// unknown scheme is an error, never a mismatch. Returned in the canonical
/// lowercase form.
fn parse_stamp(v: &str) -> Result<String, String> {
    use crate::velum::stamp::{Scheme, Stamp};
    let s = Stamp::parse(v).map_err(|e| {
        format!(
            "stamp \"{}\" is not a Sigillum stamp: {}",
            fsx::clip(v, 80),
            e.0
        )
    })?;
    if s.scheme != Scheme::C1 {
        return Err(format!("stamp \"{}\" must be sha256-c1", fsx::clip(v, 80)));
    }
    Ok(s.to_string())
}

/// Oldest first. Notes with `seq` keep the order of that number. Notes
/// without it (written before 1.2.0) order by `created`, then id. The two runs
/// are merged by `created`; inside one second, a note that has `seq` is newer
/// than one that does not.
///
/// This is a merge, not a comparator: seq order and `created` order can
/// disagree (a clock step, a hand-written note), and a comparator mixing them
/// is not a total order, which makes the standard sort panic.
pub fn sort_notes(notes: &mut Vec<Note>) {
    let (mut with_seq, mut legacy): (Vec<Note>, Vec<Note>) = std::mem::take(notes)
        .into_iter()
        .partition(|n| n.seq.is_some());
    with_seq.sort_by(|a, b| a.seq.cmp(&b.seq).then_with(|| a.id.cmp(&b.id)));
    legacy.sort_by(|a, b| a.created.cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
    let mut seq_iter = with_seq.into_iter().peekable();
    let mut legacy_iter = legacy.into_iter().peekable();
    loop {
        let take_legacy = match (seq_iter.peek(), legacy_iter.peek()) {
            (Some(s), Some(l)) => l.created.cmp(&s.created) != Ordering::Greater,
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (None, None) => break,
        };
        let next = if take_legacy {
            legacy_iter.next()
        } else {
            seq_iter.next()
        };
        notes.extend(next);
    }
}

pub(crate) fn parse_seq(v: &str) -> Result<u64, String> {
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("\"{v}\" is not a whole number"));
    }
    v.parse()
        .map_err(|_| format!("\"{v}\" does not fit in 64 bits"))
}

/// Every note of an agent, oldest first. A damaged or oversized note fails
/// the whole read. A note whose `agent` field names someone else is skipped
/// and listed in `warnings`.
pub fn load_all(store: &Store, agent: &str) -> Result<Loaded, String> {
    let dir = store.notes_dir(agent)?;
    let mut ids = Vec::new();
    let mut warnings = Vec::new();
    collect(&dir, &dir, &mut ids, &mut warnings)?;
    let mut notes = if ids.len() < 128 {
        read_notes(&ids)?
    } else {
        read_notes_parallel(&ids)?
    };
    sort_notes(&mut notes);
    notes.retain(|note| {
        if note.agent == agent {
            true
        } else {
            warnings.push(format!(
                "skipped note {}: agent field is {}, not {agent}",
                note.id, note.agent
            ));
            false
        }
    });
    Ok(Loaded { notes, warnings })
}

fn reject_huge_note(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.len() > MAX_NOTE_BYTES => Err(format!(
            "note file {} is {} bytes, over the {MAX_NOTE_BYTES} byte cap",
            path.display(),
            meta.len()
        )),
        _ => Ok(()),
    }
}

fn read_one(id: &str, path: &Path) -> Result<Note, String> {
    reject_huge_note(path)?;
    match fsx::file_kind(path)? {
        fsx::FileKind::Regular { .. } => {}
        fsx::FileKind::Symlink => {
            return Err(format!(
                "{} is a symlink; refusing to follow it",
                path.display()
            ))
        }
        fsx::FileKind::Missing => return Err(format!("cannot read {}: not found", path.display())),
        fsx::FileKind::Other => {
            return Err(format!(
                "{} is not a regular file; refusing to open it",
                path.display()
            ))
        }
    }
    let text = fsx::read_strict(path)?;
    Note::parse(id, &text).map_err(|e| format!("corrupt note {id} ({}): {e}", path.display()))
}

fn read_notes(ids: &[(String, std::path::PathBuf)]) -> Result<Vec<Note>, String> {
    let mut notes = Vec::with_capacity(ids.len());
    for (id, path) in ids {
        notes.push(read_one(id, path)?);
    }
    Ok(notes)
}

/// Read many small note files at once. The first error in directory order is
/// the one returned, same as a single-threaded walk.
fn read_notes_parallel(ids: &[(String, std::path::PathBuf)]) -> Result<Vec<Note>, String> {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(2, 8);
    let chunk = ids.len().div_ceil(workers).max(1);
    let mut slots: Vec<Option<Result<Note, String>>> = (0..ids.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        for (chunk_ids, chunk_slots) in ids.chunks(chunk).zip(slots.chunks_mut(chunk)) {
            scope.spawn(move || {
                for ((id, path), slot) in chunk_ids.iter().zip(chunk_slots.iter_mut()) {
                    *slot = Some(read_one(id, path));
                }
            });
        }
    });
    let mut notes = Vec::with_capacity(ids.len());
    for slot in slots {
        notes.push(slot.ok_or_else(|| "internal error: a note was not read".to_string())??);
    }
    Ok(notes)
}

/// One or two slug segments, none a Windows device name: the same ids
/// `libellus_get` will open.
pub fn valid_note_id(id: &str) -> bool {
    let segs: Vec<&str> = id.split('/').collect();
    (1..=2).contains(&segs.len())
        && segs
            .iter()
            .all(|s| fsx::valid_slug(s) && !fsx::reserved_name(s))
}

fn dedupe_tags(tags: Vec<String>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for tag in tags {
        if !fsx::valid_slug(&tag) {
            return Err(format!("bad tag \"{tag}\""));
        }
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    Ok(out)
}

fn collect(
    base: &Path,
    dir: &Path,
    out: &mut Vec<(String, std::path::PathBuf)>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("cannot read {}: {e}", dir.display())),
    };
    for e in rd {
        let e = e.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue; // temp files from a write in flight
        }
        let ft = e
            .file_type()
            .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
        if ft.is_symlink() {
            return Err(format!(
                "{} is a symlink; refusing to follow it",
                path.display()
            ));
        }
        if ft.is_dir() {
            collect(base, &path, out, warnings)?;
            continue;
        }
        if !ft.is_file() {
            warnings.push(format!("skipped {}: not a regular file", path.display()));
            continue;
        }
        if let Some(stem) = name.strip_suffix(".md") {
            let rel = path
                .parent()
                .unwrap_or(base)
                .strip_prefix(base)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let id = if rel.is_empty() {
                stem.to_string()
            } else {
                format!("{rel}/{stem}")
            };
            if !valid_note_id(&id) {
                warnings.push(format!(
                    "skipped {}: \"{id}\" is not an id libellus_get can open (one or two slugs)",
                    path.display()
                ));
                continue;
            }
            out.push((id, path));
        } else {
            return Err(format!(
                "unexpected file {} in the notes folder",
                path.display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Note {
        Note {
            id: "x".into(),
            kind: "question".into(),
            status: "open".into(),
            summary: "Does retry apply to POST?".into(),
            agent: "main".into(),
            created: "2026-11-25T00:00:00Z".into(),
            evidence: vec!["trammel:plan-3/step-2".into()],
            tags: vec!["net".into()],
            promoted: None,
            seq: None,
            superseded: false,
            lane: None,
            renewed: None,
            expired: None,
            capsule: None,
            body: "Line one.\n\n---\nstill body".into(),
            stamp: None,
            drifted: false,
            extra: Vec::new(),
        }
    }

    #[test]
    fn round_trip() {
        let mut n = sample();
        let text = n.seal();
        assert_eq!(Note::parse("x", &text).unwrap(), n);
        assert!(n.stamp.as_deref().unwrap().starts_with("sha256-c1:"));
    }

    #[test]
    fn stamp_is_the_last_frontmatter_line_and_covers_the_rest() {
        let mut n = sample();
        n.promoted = Some("net/x".into());
        let text = n.render();
        let fm: Vec<&str> = text.split("\n---\n").next().unwrap().lines().collect();
        assert!(
            fm.last().unwrap().starts_with("stamp: sha256-c1:"),
            "{text}"
        );
        let without: String = text
            .lines()
            .filter(|l| !l.starts_with("stamp:"))
            .flat_map(|l| [l, "\n"])
            .collect();
        let stamp = fm.last().unwrap().strip_prefix("stamp: ").unwrap();
        assert_eq!(c1_stamp(&without), stamp);
        // Moving the stamp line elsewhere in the frontmatter does not drift.
        let moved = format!("---\nstamp: {stamp}\n{}", &without[4..]);
        assert!(!Note::parse("x", &moved).unwrap().drifted);
        // An edit does.
        let edited = text.replace("Line one.", "Line 1.");
        let parsed = Note::parse("x", &edited).unwrap();
        assert!(parsed.drifted);
        assert_eq!(parsed.stamp.as_deref(), Some(stamp));
        // CRLF and trailing spaces are what c1 forgives.
        let crlf = text
            .replace('\n', "\r\n")
            .replace("Line one.", "Line one.  ");
        assert!(!Note::parse("x", &crlf).unwrap().drifted);
        // A bad or foreign stamp is an error, not a mismatch.
        let other = text.replace(stamp, "sha256-c2:00");
        assert!(Note::parse("x", &other).unwrap_err().contains("stamp"));
        let raw = text.replace("sha256-c1:", "sha256:");
        assert!(Note::parse("x", &raw).unwrap_err().contains("sha256-c1"));
        assert!(Note::parse("x", &text.replace(stamp, "")).is_err());
        // No stamp: read as before.
        let old = Note::parse("x", &without).unwrap();
        assert_eq!((old.stamp, old.drifted), (None, false));
    }

    #[test]
    fn strictness() {
        let ok = sample().render();
        assert!(Note::parse("x", &ok.replace("kind: question", "kind: rumour")).is_err());
        assert!(Note::parse(
            "x",
            &ok.replace("status: open", "status: open\nstatus: resolved")
        )
        .is_err());
        // An unknown key from a newer writer is kept, in place, and covered
        // by the stamp; a malformed line or a repeated unknown key is not.
        let newer = ok.replace("agent: main", "agent: main\ncolour: red");
        let kept = Note::parse("x", &newer).unwrap();
        assert_eq!(kept.extra[0].key, "colour");
        assert!(kept.drifted);
        assert_eq!(kept.render(), {
            let mut n = kept.clone();
            n.seal()
        });
        assert!(kept.render().contains("agent: main\ncolour: red\n"));
        assert!(Note::parse("x", &kept.render()).is_ok_and(|n| !n.drifted));
        assert!(Note::parse("x", &ok.replace("agent: main", "agent: main\nColour: red")).is_err());
        assert!(Note::parse("x", &ok.replace("agent: main", "agent: main\ncolour red")).is_err());
        assert!(Note::parse(
            "x",
            &newer.replace("colour: red", "colour: red\ncolour: blue")
        )
        .is_err());
        assert!(Note::parse("x", &ok.replace("trammel:plan-3/step-2", "no pointer")).is_err());
        assert!(Note::parse("x", "no frontmatter").is_err());
        assert!(Note::parse("x", "---\nkind: question\n").is_err());
        assert!(Note::parse(
            "x",
            &ok.replace("created: 2026-11-25T00:00:00Z", "created: yesterday")
        )
        .is_err());
        let dup = ok.replace("tags: [net]", "tags: [net, net]");
        assert_eq!(
            Note::parse("x", &dup).unwrap().tags,
            vec!["net".to_string()]
        );
        assert!(validate_summary("bell\u{0007}").is_err());
    }

    #[test]
    fn pointers() {
        assert!(valid_pointer("chisel:tests/a.rs"));
        assert!(!valid_pointer("chisel:"));
        assert!(!valid_pointer("chisel:a b"));
        assert!(!valid_pointer("Chisel:a"));
    }

    #[test]
    fn seq_orders_notes_written_in_the_same_second() {
        let mut older = sample();
        older.id = "zzz-older".into();
        older.seq = Some(1);
        let mut newer = sample();
        newer.id = "aaa-newer".into();
        newer.seq = Some(2);
        let mut legacy = sample();
        legacy.id = "mmm-legacy".into();
        legacy.seq = None;
        let mut notes = vec![newer.clone(), legacy.clone(), older.clone()];
        sort_notes(&mut notes);
        assert_eq!(notes[0].id, "mmm-legacy");
        assert_eq!(notes[1].id, "zzz-older");
        assert_eq!(notes[2].id, "aaa-newer");
        let rendered = {
            let mut n = newer.clone();
            n.superseded = true;
            n.render()
        };
        let parsed = Note::parse("aaa-newer", &rendered).unwrap();
        assert_eq!(parsed.seq, Some(2));
        assert!(parsed.superseded);
        assert!(marks_replaced("SUPERSEDED: use queue Y"));
        assert!(marks_replaced("REVERSED: use 16"));
        assert!(!marks_replaced("REVERSED the polarity"));
        assert!(Note::parse(
            "x",
            &sample().render().replace("created:", "seq: no\ncreated:")
        )
        .is_err());
    }

    #[test]
    fn outcome_rules_and_append() {
        assert!(validate_outcome("No, GET only.").is_ok());
        assert!(validate_outcome("").is_err());
        assert!(validate_outcome("a\nb").is_err());
        assert!(validate_outcome(&"x".repeat(MAX_SUMMARY + 1)).is_err());
        assert!(validate_outcome(&"é".repeat(MAX_SUMMARY)).is_ok());
        assert_eq!(
            append_outcome("Line one.", "No, GET only."),
            "Line one.\n\nOutcome: No, GET only."
        );
        assert_eq!(append_outcome("", "Done."), "Outcome: Done.");
    }
}
