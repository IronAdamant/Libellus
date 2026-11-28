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

fn count_notes(store: &Store) -> usize {
    let mut n = 0;
    for agent in store.agents().unwrap_or_default() {
        if let Ok(dir) = store.notes_dir(&agent) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                n += rd
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().ends_with(".md"))
                    .count();
            }
        }
    }
    n
}
