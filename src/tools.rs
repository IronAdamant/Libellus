//! The tool table: what an agent can do, over MCP or the CLI.

use crate::compact_out;
use crate::json::Value;
use crate::note::{self, Note};
use crate::promote;
use crate::store::Store;
use crate::tool::{Args, Kind, Param, Tool};

pub const GROUPS: &[&str] = &["core", "ledger", "board"];

/// Tools that write nothing but their own rebuildable cache. The ledger and
/// doctor tools can write (archive, fix), and the brief closes what expired
/// (`expire`), so they are not listed.
pub const READ_ONLY: &[&str] = &[
    "libellus_get",
    "libellus_ls",
    "libellus_board",
    "libellus_capsule_inoculation",
];

/// An optional parameter. `doc` is empty for a batch item's fields.
const fn opt(name: &'static str, kind: Kind, doc: &'static str) -> Param {
    Param {
        name,
        kind,
        required: false,
        doc,
        choices: &[],
    }
}

/// A required parameter.
const fn req(name: &'static str, kind: Kind, doc: &'static str) -> Param {
    Param {
        name,
        kind,
        required: true,
        doc,
        choices: &[],
    }
}

/// A string parameter limited to `choices`, sent as a schema enum.
const fn one_of(
    name: &'static str,
    required: bool,
    doc: &'static str,
    choices: &'static [&'static str],
) -> Param {
    Param {
        name,
        kind: Kind::Str,
        required,
        doc,
        choices,
    }
}

const AGENT: Param = req("agent", Kind::Str, "Agent.");

const NOTE_ID: Param = req("id", Kind::Str, "Note id.");

const PROJECT_ROOT: Param = opt("project_root", Kind::Str, "Repo root.");
const ALLOW_HOME_ROOT: Param = opt("allow_home_root", Kind::Bool, "Allow $HOME.");
const VERBOSE: Param = opt("verbose", Kind::Bool, "Full output.");
const MAX_BYTES: Param = opt("max_bytes", Kind::UInt, "Byte cap.");

