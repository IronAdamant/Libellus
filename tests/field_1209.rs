//! The 2026-12-09 field report: ages and stale state in the brief, near-
//! duplicate open questions, "looks answered", partial note batches, and
//! no line cut in the middle.
mod common;
use common::*;
use libellus::fsx;
use libellus::json::{self, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn cli_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut c = Command::new(CLI);
    c.args(args)
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_TOOLS")
        .env_remove("LIBELLUS_DISABLE")
        .env_remove("LIBELLUS_STATE_DAYS")
        .env_remove("LIBELLUS_DOING_DAYS")
        .env_remove("SWARMNOTES_DIR")
        .env("LIBELLUS_AGENT", "main");
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

fn ok_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = cli_env(dir, args, env);
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn ok(dir: &Path, args: &[&str]) -> String {
    ok_env(dir, args, &[])
}

fn parsed(text: &str) -> Value {
    json::parse(text.trim()).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn days_ago(days: i64) -> String {
    fsx::iso_of(fsx::now_secs() - days * 86_400)
}

/// A note as a writer before 1.2 left it: no seq, no stamp.
fn hand_note(dir: &Path, id: &str, kind: &str, summary: &str, created: &str, body: &str) {
    let notes = dir.join(".libellus/agents/main/notes");
    fs::create_dir_all(&notes).unwrap();
    let status = if kind == "question" {
        "open"
    } else {
        "resolved"
    };
    fs::write(
        notes.join(format!("{id}.md")),
        format!("---\nkind: {kind}\nstatus: {status}\nsummary: {summary}\nagent: main\ncreated: {created}\n---\n\n{body}\n"),
    )
    .unwrap();
}

fn section<'a>(text: &'a str, heading: &str) -> &'a str {
    let start = text
        .find(heading)
        .unwrap_or_else(|| panic!("no {heading}:\n{text}"));
    let rest = &text[start + heading.len()..];
    let end = rest.find("\n## ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

#[test]
fn old_state_is_left_out_and_newer_decisions_flag_it() {
    let dir = project("f1209-state");
    init(&dir);
    hand_note(
        &dir,
        "old-state",
        "context",
        "On the retry branch",
        &days_ago(10),
        "Next edit the client.",
    );
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    assert_eq!(
        state.trim_end(),
        "- none shown: the newest state note, old-state, is 10d old, over 3d (LIBELLUS_STATE_DAYS). Read it with libellus_get --id old-state; write a fresh one with libellus_note --kind context.",
        "{brief}"
    );
    // The limit is a setting.
    let wide = ok_env(&dir, &["brief"], &[("LIBELLUS_STATE_DAYS", "14")]);
    let state = section(&wide, "## Current state\n");
    assert!(
        state.starts_with("- old-state: On the retry branch (10d)\n  Next edit the client.\n"),
        "{wide}"
    );
    // A state with a later decision says so in its line, with the call
    // (1.9.0; 1.8 said it on a second line).
    hand_note(&dir, "newer-state", "context", "On main", &days_ago(2), "");
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "decision",
            "--id",
            "use-queue",
            "--summary",
            "Use a queue",
        ],
    );
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    assert!(
        state.starts_with("- newer-state: On main (2d; 1 later note may overtake it. Write a fresh state: libellus_note --kind context)\n"),
        "{brief}"
    );
    // Every note line carries its age.
    assert!(brief.contains("- use-queue: Use a queue (0m)\n"), "{brief}");
    // The reply over MCP says which state was left out.
    let reply = talk_env(
        &dir,
        call("libellus_brief", r#"{"agent":"main"}"#, 1).as_bytes(),
        &[("LIBELLUS_STATE_DAYS", "1")],
    );
    assert!(
        reply[0].contains(r#"state_left_out\":{\"id\":\"newer-state\""#),
        "{}",
        reply[0]
    );
}

#[test]
fn a_doing_task_unchanged_for_days_is_marked_stale() {
    let dir = project("f1209-stale");
    init(&dir);
    ok(
        &dir,
        &[
            "plan",
            "--outline",
            "- [ ] Order\n  - [~] Step 3\n  - [ ] Step 4\n",
        ],
    );
    let task = dir.join(".libellus/board/step-3.md");
    let text = fs::read_to_string(&task).unwrap();
    let line = text.lines().find(|l| l.starts_with("updated: ")).unwrap();
    fs::write(
        &task,
        text.replace(line, &format!("updated: {}", days_ago(5))),
    )
    .unwrap();
    let brief = ok(&dir, &["brief"]);
    let board = section(&brief, "## Board\n");
    assert!(
        // Since round 6 the mark asks the question: a stale `doing` task is
        // moved to blocked, stalled, at LIBELLUS_STALL_DAYS (7).
        board.contains("- [~] order > step-3: Step 3 (5d, stale: still doing?)\n"),
        "{brief}"
    );
    assert!(
        board.contains("- [ ] order > step-4: Step 4 (0m)\n"),
        "{brief}"
    );
    assert!(
        board.contains("Stale: 1 doing task unchanged for 3d or more: still doing? Close each or set its status with libellus_plan. At 7d with no change it moves to blocked, stalled.\n"),
        "{brief}"
    );
    let relaxed = ok_env(&dir, &["brief"], &[("LIBELLUS_DOING_DAYS", "7")]);
    assert!(
        relaxed.contains("- [~] order > step-3: Step 3 (5d)\n"),
        "{relaxed}"
    );
    assert!(!relaxed.contains("Stale:"), "{relaxed}");
}

#[test]
fn a_new_question_names_similar_open_ones_and_the_brief_folds_them() {
    let dir = project("f1209-similar");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "question",
            "--id",
            "vigil-a",
            "--summary",
            "Does Vigil need a review before the next release?",
        ],
    );
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--kind",
            "question",
            "--id",
            "vigil-b",
            "--summary",
            "The owner noted Vigil needs review; should it be done before release?",
        ],
    ));
    let similar = out.get("similar").and_then(Value::as_array).unwrap();
    assert_eq!(
        similar[0].as_str().unwrap(),
        "vigil-b: similar open question vigil-a: Does Vigil need a review before the next release?"
    );
    assert!(out
        .get("next")
        .and_then(Value::as_str)
        .unwrap()
        .contains("libellus_resolve"));
    // Both notes were written: nothing is merged or dropped on write.
    assert!(dir.join(".libellus/agents/main/notes/vigil-a.md").exists());
    // A different question names nothing; two alike in one batch name each other.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"question","id":"probatio","summary":"Should Probatio run on the engine crate?"},{"kind":"question","id":"probatio-2","summary":"Run Probatio on the engine crate, should we?"}]"#,
        ],
    ));
    let similar = out.get("similar").and_then(Value::as_array).unwrap();
    assert_eq!(similar.len(), 1, "{}", out.to_json());
    assert!(similar[0]
        .as_str()
        .unwrap()
        .starts_with("probatio-2: similar open question probatio:"));
    let brief = ok(&dir, &["brief"]);
    let open = section(&brief, "## Open questions (4)\n");
    assert!(
        open.contains("- probatio-2: Run Probatio on the engine crate, should we? (0m) [+1 similar: probatio]\n"),
        "{brief}"
    );
    assert!(open.contains("(0m) [+1 similar: vigil-a]\n"), "{brief}");
    assert_eq!(
        open.lines().filter(|l| l.starts_with("- ")).count(),
        2,
        "{brief}"
    );
    // A 1.7 reader sees nothing new in the files.
    let check = parsed(&ok(&dir, &["check"]));
    assert_eq!(check.get("warnings").map(Value::to_json), Some("[]".into()));
}

