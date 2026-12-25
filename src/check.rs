//! `libellus check`: read every note and ledger and report damage.

use crate::fsx;
use crate::json::Value;
use crate::ledger;
use crate::note;
use crate::root_ctx::RootOpts;
use crate::store::Store;

/// What a read of the whole store found. Nothing is changed by the scan.
pub struct Scan {
    pub agents: Vec<Value>,
    pub problems: Vec<String>,
    /// Notes changed outside Libellus since their stamp. Still readable, so
    /// a warning and never a failure.
    pub drifted: Vec<String>,
    /// Unknown frontmatter keys from a newer writer: kept, so a warning and
    /// never a failure. `<what>: unknown key <k>, kept`.
    pub warnings: Vec<String>,
    pub strays: Vec<String>,
    pub notes_total: usize,
    pub ledger_entries_total: usize,
    pub outcomes_count: usize,
    pub open_board_tasks: usize,
    pub board_tasks: usize,
    pub archived_projects: usize,
    pub readings_count: usize,
    pub latest_reading: Option<String>,
}

pub fn run() -> Result<Value, String> {
    run_with(&RootOpts::default())
}

pub fn run_with(opts: &RootOpts) -> Result<Value, String> {
    let Some(store) = Store::find_with(opts)? else {
        return Ok(Value::obj(vec![
            ("ok", Value::Bool(true)),
            (
                "message",
                Value::str("no store yet; the first write creates it"),
            ),
        ]));
    };
    let removed = crate::reap::reap_abandoned(&store.dir);
    let scan = scan(&store)?;
    if !scan.problems.is_empty() {
        return Err(scan.problems.join("; "));
    }
    Ok(Value::obj(vec![
        ("ok", Value::Bool(true)),
        ("agents", Value::Array(scan.agents)),
        (
            "board",
            Value::obj(vec![
                ("tasks", Value::uint(scan.board_tasks as u64)),
                (
                    "archived_projects",
                    Value::uint(scan.archived_projects as u64),
                ),
            ]),
        ),
        (
            "removed",
            Value::Array(
                removed
                    .iter()
                    .map(|s| Value::str(fsx::clip(s, 300)))
                    .collect(),
            ),
        ),
        (
            "drifted",
            Value::Array(scan.drifted.iter().map(Value::str).collect()),
        ),
        (
            "warnings",
            Value::Array(
                scan.warnings
                    .iter()
                    .map(|s| Value::str(fsx::clip(s, 300)))
                    .collect(),
            ),
        ),
        (
            "stray_temp_files",
            Value::Array(
                scan.strays
                    .iter()
                    .map(|s| Value::str(fsx::clip(s, 300)))
                    .collect(),
            ),
        ),
    ]))
}

/// Read-only integrity probe matching `ready` and `check`: returns every store
/// damage problem (`ERROR (damaged)`) without writing or locking any file.
pub fn integrity_problems(store: &Store) -> Vec<String> {
    match scan(store) {
        Ok(s) => s.problems,
        Err(e) => vec![e],
    }
}

/// Attach non-empty store-integrity problems to a read tool's JSON object
/// (`store_health: "ERROR"`, `store_integrity_errors`, and deduplicated
/// `warnings`) without altering healthy responses (`C1-CB-9`).
pub fn attach_integrity_warnings(value: &mut Value, problems: &[String]) {
    if problems.is_empty() {
        return;
    }
    let Value::Object(pairs) = value else {
        return;
    };
    let clipped: Vec<String> = problems
        .iter()
        .map(|p| fsx::clip(p, 300).to_string())
        .collect();
    let health = Value::str(crate::velum::health::HealthState::Error.as_str());
    if let Some((_, slot)) = pairs.iter_mut().find(|(k, _)| k == "store_health") {
        *slot = health;
    } else {
        pairs.push(("store_health".to_string(), health));
    }
    let err_arr = Value::Array(clipped.iter().map(Value::str).collect());
    if let Some((_, slot)) = pairs
        .iter_mut()
        .find(|(k, _)| k == "store_integrity_errors")
    {
        *slot = err_arr;
    } else {
        pairs.push(("store_integrity_errors".to_string(), err_arr));
    }
    if let Some((_, Value::Array(existing))) = pairs.iter_mut().find(|(k, _)| k == "warnings") {
        for msg in &clipped {
            if !existing.iter().any(|v| v.as_str() == Some(msg.as_str())) {
                existing.push(Value::str(msg));
            }
        }
    } else {
        pairs.push((
            "warnings".to_string(),
            Value::Array(clipped.iter().map(Value::str).collect()),
        ));
    }
}

