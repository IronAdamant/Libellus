//! `libellus ready [--json]`: one line saying whether the store is set up.
//! Reads counters only; never writes.

use crate::board;
use crate::json::Value;
use crate::store::Store;
use crate::VERSION;

pub fn run(argv: &[String]) -> i32 {
    let mut json = false;
    for a in argv {
        match a.as_str() {
            "--json" => json = true,
            other => {
                eprintln!(
                    "error: ready takes only --json, got \"{}\"",
                    crate::fsx::clip(other, 40)
                );
                return 2;
            }
        }
    }
    let (state, summary) = answer();
    let ready = state == "ready" || state == "missing";
    if json {
        let line = Value::obj(vec![
            ("tool", Value::str("libellus")),
            ("version", Value::str(VERSION)),
            ("ready", Value::Bool(ready)),
            ("state", Value::str(state)),
            ("summary", Value::String(crate::fsx::clip(&summary, 159))),
            ("fix", Value::Null),
        ])
        .to_json();
        println!("{line}");
    } else {
        println!("{summary}");
    }
    0
}

/// The state and the one line of facts.
fn answer() -> (&'static str, String) {
    let store = match Store::find() {
        Ok(Some(s)) => s,
        Ok(None) => return ("missing", "no store; the first write creates it".into()),
        Err(e) => return ("damaged", e),
    };
    let notes = count_notes(&store);
    let open = match board::load(&store) {
        Ok(b) => b
            .tasks
            .values()
            .filter(|t| board::is_open(&t.status))
            .count(),
        Err(e) => return ("damaged", format!("board: {e}")),
    };
    let reading = match crate::meter::load(&store) {
        Ok(r) => r
            .last()
            .map(|r| format!("{} {}% at {}", r.limit, r.percent, &r.ts[11..16]))
            .unwrap_or_else(|| "no meter reading".into()),
        Err(e) => return ("damaged", e),
    };
    (
        "ready",
        format!("{notes} notes, {open} open board items, latest reading: {reading}"),
    )
}

/// Every note file of every agent, in folders too (an id such as `a/b` is
/// `a/b.md`). Counts names only; a link is not followed.
fn count_notes(store: &Store) -> usize {
    store
        .agents()
        .unwrap_or_default()
        .iter()
        .filter_map(|agent| store.notes_dir(agent).ok())
        .map(|dir| count_md(&dir, 0))
        .sum()
}

fn count_md(dir: &std::path::Path, depth: usize) -> usize {
    // An id has at most a few parts; a deeper tree is not a note tree.
    if depth > 8 {
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => n += count_md(&e.path(), depth + 1),
            Ok(t) if t.is_file() && name.ends_with(".md") => n += 1,
            _ => {}
        }
    }
    n
}