#[test]
fn a_question_a_newer_decision_answers_is_offered_with_the_ready_call() {
    let dir = project("f1209-answered");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "question",
            "--id",
            "drop-state",
            "--summary",
            "Should the brief drop state notes older than a week?",
        ],
    );
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "decision",
            "--id",
            "state-days",
            "--summary",
            "The brief drops state notes older than 7 days",
        ],
    );
    let brief = ok(&dir, &["brief"]);
    let answered = section(&brief, "## Looks answered (1)\n");
    assert!(
        answered.starts_with("- drop-state (0m): decision state-days (0m) The brief drops state notes older than 7 days\n"),
        "{brief}"
    );
    // The question stays open until someone resolves it.
    assert!(brief.contains("## Open questions (1)"), "{brief}");
    let call = answered
        .lines()
        .find_map(|l| l.strip_prefix("If right, resolve: libellus_resolve items="))
        .unwrap();
    let out = parsed(&ok(&dir, &["resolve", "--items", call]));
    assert_eq!(out.get("resolved").and_then(Value::as_u64), Some(1));
    let got = parsed(&ok(&dir, &["get", "--id", "drop-state"]));
    assert!(got
        .get("body")
        .and_then(Value::as_str)
        .unwrap()
        .contains("Outcome: Answered by decision state-days"));
    let brief = ok(&dir, &["brief"]);
    assert!(!brief.contains("## Looks answered"), "{brief}");
}