/// Read every note, ledger and board file. Read-only: `check` reaps first,
/// `doctor` does not.
pub fn scan(store: &Store) -> Result<Scan, String> {
    let mut agents = Vec::new();
    let mut problems = Vec::new();
    let mut drifted = Vec::new();
    let mut warnings = Vec::new();
    let mut strays = Vec::new();
    let mut notes_total = 0usize;
    let mut ledger_entries_total = 0usize;
    for agent in store.agents()? {
        let agent_dir = store.agent_dir(&agent)?;
        if let Err(e) = crate::seq::read_counter(&agent_dir.join("seq")) {
            problems.push(e);
        }
        let mut agent_notes = 0usize;
        match note::load_all(store, &agent) {
            Ok(loaded) => {
                problems.extend(loaded.warnings);
                drifted.extend(
                    loaded
                        .notes
                        .iter()
                        .filter(|n| n.drifted)
                        .map(|n| crate::note::note_ref(&agent, &n.id)),
                );
                for n in &loaded.notes {
                    warnings.extend(note::extra_warnings(
                        &note::note_ref(&agent, &n.id),
                        &n.extra,
                    ));
                }
                agent_notes = loaded.notes.len();
                notes_total += agent_notes;
            }
            Err(e) => problems.push(e),
        }
        let mut agent_ledger = 0usize;
        match ledger::read(store, &agent) {
            Ok(ledger_read) => {
                problems.extend(ledger_read.warnings.iter().cloned());
                if ledger_read.torn && ledger_read.warnings.is_empty() {
                    problems.push(format!("ledger ({agent}): ends in a partial line"));
                }
                if let Some(over) = ledger_read.sum().1 {
                    let path = store.ledger_path(&agent)?;
                    problems.push(ledger::overflow_text(&path, over.line));
                }
                agent_ledger = ledger_read.entries.len();
                ledger_entries_total += agent_ledger;
            }
            Err(e) => problems.push(e),
        }
        match check_archives(store, &agent) {
            Ok(p) => problems.extend(p),
            Err(e) => problems.push(e),
        }
        agents.push(Value::obj(vec![
            ("agent", Value::str(&agent)),
            ("notes", Value::uint(agent_notes as u64)),
            ("ledger_entries", Value::uint(agent_ledger as u64)),
        ]));
        find_temps(&agent_dir, &mut strays);
    }
    let (board_tasks, open_board_tasks, archived_projects) =
        check_board(store, &mut problems, &mut warnings);
    let outcomes_count = match crate::ablation::load(store) {
        Ok(list) => list.len(),
        Err(e) => {
            problems.push(e);
            0
        }
    };
    let (readings_count, latest_reading) = match crate::meter::load(store) {
        Ok(r) => {
            let latest = r
                .last()
                .map(|r| format!("{} {}% at {}", r.limit, r.percent, &r.ts[11..16]));
            (r.len(), latest)
        }
        Err(e) => {
            problems.push(e);
            (0, None)
        }
    };
    if let Ok(dir) = crate::board::board_dir(store) {
        find_temps(&dir, &mut strays);
    }
    Ok(Scan {
        agents,
        problems,
        drifted,
        warnings,
        strays,
        notes_total,
        ledger_entries_total,
        outcomes_count,
        open_board_tasks,
        board_tasks,
        archived_projects,
        readings_count,
        latest_reading,
    })
}

/// Damaged task files, orphans, a closed task with an open child, a closed
/// project that was not archived, a damaged counter or archive.
fn check_board(
    store: &Store,
    problems: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> (usize, usize, usize) {
    use crate::board::{self, is_open};
    let live = match board::load(store) {
        Ok(b) => b,
        Err(e) => {
            problems.push(e);
            return (0, 0, 0);
        }
    };
    for w in &live.warnings {
        if w.contains("not on the live board (archived or removed)") {
            warnings.push(w.clone());
        } else {
            problems.push(w.clone());
        }
    }
    let mut ids: Vec<&String> = live.tasks.keys().collect();
    ids.sort();
    let mut open_tasks = 0usize;
    for id in ids {
        let t = &live.tasks[id];
        warnings.extend(note::extra_warnings(&format!("board task {id}"), &t.extra));
        if is_open(&t.status) {
            open_tasks += 1;
            continue;
        }
        let open: Vec<&str> = live
            .children(id)
            .iter()
            .filter(|c| live.get(c).is_some_and(|c| is_open(&c.status)))
            .map(String::as_str)
            .collect();
        if !open.is_empty() {
            problems.push(format!(
                "board task \"{id}\" is {} but has open children ({}). Set it back to todo or doing with libellus_plan, or close the children.",
                t.status,
                open.join(", ")
            ));
        }
        if t.parent.is_empty() {
            problems.push(format!(
                "board project \"{id}\" is closed but still on the live board (a write was cut short). The next libellus_plan call archives it."
            ));
        }
    }
    if let Ok(dir) = board::board_dir(store) {
        if let Err(e) = crate::seq::read_counter(&dir.join("seq")) {
            problems.push(e);
        }
    }
    let archived = match board::load_archive(store) {
        Ok(list) => {
            for a in &list {
                for w in &a.board.warnings {
                    if w.contains("not on the live board (archived or removed)") {
                        warnings.push(w.clone());
                    } else {
                        problems.push(w.clone());
                    }
                }
            }
            list.len()
        }
        Err(e) => {
            problems.push(e);
            0
        }
    };
    (live.tasks.len(), open_tasks, archived)
}

/// Archived ledgers are kept and are not part of the live cap. A damaged
/// archive is still an error. The file-size cap applies only to the live ledger.
fn check_archives(store: &Store, agent: &str) -> Result<Vec<String>, String> {
    let dir = store.archive_dir(agent)?;
    let rd = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", dir.display())),
    };
    let mut problems = Vec::new();
    for entry in rd {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.ends_with(".jsonl") {
            continue;
        }
        match ledger::read_at(&path, agent, false) {
            Ok(read) => {
                problems.extend(read.warnings.iter().cloned());
                if let Some(over) = read.sum().1 {
                    problems.push(ledger::overflow_text(&path, over.line));
                }
            }
            Err(err) => problems.push(err),
        }
    }
    Ok(problems)
}

fn find_temps(dir: &std::path::Path, out: &mut Vec<String>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                find_temps(&p, out);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.') && n.contains(".tmp-"))
            {
                out.push(p.display().to_string());
            }
        }
    }
}