pub static TOOLS: &[Tool] = &[
    Tool {
        name: "libellus_note",
        group: "core",
        description: "Write private notes (decision, dead-end, finding, question, context=state). notes=batch.",
        params: &[
            AGENT,
            opt(
                "notes",
                Kind::Batch(NOTE_FIELDS, crate::note_cmd::MAX_BATCH),
                "Batch.",
            ),
            one_of("kind", false, "Required without notes.", note::KINDS),
            opt(
                "summary",
                Kind::Str,
                "Required without notes; up to 200 characters (longer: cut at a word, kept whole in body).",
            ),
            opt("body", Kind::Str, "Detail."),
            opt("id", Kind::Str, "Slug."),
            one_of("status", false, "Default open (question).", note::STATUSES),
            opt("evidence", Kind::StrList, "tool:ref list."),
            opt("tags", Kind::StrList, "Tags."),
            opt("lane", Kind::Str, "Lane."),
            opt("supersedes", Kind::StrList, "Retired ids."),
            opt("capsule", Kind::Object(CAPSULE_FIELDS), "Dead-end capsule."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
        ],
        run: crate::note_cmd::add,
    },
    Tool {
        name: "libellus_get",
        group: "core",
        description: "Read one note by id; flags external edits as drifted.",
        params: &[AGENT, NOTE_ID, PROJECT_ROOT, ALLOW_HOME_ROOT],
        run: note_get,
    },
    Tool {
        name: "libellus_resolve",
        group: "core",
        description: "Close notes with outcome; items=batch. Resolved needs supersede or SUPERSEDED:/REVERSED:.",
        params: &[
            AGENT,
            opt(
                "items",
                Kind::Batch(RESOLVE_FIELDS, crate::note_cmd::MAX_BATCH),
                "Batch.",
            ),
            opt("id", Kind::Str, "Required without items."),
            opt("outcome", Kind::Str, "Required without items; <=200 chars."),
            opt("supersede", Kind::Bool, "Mark replaced."),
            opt("lane", Kind::Str, "Close lane."),
            opt("keep", Kind::StrList, "Renew/reopen questions."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
        ],
        run: crate::note_cmd::resolve,
    },
    Tool {
        name: "libellus_ls",
        group: "core",
        description: "List notes, newest page, oldest first.",
        params: &[
            AGENT,
            one_of("kind", false, "Kind.", note::KINDS),
            one_of("status", false, "Status.", note::STATUSES),
            opt("limit", Kind::UInt, "Default 50."),
            opt("offset", Kind::UInt, "Skip newest."),
            opt("before_id", Kind::Str, "Cursor."),
            opt("bodies", Kind::Bool, "Include bodies."),
            opt("expired", Kind::Bool, "Expired only."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
            VERBOSE,
            MAX_BYTES,
        ],
        run: note_ls,
    },
    Tool {
        name: "libellus_brief",
        group: "core",
        description: "Session-start/compaction brief: state, board, questions, decisions, dead ends, findings, costs.",
        params: &[
            AGENT,
            opt("max_items", Kind::UInt, "Max/section (<=50)."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
            VERBOSE,
            MAX_BYTES,
        ],
        run: brief,
    },
    Tool {
        name: "libellus_promote",
        group: "core",
        description: "Share note to Relatum (default) or docs/decisions & docs/invariants.md (target=docs).",
        params: &[
            AGENT,
            NOTE_ID,
            opt("scope", Kind::Str, "Relatum scope."),
            one_of("target", false, "relatum|docs.", promote::TARGETS),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
        ],
        run: promote_note,
    },
    Tool {
        name: "libellus_capsule_inoculation",
        group: "core",
        description: "Format a FailureCapsule dead-end note into a compact Gen-2 inoculation block.",
        params: &[
            NOTE_ID,
            opt("agent", Kind::Str, "Agent."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
            VERBOSE,
            MAX_BYTES,
        ],
        run: crate::inoculation::run_mcp,
    },
    Tool {
        name: "libellus_spend",
        group: "ledger",
        description: "Record step tokens/cost or usage meter (limit+percent).",
        params: &[
            AGENT,
            opt("limit", Kind::Str, "Meter."),
            opt("percent", Kind::UInt, "Percent."),
            opt("task", Kind::Str, "Task."),
            opt("step", Kind::Str, "Step."),
            opt("model", Kind::Str, "Model."),
            opt("tokens_in", Kind::UInt, "In."),
            opt("tokens_out", Kind::UInt, "Out."),
            opt("cache_read", Kind::UInt, "Cache read."),
            opt("cache_write", Kind::UInt, "Cache write."),
            opt("context", Kind::UInt, "Context."),
            opt("key", Kind::Str, "Dedup key."),
            opt("at", Kind::Str, "UTC time."),
            opt("cost_micro_usd", Kind::UInt, "Micro-USD."),
            opt("note", Kind::Str, "Note."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
        ],
        run: spend,
    },
    Tool {
        name: "libellus_ledger",
        group: "ledger",
        description: "Spend totals, meter, archive, quality KPIs (ablation), or record outcome.",
        params: &[
            opt("agent", Kind::Str, "Omit=all."),
            opt("task", Kind::Str, "Task."),
            opt("step", Kind::Str, "Step."),
            opt("limit", Kind::Str, "Meter."),
            opt("archive", Kind::Bool, "With agent only."),
            opt("ablation", Kind::Bool, "KPI report; alone."),
            opt("outcome", Kind::FreeObject, "Record outcome; alone."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
            VERBOSE,
            MAX_BYTES,
        ],
        run: ledger_report,
    },
    Tool {
        name: "libellus_doctor",
        group: "core",
        description: "Diagnose setup and scan files. Read-only unless fix.",
        params: &[
            opt("fix", Kind::Bool, "Reap stale temps/locks."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
            VERBOSE,
            MAX_BYTES,
        ],
        run: crate::doctor::run,
    },
    Tool {
        name: "libellus_plan",
        group: "board",
        description: "Update board atomically. One bad op writes nothing. A task with an open child cannot be done. outline: - [ ] todo, [~] doing, [!] blocked, [x] done, [-] dropped.",
        params: &[
            AGENT,
            opt("ops", Kind::Objects(OP_FIELDS, crate::plan::MAX_OPS), "Board ops."),
            opt("outline", Kind::Str, "Checkbox tree."),
            opt("parent", Kind::Str, "Outline parent."),
            opt("replace", Kind::Str, "Replace project."),
            opt("restore", Kind::Str, "Restore archive; alone."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
        ],
        run: crate::plan::run,
    },
    Tool {
        name: "libellus_board",
        group: "board",
        description: "Read shared task board as checkbox tree with counts.",
        params: &[
            AGENT,
            opt("owner", Kind::Str, "Owner."),
            opt("project", Kind::Str, "Project."),
            opt("open_only", Kind::Bool, "Default true."),
            opt("include_archived", Kind::Bool, "Include archive."),
            PROJECT_ROOT,
            ALLOW_HOME_ROOT,
            VERBOSE,
            MAX_BYTES,
        ],
        run: crate::board_view::run,
    },
];

// Batch item fields carry no docs: the single form and the parent's
// description already say what each field is.

pub(crate) const CAPSULE_FIELDS: &[Param] = &[
    req("attempt", Kind::Str, "Attempt id."),
    one_of(
        "failure_class",
        true,
        "Failure kind.",
        crate::capsule::FAILURE_CLASSES,
    ),
    one_of("next_role", true, "Next role.", crate::capsule::NEXT_ROLES),
    req("brief_attribution_checked", Kind::Bool, "Must be true."),
    opt("failing_command", Kind::Str, "Command."),
    opt("error_signature", Kind::Str, "Error line."),
    opt("causal_fact", Kind::Str, "Root cause."),
    opt("forbidden_dead_end", Kind::Str, "Do not retry."),
    opt("guardrail", Kind::Str, "Guardrail."),
    opt("target_scope", Kind::StrList, "Paths."),
    opt("exit_code", Kind::Int, "Exit code."),
    opt("source_location", Kind::Str, "File:line."),
    opt("root_error", Kind::Str, "Root error."),
    opt("defect_trigger_symptom", Kind::Str, "Causal chain."),
    opt("one_guardrail", Kind::Str, "Guardrail."),
];

pub(crate) const NOTE_FIELDS: &[Param] = &[
    req("kind", Kind::Str, ""),
    req("summary", Kind::Str, ""),
    opt("body", Kind::Str, ""),
    opt("id", Kind::Str, ""),
    opt("status", Kind::Str, ""),
    opt("evidence", Kind::StrList, ""),
    opt("tags", Kind::StrList, ""),
    opt("lane", Kind::Str, ""),
    opt("supersedes", Kind::StrList, ""),
    opt("capsule", Kind::FreeObject, ""),
];

pub(crate) const RESOLVE_FIELDS: &[Param] = &[
    req("id", Kind::Str, ""),
    req("outcome", Kind::Str, ""),
    opt("supersede", Kind::Bool, ""),
];

const ADD_FIELDS: &[Param] = &[
    req("title", Kind::Str, ""),
    opt("id", Kind::Str, ""),
    opt("parent", Kind::Str, "Omit=project."),
    opt("owner", Kind::Str, "Default: you."),
    one_of("status", false, "", crate::board::STATUSES),
    opt("waits_on", Kind::Str, ""),
    opt("edges", Kind::StrList, "<kind>:<id>."),
];

const SET_FIELDS: &[Param] = &[
    req("id", Kind::Str, ""),
    one_of("status", false, "", crate::board::STATUSES),
    opt("title", Kind::Str, ""),
    opt("parent", Kind::Str, "\"\"=project."),
    opt("owner", Kind::Str, ""),
    opt("if_assignee", Kind::Str, "Only if owner."),
    opt("outcome", Kind::Str, "\"\" clears."),
    opt("waits_on", Kind::Str, "Id/text; \"\" clears."),
    opt("edges", Kind::StrList, "<kind>:<id>."),
    opt("evidence", Kind::StrList, ""),
];

const OP_FIELDS: &[Param] = &[
    opt("add", Kind::Object(ADD_FIELDS), ""),
    opt("set", Kind::Object(SET_FIELDS), ""),
    opt("remove", Kind::Str, "Delete childless todo."),
];

fn note_get(a: &Args) -> Result<Value, String> {
    let store = Store::open_with(&a.root_opts())?;
    let agent = a.str("agent").unwrap_or_default();
    let id = a.str("id").unwrap_or_default();
    Ok(note_full(&note::load_one(&store, agent, id)?))
}

/// Every field of one note. The body is not cut: this is a single note, not a list.
pub fn note_full(n: &Note) -> Value {
    let mut p = vec![
        ("id", Value::str(&n.id)),
        ("ref", Value::String(note::note_ref(&n.agent, &n.id))),
        ("kind", Value::str(&n.kind)),
        ("status", Value::str(&n.status)),
        ("summary", Value::str(&n.summary)),
        ("agent", Value::str(&n.agent)),
        ("created", Value::str(&n.created)),
        (
            "evidence",
            Value::Array(n.evidence.iter().map(Value::str).collect()),
        ),
        (
            "tags",
            Value::Array(n.tags.iter().map(Value::str).collect()),
        ),
        ("body", Value::str(&n.body)),
    ];
    if let Some(seq) = n.seq {
        p.push(("seq", Value::uint(seq)));
    }
    if n.superseded {
        p.push(("superseded", Value::Bool(true)));
    }
    if let Some(pr) = &n.promoted {
        p.push(("promoted", Value::str(pr)));
    }
    if let Some(c) = &n.capsule {
        p.push(("capsule", c.to_value()));
    }
    push_lane(&mut p, n);
    push_stamp(&mut p, n);
    Value::obj(p)
}

/// `lane` and `renewed`, when the note has them.
fn push_lane(p: &mut Vec<(&'static str, Value)>, n: &Note) {
    if let Some(l) = &n.lane {
        p.push(("lane", Value::str(l)));
    }
    if let Some(r) = &n.renewed {
        p.push(("renewed", Value::str(r)));
    }
    if let Some(x) = &n.expired {
        p.push(("expired", Value::str(x)));
    }
}

/// `stamp` when the note has one, and `drifted: true` when the file no
/// longer matches it. A note with no stamp reads as it did before 1.6.0.
fn push_stamp(p: &mut Vec<(&'static str, Value)>, n: &Note) {
    if let Some(stamp) = &n.stamp {
        p.push(("stamp", Value::str(stamp)));
        if n.drifted {
            p.push(("drifted", Value::Bool(true)));
        }
    }
}

/// Most characters of a body `libellus_ls` returns, as whole lines and
/// sentences; `libellus_get` returns the whole body.
const LS_BODY_CHARS: usize = 4000;

fn note_value(n: &Note, body: bool) -> Value {
    let mut p = vec![
        ("id", Value::str(&n.id)),
        ("kind", Value::str(&n.kind)),
        ("status", Value::str(&n.status)),
        ("summary", Value::str(&n.summary)),
        ("created", Value::str(&n.created)),
    ];
    if let Some(seq) = n.seq {
        p.push(("seq", Value::uint(seq)));
    }
    if n.superseded {
        p.push(("superseded", Value::Bool(true)));
    }
    if !n.evidence.is_empty() {
        p.push((
            "evidence",
            Value::Array(n.evidence.iter().map(Value::str).collect()),
        ));
    }
    if let Some(pr) = &n.promoted {
        p.push(("promoted", Value::str(pr)));
    }
    if let Some(c) = &n.capsule {
        p.push(("capsule", c.to_value()));
    }
    push_lane(&mut p, n);
    push_stamp(&mut p, n);
    if body {
        if n.body.chars().count() > LS_BODY_CHARS {
            let head = crate::text::head(&n.body, LS_BODY_CHARS);
            p.push(("body", Value::String(head.kept)));
            p.push(("truncated", Value::Bool(true)));
            p.push((
                "rest",
                Value::String(crate::tool::localize(&format!(
                    "{} more characters: libellus_get --id {}",
                    head.left, n.id
                ))),
            ));
        } else {
            p.push(("body", Value::str(&n.body)));
        }
    }
    Value::obj(p)
}

fn note_ls(a: &Args) -> Result<Value, String> {
    let Some(store) = Store::find_with(&a.root_opts())? else {
        return Ok(Value::obj(vec![
            ("notes", Value::Array(Vec::new())),
            ("total", Value::uint(0)),
            ("offset", Value::uint(0)),
            ("returned", Value::uint(0)),
            ("truncated", Value::Bool(false)),
            ("next_offset", Value::Null),
            ("next_before_id", Value::Null),
            ("message", Value::str("no notes yet")),
        ]));
    };
    let loaded = note::load_all(&store, a.str("agent").unwrap_or_default())?;
    let all = loaded.notes;
    let expired = a.bool("expired");
    let keep = |n: &Note| {
        a.str("kind").is_none_or(|k| n.kind == k)
            && a.str("status").is_none_or(|s| n.status == s)
            && expired.is_none_or(|x| n.expired.is_some() == x)
    };
    // Each kept note with its place in the full list.
    let filtered: Vec<(usize, &Note)> = all.iter().enumerate().filter(|(_, n)| keep(n)).collect();
    let total = filtered.len();
    let limit = a.uint("limit").unwrap_or(50) as usize;
    let offset = a.uint("offset").unwrap_or(0) as usize;
    // before_id is the stable cursor. It is placed by the list's own order
    // (seq, or created then id), not by finding it in this filtered list, so
    // it still works after the cursor note was resolved, re-filtered or
    // deleted. `older` is how many filtered notes sort before the cursor.
    let older = match a.str("before_id") {
        Some(cursor) => {
            let rank = cursor_rank(&all, cursor)?;
            filtered.iter().take_while(|(at, _)| *at < rank).count()
        }
        None => total,
    };
    // Newest notes are at the end. offset skips that many, then limit keeps
    // the newest of what remains. offset 0 with no before_id is the 1.0.0 page.
    let end = older.saturating_sub(offset);
    let start = end.saturating_sub(limit);
    let notes: Vec<&Note> = filtered[start..end].iter().map(|(_, n)| *n).collect();
    let truncated = start > 0;
    let returned = notes.len() as u64;
    let next_before = match notes.first() {
        Some(oldest) if truncated => Value::String(cursor_of(oldest)),
        _ => Value::Null,
    };
    // next_offset is absolute: the offset to pass without before_id for the
    // next older page, counted from the newest note in this filtered list.
    let next_offset = if truncated {
        Value::uint((total - start) as u64)
    } else {
        Value::Null
    };
    let bodies = a.bool("bodies").unwrap_or(false);
    let note_vals: Vec<Value> = notes.iter().map(|n| note_value(n, bodies)).collect();
    let compact = a.compact_opts();
    // Single-note `--bodies true` without an explicit byte cap preserves the
    // existing 4,000-character sentence-clipped body contract.
    if compact.verbose || (bodies && compact.max_bytes.is_none() && note_vals.len() == 1) {
        let mut pairs = vec![
            ("notes".to_string(), Value::Array(note_vals)),
            ("total".to_string(), Value::uint(total as u64)),
            ("offset".to_string(), Value::uint(offset as u64)),
            ("returned".to_string(), Value::uint(returned)),
            ("truncated".to_string(), Value::Bool(truncated)),
            ("next_offset".to_string(), next_offset),
            ("next_before_id".to_string(), next_before),
        ];
        if !loaded.warnings.is_empty() {
            pairs.push((
                "warnings".to_string(),
                Value::Array(loaded.warnings.iter().map(Value::str).collect()),
            ));
        }
        return Ok(Value::Object(pairs));
    }
    let mut base: Vec<(&str, Value)> = vec![
        ("total", Value::uint(total as u64)),
        ("offset", Value::uint(offset as u64)),
        ("returned", Value::uint(returned)),
        ("truncated", Value::Bool(truncated)),
        ("next_offset", next_offset),
        ("next_before_id", next_before),
    ];
    if !loaded.warnings.is_empty() {
        base.push((
            "warnings",
            Value::Array(loaded.warnings.iter().map(Value::str).collect()),
        ));
    }
    Ok(compact_out::shape_items(
        base,
        "notes",
        note_vals,
        compact,
        compact_out::LIST_MAX_BYTES,
    ))
}

/// The cursor handed out as `next_before_id`: the note id, then `@` and its
/// `created` time, then `@` and its `seq` when it has one. The id alone is
/// also accepted while that note still exists.
fn cursor_of(n: &Note) -> String {
    match n.seq {
        Some(seq) => format!("{}@{}@{seq}", n.id, n.created),
        None => format!("{}@{}", n.id, n.created),
    }
}

/// How many notes of the full list sort before the cursor. A cursor that
/// names a stored note uses that note's place. A cursor whose note is gone is
/// placed by its key, by merging a stand-in note into the list order.
fn cursor_rank(all: &[Note], cursor: &str) -> Result<usize, String> {
    let mut parts = cursor.split('@');
    let id = parts.next().unwrap_or_default();
    let created = parts.next();
    let seq = parts.next();
    let bad = || {
        format!(
            "before_id \"{}\" is not a cursor. Pass next_before_id from the previous page, or a note id.",
            crate::fsx::clip(cursor, 80)
        )
    };
    if parts.next().is_some() || id.is_empty() {
        return Err(bad());
    }
    if let Some(at) = all.iter().position(|n| n.id == id) {
        return Ok(at);
    }
    let Some(created) = created else {
        return Err(format!(
            "before_id \"{}\" names no note. Pass next_before_id from the previous page, which still works after that note is deleted.",
            crate::fsx::clip(id, 80)
        ));
    };
    if !crate::fsx::valid_timestamp(created) {
        return Err(bad());
    }
    let seq = match seq {
        Some(v) => Some(note::parse_seq(v).map_err(|_| bad())?),
        None => None,
    };
    let mut merged: Vec<Note> = all.to_vec();
    merged.push(Note {
        id: id.to_string(),
        kind: String::new(),
        status: String::new(),
        summary: String::new(),
        agent: String::new(),
        created: created.to_string(),
        evidence: Vec::new(),
        tags: Vec::new(),
        promoted: None,
        seq,
        superseded: false,
        lane: None,
        renewed: None,
        expired: None,
        capsule: None,
        body: String::new(),
        stamp: None,
        drifted: false,
        extra: Vec::new(),
    });
    note::sort_notes(&mut merged);
    Ok(merged
        .iter()
        .position(|n| n.id == id && n.kind.is_empty())
        .unwrap_or(merged.len()))
}

fn brief(a: &Args) -> Result<Value, String> {
    crate::brief::run(a)
}

fn promote_note(a: &Args) -> Result<Value, String> {
    promote::promote_to_with(
        a.str("agent").unwrap_or_default(),
        a.str("id").unwrap_or_default(),
        a.str("scope"),
        a.str("target"),
        &a.root_opts(),
    )
}

fn spend(a: &Args) -> Result<Value, String> {
    crate::ledger_cmd::spend(a)
}

/// Totals, opt-in ablation KPI report, or with `archive` set, move one agent's
/// ledger aside. The agent is optional for totals, so `LIBELLUS_AGENT` fills
/// it only for archive.
fn ledger_report(a: &Args) -> Result<Value, String> {
    let root_opts = a.root_opts();
    let compact = a.compact_opts();
    if let Some(outcome) = a.get("outcome") {
        if a.bool("ablation") == Some(true)
            || a.bool("archive") == Some(true)
            || a.has("agent")
            || a.has("task")
            || a.has("step")
            || a.has("limit")
        {
            return Err(
                "outcome stands alone; drop ablation, archive, agent, task, step and limit".into(),
            );
        }
        return crate::ablation::record_outcome_value_with(outcome, &root_opts);
    }
    if a.bool("ablation") == Some(true) {
        if a.bool("archive") == Some(true)
            || a.has("agent")
            || a.has("task")
            || a.has("step")
            || a.has("limit")
        {
            return Err("ablation stands alone; drop archive, agent, task, step and limit".into());
        }
        let val = crate::ablation::report_with(&root_opts, None)?;
        return Ok(compact_out::shape_value(
            val,
            compact,
            compact_out::REPORT_MAX_BYTES,
        ));
    }
    if a.bool("archive") != Some(true) {
        return crate::ledger_cmd::report(a);
    }
    if a.has("task") || a.has("step") {
        return Err("archive takes only agent; drop task and step".into());
    }
    let agent = match a.str("agent") {
        Some(name) => name.to_string(),
        None => std::env::var("LIBELLUS_AGENT")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or("archive needs agent. Pass agent, or set LIBELLUS_AGENT.")?,
    };
    crate::ledger_cmd::archive_with(&agent, &root_opts)
}