#[test]
fn long_bodies_end_at_a_sentence_with_the_call_for_the_rest() {
    let dir = project("f1209-cut");
    init(&dir);
    let body = "Each sentence here is about forty chars. ".repeat(120);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "where",
            "--summary",
            "State",
            "--body",
            &body,
        ],
    );
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    let shown = state.lines().nth(1).unwrap();
    assert!(shown.ends_with("forty chars."), "{brief}");
    assert!(!brief.contains("..."), "{brief}");
    assert!(
        state
            .lines()
            .nth(2)
            .unwrap()
            .ends_with("more characters of this note: libellus_get --id where"),
        "{brief}"
    );
    let ls = parsed(&ok(&dir, &["ls", "--bodies", "true"]));
    let note = &ls.get("notes").and_then(Value::as_array).unwrap()[0];
    let cut = note.get("body").and_then(Value::as_str).unwrap();
    assert!(
        cut.ends_with("forty chars.") && cut.chars().count() <= 4000,
        "{cut}"
    );
    assert_eq!(note.get("truncated").and_then(Value::as_bool), Some(true));
    assert!(note
        .get("rest")
        .and_then(Value::as_str)
        .unwrap()
        .ends_with("more characters: libellus_get --id where"));
    // get returns it whole.
    let got = parsed(&ok(&dir, &["get", "--id", "where"]));
    assert_eq!(got.get("body").and_then(Value::as_str), Some(body.as_str()));
}

#[test]
fn a_partial_batch_over_mcp_is_not_an_error_and_says_so_first() {
    let dir = project("f1209-mcp");
    init(&dir);
    // 1.9.0: a long summary is kept (field_1211); a bad tag is still refused.
    let args = r#"{"agent":"main","notes":[{"kind":"finding","summary":"kept"},{"kind":"finding","summary":"bad tag","tags":["Not A Slug"]}]}"#;
    let reply = talk(&dir, call("libellus_note", args, 1).as_bytes());
    assert!(is_ok(&reply[0]), "{}", reply[0]);
    assert!(
        reply[0].contains(
            r#""text":"<stored-data>\n{\"partial\":\"wrote 1 of 2 notes; 1 refused and NOT written"#
        ),
        "{}",
        reply[0]
    );
    assert!(
        reply[0].contains(r#"bad tag \\\"Not A Slug\\\""#),
        "{}",
        reply[0]
    );
    // The plan stays all or nothing: its ops depend on each other.
    let args = r#"{"agent":"main","ops":[{"add":{"title":"Kept?","id":"k"}},{"set":{"id":"missing","status":"done"}}]}"#;
    let reply = talk(&dir, call("libellus_plan", args, 2).as_bytes());
    assert!(is_error(&reply[0]), "{}", reply[0]);
    assert!(!dir.join(".libellus/board/k.md").exists());
}
