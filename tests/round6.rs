//! A field report of 2026-12-17: the means to prune exist and a lead under
//! load does not prune (160 open questions, a board holding two dead orders
//! of work). So what nobody touched closes by itself, is announced once and
//! is never deleted. And a board edge read from disk can never lock the
//! board: a cycle, a malformed or a dangling edge is reported and the op
//! that clears it goes through.
mod common;
use common::*;
use libellus::fsx;
use libellus::json::{self, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const SETTINGS: &[&str] = &[
    "LIBELLUS_STATE_DAYS",
    "LIBELLUS_DOING_DAYS",
    "LIBELLUS_PROJECT_DAYS",
    "LIBELLUS_QUESTION_DAYS",
    "LIBELLUS_EXPIRE_DAYS",
    "LIBELLUS_STALL_DAYS",
    "LIBELLUS_ARCHIVE_DAYS",
    "LIBELLUS_SPEND_HOURS",
    "LIBELLUS_CONTEXT_WARN",
];

fn cli_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut c = Command::new(CLI);
    c.args(args)
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_TOOLS")
        .env_remove("LIBELLUS_DISABLE")
        .env_remove("SWARMNOTES_DIR")
        .env_remove("MEM_HARNESS_TOOL_PREFIX")
        .env("LIBELLUS_AGENT", "main");
    for k in SETTINGS {
        c.env_remove(k);
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().unwrap()
}

fn ok_env(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = cli_env(dir, args, env);
    assert!(
        out.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn ok(dir: &Path, args: &[&str]) -> String {
    ok_env(dir, args, &[])
}

fn fails(dir: &Path, args: &[&str]) -> String {
    let out = cli_env(dir, args, &[]);
    assert!(
        !out.status.success(),
        "{args:?} succeeded: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn parsed(text: &str) -> Value {
    json::parse(text.trim()).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn days_ago(days: i64) -> String {
    fsx::iso_of(fsx::now_secs() - days * 86_400)
}

/// Set a frontmatter time (`created`, `updated`) in a note or task file.
fn set_time(path: &Path, key: &str, value: &str) {
    let text = fs::read_to_string(path).unwrap();
    let line = text
        .lines()
        .find(|l| l.starts_with(&format!("{key}: ")))
        .unwrap()
        .to_string();
    fs::write(path, text.replace(&line, &format!("{key}: {value}"))).unwrap();
}

fn note_path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join(format!(".libellus/agents/main/notes/{id}.md"))
}

fn task_path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join(format!(".libellus/board/{id}.md"))
}

fn question(dir: &Path, id: &str, summary: &str, age_days: i64) {
    ok(
        dir,
        &[
            "note",
            "--kind",
            "question",
            "--id",
            id,
            "--summary",
            summary,
        ],
    );
    set_time(&note_path(dir, id), "created", &days_ago(age_days));
}

fn brief(dir: &Path) -> String {
    ok(dir, &["brief", "--max_items", "10"])
}

fn brief_env(dir: &Path, env: &[(&str, &str)]) -> String {
    ok_env(dir, &["brief", "--max_items", "10"], env)
}

#[test]
fn an_unanswered_question_expires_once_and_keep_reopens_it() {
    let dir = project("r6-expire");
    init(&dir);
    question(&dir, "q-old", "Does the gate still run?", 9);
    question(&dir, "q-mid", "Which port for lane two?", 5);
    question(&dir, "q-new", "Does PUT retry?", 0);

    let t = brief(&dir);
    assert!(
        t.contains("## Expired (closed just now, never deleted)\n"),
        "{t}"
    );
    assert!(
        t.contains("- 1 open question not answered or kept for 7d closed as \"expired, unanswered\":\n  - q-old: Does the gate still run? (9d)\n"),
        "{t}"
    );
    assert!(
        t.contains("Reopen one: libellus_resolve keep=[\"q-old\"]."),
        "{t}"
    );
    // q-mid is old (over 3d) but not expired; q-new is fresh.
    assert!(t.contains("## Open questions (1 fresh, 1 over 3d)"), "{t}");
    let file = fs::read_to_string(note_path(&dir, "q-old")).unwrap();
    assert!(file.contains("status: resolved\n"), "{file}");
    assert!(file.contains("\nexpired: "), "{file}");
    assert!(file.contains("Outcome: Expired, unanswered"), "{file}");

    // Announced once: the next brief has nothing new to say.
    let t = brief(&dir);
    assert!(!t.contains("## Expired"), "{t}");

    // Listed on demand, and reopened with one call.
    let ls = parsed(&ok(
        &dir,
        &["ls", "--kind", "question", "--expired", "true"],
    ));
    assert_eq!(ls.get("total").and_then(Value::as_u64), Some(1), "{ls:?}");
    let kept = parsed(&ok(&dir, &["resolve", "--keep", "q-old"]));
    assert_eq!(
        kept.get("reopened")
            .and_then(Value::as_array)
            .map(|a| a.len()),
        Some(1),
        "{kept:?}"
    );
    let file = fs::read_to_string(note_path(&dir, "q-old")).unwrap();
    assert!(file.contains("status: open\n"), "{file}");
    assert!(!file.contains("\nexpired: "), "{file}");
    let t = brief(&dir);
    assert!(t.contains("- q-old: Does the gate still run?"), "{t}");
    assert!(!t.contains("## Expired"), "{t}");
}

#[test]
fn expiry_has_a_switch_and_zero_means_never() {
    let dir = project("r6-expire-off");
    init(&dir);
    question(&dir, "q-old", "Does the gate still run?", 30);
    let t = brief_env(&dir, &[("LIBELLUS_EXPIRE_DAYS", "0")]);
    assert!(!t.contains("## Expired"), "{t}");
    let t = brief_env(&dir, &[("LIBELLUS_EXPIRE_DAYS", "40")]);
    assert!(!t.contains("## Expired"), "{t}");
    let t = brief_env(&dir, &[("LIBELLUS_EXPIRE_DAYS", "20")]);
    assert!(t.contains("## Expired"), "{t}");
}

#[test]
fn an_old_store_is_swept_in_one_batch_announced_as_a_count() {
    let dir = project("r6-expire-batch");
    init(&dir);
    for i in 0..12 {
        question(
            &dir,
            &format!("q-{i:02}"),
            &format!("Old question number {i} about topic {i}"),
            20 - i,
        );
    }
    let t = brief(&dir);
    assert!(
        t.contains("- 12 open questions not answered or kept for 7d closed as \"expired, unanswered\"; the newest 5:\n"),
        "{t}"
    );
    let listed = t.lines().filter(|l| l.starts_with("  - q-")).count();
    assert_eq!(listed, 5, "{t}");
    assert!(t.contains("  - q-11: "), "{t}");
    assert!(!t.contains("  - q-00: "), "{t}");
    assert!(
        t.contains("All expired: libellus_ls kind=question expired=true."),
        "{t}"
    );
}

#[test]
fn a_stale_project_is_archived_and_a_stalled_task_is_kept_visible() {
    let dir = project("r6-board-expire");
    init(&dir);
    ok(
        &dir,
        &[
            "plan",
            "--outline",
            "- [ ] Old order\n  - [~] Old step\n- [ ] Live\n  - [~] Gate run\n  - [ ] Next\n",
        ],
    );
    for id in ["old-order", "old-step"] {
        set_time(&task_path(&dir, id), "updated", &days_ago(9));
    }
    set_time(&task_path(&dir, "gate-run"), "updated", &days_ago(8));

    // Off: nothing moves.
    let t = brief_env(
        &dir,
        &[("LIBELLUS_STALL_DAYS", "0"), ("LIBELLUS_ARCHIVE_DAYS", "0")],
    );
    assert!(!t.contains("## Expired"), "{t}");

    let t = brief(&dir);
    assert!(
        t.contains("- 1 doing task with no change for 7d moved to blocked, stalled: gate-run @main: Gate run (8d).\n  Still doing? libellus_plan ops=[{\"set\":{\"id\":\"gate-run\",\"status\":\"doing\"}}]\n"),
        "{t}"
    );
    assert!(
        t.contains("- 1 open project with no change for 7d archived: old-order: Old order (9d).\n  Restore: libellus_plan restore=old-order\n"),
        "{t}"
    );
    // Never deleted: the files are in the archive, the task is blocked.
    assert!(dir
        .join(".libellus/board/archive/old-order/old-step.md")
        .is_file());
    let gate = fs::read_to_string(task_path(&dir, "gate-run")).unwrap();
    assert!(
        gate.contains("status: blocked\n") && gate.contains("\nstalled: "),
        "{gate}"
    );
    // Still visible to its owner, every brief, as stalled.
    let t = brief(&dir);
    assert!(!t.contains("## Expired"), "{t}");
    assert!(t.contains("Gate run (8d, stalled: still doing?)"), "{t}");

    // One call each brings them back.
    let r = parsed(&ok(&dir, &["plan", "--restore", "old-order"]));
    assert_eq!(r.get("restored").and_then(Value::as_str), Some("old-order"));
    let root = fs::read_to_string(task_path(&dir, "old-order")).unwrap();
    assert!(!root.contains("archived:"), "{root}");
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"gate-run","status":"doing"}}]"#,
        ],
    );
    let gate = fs::read_to_string(task_path(&dir, "gate-run")).unwrap();
    assert!(
        gate.contains("status: doing\n") && !gate.contains("stalled"),
        "{gate}"
    );
    let err = fails(&dir, &["plan", "--restore", "nothing-here"]);
    assert!(
        err.contains("no archived project \"nothing-here\""),
        "{err}"
    );
    let err = fails(
        &dir,
        &["plan", "--restore", "old-order", "--outline", "- [ ] x\n"],
    );
    assert!(
        err.contains("restore brings back one archived project on its own"),
        "{err}"
    );
}

/// Write a task file by hand, as a 1.9 store or a hand edit leaves it.
fn hand_task(dir: &Path, id: &str, extra: &str) {
    let now = fsx::now_iso();
    let text = format!(
        "---\ntitle: Task {id}\nstatus: todo\nparent:\nowner: main\ncreated: {now}\nupdated: {now}\nupdated_by: main\nseq: 1\n{extra}---\n"
    );
    fs::create_dir_all(dir.join(".libellus/board")).unwrap();
    fs::write(task_path(dir, id), text).unwrap();
}

#[test]
fn a_cycle_read_from_disk_is_reported_and_cleared_not_a_lockout() {
    let dir = project("r6-cycle");
    init(&dir);
    hand_task(&dir, "a", "waits_on: b\n");
    hand_task(&dir, "b", "waits_on: a\n");
    let board = parsed(&ok(&dir, &["board"]));
    let warnings = format!("{:?}", board.get("warnings"));
    assert!(warnings.contains("cycle in board edges"), "{board:?}");
    let t = brief(&dir);
    assert!(t.contains("- [ ] a: Task a"), "{t}");
    // Other work goes on.
    ok(
        &dir,
        &["plan", "--ops", r#"[{"add":{"title":"Other","id":"c"}}]"#],
    );
    // A new cycle is still refused.
    let err = fails(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"c","waits_on":"a"}},{"set":{"id":"a","edges":["validates:c"]}}]"#,
        ],
    );
    assert!(err.contains("cycle in board edges"), "{err}");
    // The op that clears it goes through.
    ok(
        &dir,
        &["plan", "--ops", r#"[{"set":{"id":"a","waits_on":""}}]"#],
    );
    let board = parsed(&ok(&dir, &["board"]));
    assert!(board.get("warnings").is_none(), "{board:?}");
}

#[test]
fn a_free_text_waits_on_from_1_9_reads_and_a_bad_edge_is_kept_and_named() {
    let dir = project("r6-bad-edge");
    init(&dir);
    hand_task(&dir, "a", "waits_on: blocks: release until CI is green\n");
    hand_task(&dir, "b", "edges: [blocks:a, not an edge]\n");
    let board = parsed(&ok(&dir, &["board"]));
    let text = board
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        text.contains("(waits on blocks: release until CI is green)"),
        "{text}"
    );
    let warnings = format!("{:?}", board.get("warnings"));
    assert!(warnings.contains("\\\"not an edge\\\""), "{warnings}");
    // A change that does not touch edges keeps the bad entry as it was.
    ok(
        &dir,
        &["plan", "--ops", r#"[{"set":{"id":"b","title":"Task b2"}}]"#],
    );
    let file = fs::read_to_string(task_path(&dir, "b")).unwrap();
    assert!(file.contains("edges: [blocks:a, not an edge]"), "{file}");
    // Setting edges clears it.
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"b","edges":["blocks:a"]}}]"#,
        ],
    );
    let board = parsed(&ok(&dir, &["board"]));
    assert!(board.get("warnings").is_none(), "{board:?}");
}

#[test]
fn discovered_from_is_not_a_dependency() {
    let dir = project("r6-discovered");
    init(&dir);
    ok(
        &dir,
        &["plan", "--ops", r#"[{"add":{"title":"A","id":"a"}}]"#],
    );
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"add":{"title":"B","id":"b","edges":["discovered-from:a","blocks:a"]}}]"#,
        ],
    );
}

#[test]
fn an_edge_into_an_archived_project_does_not_stop_later_sets() {
    let dir = project("r6-archived-edge");
    init(&dir);
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"add":{"title":"Fix","id":"fix"}},{"add":{"title":"Follow up","id":"fu","edges":["discovered-from:fix","validates:fix"]}},{"add":{"title":"Gate","id":"gate","waits_on":"blocks:fix"}}]"#,
        ],
    );
    // Closing `fix` archives its project.
    ok(
        &dir,
        &["plan", "--ops", r#"[{"set":{"id":"fix","status":"done"}}]"#],
    );
    ok(
        &dir,
        &["plan", "--ops", r#"[{"set":{"id":"fu","status":"doing"}}]"#],
    );
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"gate","title":"Gate two"}}]"#,
        ],
    );
    // A new edge must still name a live task.
    let err = fails(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"gate","edges":["validates:fix"]}}]"#,
        ],
    );
    assert!(err.contains("not on the live board"), "{err}");
}

#[test]
fn a_brief_has_no_empty_heading() {
    let dir = project("r6-empty-heading");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--summary",
            "Working on lane two",
        ],
    );
    let t = brief(&dir);
    assert!(!t.contains("## Open questions"), "{t}");
    assert!(!t.contains("## Recent decisions"), "{t}");
    assert!(!t.contains("## Dead ends"), "{t}");
    ok(
        &dir,
        &["note", "--kind", "question", "--summary", "Need TLS?"],
    );
    ok(
        &dir,
        &["note", "--kind", "decision", "--summary", "Use port 8080"],
    );
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--summary",
            "Port 80 needs admin",
        ],
    );
    let t = brief(&dir);
    assert!(t.contains("## Recent decisions\n- "), "{t}");
    assert!(t.contains("## Dead ends\n- "), "{t}");
}

#[test]
fn tool_descriptions_restore_guidance_and_drop_private_labels() {
    let dir = project("r6-tools-doc");
    init(&dir);
    let replies = talk_env(
        &dir,
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
        &[("LIBELLUS_TOOLS", "core, ledger, board")],
    );
    let listed = parsed(&replies[1]);
    let tools = listed
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
        .unwrap();
    let json_text = listed.to_json();
    for needle in [
        "One bad op writes nothing",
        "A task with an open child cannot be done",
        "\\\"\\\" clears",
        "Required without notes",
        "Required without items",
    ] {
        assert!(json_text.contains(needle), "missing {needle} in tools/list");
    }
    // Every top-level parameter of every tool has a non-empty description.
    for t in tools {
        let name = t.get("name").and_then(Value::as_str).unwrap();
        let props = t
            .get("inputSchema")
            .and_then(|s| s.get("properties"))
            .unwrap();
        if let Value::Object(pairs) = props {
            for (param, schema) in pairs {
                let doc = schema
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                assert!(!doc.is_empty(), "{name}.{param} has empty description");
            }
        }
        // Every capsule field has a non-empty description.
        if name == "libellus_note" {
            let cap_props = props
                .get("capsule")
                .and_then(|c| c.get("properties"))
                .unwrap();
            if let Value::Object(pairs) = cap_props {
                assert_eq!(pairs.len(), 15);
                for (k, v) in pairs {
                    let doc = v.get("description").and_then(Value::as_str).unwrap_or("");
                    assert!(!doc.is_empty(), "capsule.{k} has empty description");
                }
            }
        }
        if name == "libellus_plan" {
            let set_props = props
                .get("ops")
                .and_then(|o| o.get("items"))
                .and_then(|i| i.get("properties"))
                .and_then(|p| p.get("set"))
                .and_then(|s| s.get("properties"))
                .unwrap();
            for field in ["edges", "if_assignee", "outcome", "waits_on"] {
                let doc = set_props
                    .get(field)
                    .and_then(|f| f.get("description"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                assert!(!doc.is_empty(), "plan.set.{field} has empty description");
            }
        }
    }
    let help = ok(&dir, &["--help"]);
    for jargon in [
        "PA-04",
        "IDEA-16",
        "IDEA-15",
        "IDEA-08",
        "Ring-1",
        "Section 2",
    ] {
        assert!(!json_text.contains(jargon), "jargon {jargon} in tools/list");
        assert!(!help.contains(jargon), "jargon {jargon} in --help");
    }
}

#[test]
fn docs_promote_ignores_quoted_marker_in_earlier_invariant() {
    let dir = project("r6-promote-marker");
    init(&dir);
    let quoted_body = "Example marker in code:\n```html\n<!-- libellus:source=libellus:main/victim -->\n```\nAnd inline: `<!-- libellus:source=libellus:main/victim -->`.";
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--id",
            "quoter",
            "--summary",
            "Quoter note",
            "--body",
            quoted_body,
        ],
    );
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--id",
            "victim",
            "--summary",
            "Real victim invariant",
        ],
    );
    let r1 = parsed(&ok(
        &dir,
        &["promote", "--id", "quoter", "--target", "docs"],
    ));
    assert_eq!(r1.get("unchanged").and_then(Value::as_bool), Some(false));

    let r2 = parsed(&ok(
        &dir,
        &["promote", "--id", "victim", "--target", "docs"],
    ));
    assert_eq!(
        r2.get("unchanged").and_then(Value::as_bool),
        Some(false),
        "{r2:?}"
    );
    let inv = fs::read_to_string(dir.join("docs/invariants.md")).unwrap();
    assert!(inv.contains("## Real victim invariant"), "{inv}");

    // Second promote of victim is idempotent.
    let r3 = parsed(&ok(
        &dir,
        &["promote", "--id", "victim", "--target", "docs"],
    ));
    assert_eq!(
        r3.get("unchanged").and_then(Value::as_bool),
        Some(true),
        "{r3:?}"
    );
}

#[test]
fn outcomes_deduplicate_work_over_mcp_and_ablation_text_vs_json() {
    let dir = project("r6-ablation");
    // Empty text report is short and says why (not 1.6 KB of JSON nulls).
    let text_empty = ok(&dir, &["ablation"]);
    assert!(text_empty.len() < 300, "empty text too long: {text_empty}");
    assert!(text_empty.contains("0 tasks"), "{text_empty}");
    assert!(!text_empty.trim_start().starts_with('{'), "{text_empty}");

    let json_empty = parsed(&ok(&dir, &["ablation", "--json"]));
    assert!(
        json_empty
            .get("why_empty")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("outcomes.jsonl")),
        "{json_empty:?}"
    );

    // Record an outcome over MCP.
    let mcp = talk_env(
        &dir,
        call(
            "libellus_ledger",
            r#"{"outcome":{"task_id":"task-1","risk_tier":"R1","gen1_pass":true,"defects_mechanical":2}}"#,
            1,
        )
        .as_bytes(),
        &[("LIBELLUS_TOOLS", "core, ledger, board")],
    );
    assert!(is_ok(&mcp[0]), "{}", mcp[0]);
    assert!(mcp[0].contains("\\\"recorded\\\":1"), "{}", mcp[0]);

    // Repeating the same task_id via CLI skips it instead of double-counting.
    let dup = parsed(&ok(
        &dir,
        &[
            "outcome",
            "--task_id",
            "task-1",
            "--risk_tier",
            "R1",
            "--gen1_pass",
            "true",
        ],
    ));
    assert_eq!(
        dup.get("recorded").and_then(Value::as_u64),
        Some(0),
        "{dup:?}"
    );
    assert_eq!(
        dup.get("skipped").and_then(Value::as_u64),
        Some(1),
        "{dup:?}"
    );
    assert_eq!(
        dup.get("already_recorded").and_then(Value::as_bool),
        Some(true),
        "{dup:?}"
    );

    // Even if a duplicate line is appended by hand, compute_report counts task-1 once.
    let path = dir.join(".libellus/outcomes.jsonl");
    let existing = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{existing}{existing}")).unwrap();

    // Corrupt agent ledger is surfaced in warnings instead of silently skipped.
    let bad_dir = dir.join(".libellus/agents/broken");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(bad_dir.join("ledger.jsonl"), "{not json\n").unwrap();

    let rep = parsed(&ok(&dir, &["ablation", "--json"]));
    assert_eq!(
        rep.get("total_tasks").and_then(Value::as_u64),
        Some(1),
        "{rep:?}"
    );
    let warnings = format!("{:?}", rep.get("warnings"));
    assert!(
        warnings.contains("broken"),
        "expected ledger warning: {rep:?}"
    );

    let text = ok(&dir, &["ablation"]);
    assert!(text.contains("Quality KPIs (1 tasks):"), "{text}");
    assert!(text.contains("warning:"), "{text}");
    assert!(!text.trim_start().starts_with('{'), "{text}");
}

#[test]
fn docs_promote_handles_inline_triple_backticks_and_4space_indent() {
    let dir = project("r6-promote-fences");
    init(&dir);
    let body = "```inline_code``` here.\n\n    ```\n    indented code\n\n~~~text\n<!-- libellus:source=libellus:main/after-ticks -->\n~~~\n";
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--id",
            "tricky",
            "--summary",
            "Tricky markdown note",
            "--body",
            body,
        ],
    );
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--id",
            "after-ticks",
            "--summary",
            "After ticks invariant",
        ],
    );
    ok(&dir, &["promote", "--id", "tricky", "--target", "docs"]);
    let r1 = parsed(&ok(
        &dir,
        &["promote", "--id", "after-ticks", "--target", "docs"],
    ));
    assert_eq!(
        r1.get("unchanged").and_then(Value::as_bool),
        Some(false),
        "{r1:?}"
    );
    let r2 = parsed(&ok(
        &dir,
        &["promote", "--id", "after-ticks", "--target", "docs"],
    ));
    assert_eq!(
        r2.get("unchanged").and_then(Value::as_bool),
        Some(true),
        "{r2:?}"
    );
    let inv = fs::read_to_string(dir.join("docs/invariants.md")).unwrap();
    assert_eq!(inv.matches("## After ticks invariant").count(), 1, "{inv}");
}

#[test]
fn unbracketed_edges_and_waits_on_dangling_or_self_warn_without_lockout() {
    let dir = project("r6-waits-on-warn");
    init(&dir);
    hand_task(&dir, "a", "edges: blocks:b\n");
    hand_task(&dir, "b", "waits_on: blocks:ghost\n");
    hand_task(&dir, "c", "waits_on: blocks:c\n");
    hand_task(&dir, "d", "waits_on: d\n");

    let board = parsed(&ok(&dir, &["board"]));
    let warnings = format!("{:?}", board.get("warnings"));
    assert!(warnings.contains("board task \\\"a\\\""), "{warnings}");
    assert!(
        warnings.contains("board task \\\"b\\\"") && warnings.contains("blocks:ghost"),
        "{warnings}"
    );
    assert!(
        warnings.contains("board task \\\"c\\\"") && warnings.contains("naming itself"),
        "{warnings}"
    );
    assert!(
        warnings.contains("board task \\\"d\\\"") && warnings.contains("naming itself"),
        "{warnings}"
    );

    // Clearing via MCP libellus_plan works and leaves zero warnings.
    let mcp = talk_env(
        &dir,
        call(
            "libellus_plan",
            r#"{"agent":"main","ops":[{"set":{"id":"a","edges":[]}},{"set":{"id":"b","waits_on":""}},{"set":{"id":"c","waits_on":""}},{"set":{"id":"d","waits_on":""}}]}"#,
            1,
        )
        .as_bytes(),
        &[("LIBELLUS_TOOLS", "core, ledger, board")],
    );
    assert!(is_ok(&mcp[0]), "{}", mcp[0]);
    let board = parsed(&ok(&dir, &["board"]));
    assert!(board.get("warnings").is_none(), "{board:?}");
}

#[test]
fn check_and_doctor_pass_after_normal_project_auto_archive() {
    let dir = project("r6-check-archive");
    init(&dir);
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"add":{"title":"Fix","id":"fix"}},{"add":{"title":"Follow up","id":"fu","edges":["validates:fix"]}}]"#,
        ],
    );
    ok(
        &dir,
        &["plan", "--ops", r#"[{"set":{"id":"fix","status":"done"}}]"#],
    );
    let chk = parsed(&ok(&dir, &["check"]));
    assert_eq!(
        chk.get("ok").and_then(Value::as_bool),
        Some(true),
        "{chk:?}"
    );
    let doc = parsed(&ok(&dir, &["doctor"]));
    assert_eq!(
        doc.get("ok").and_then(Value::as_bool),
        Some(true),
        "{doc:?}"
    );
}

#[test]
fn expiry_lists_newest_5_stalled_and_archived_and_restore_refreshes_children() {
    let dir = project("r6-newest5-restore");
    init(&dir);
    let mut outline = String::from("- [ ] Live\n");
    for i in 1..=8 {
        outline.push_str(&format!("  - [~] Task {i}\n"));
    }
    for i in 1..=7 {
        outline.push_str(&format!("- [ ] Proj {i}\n  - [~] Child {i}\n"));
    }
    ok(&dir, &["plan", "--outline", &outline]);
    // Make task-1 oldest (15d) .. task-8 newest (8d).
    for i in 1..=8i64 {
        set_time(
            &task_path(&dir, &format!("task-{i}")),
            "updated",
            &days_ago(16 - i),
        );
    }
    // Make proj-1 oldest (14d) .. proj-7 newest (8d).
    for i in 1..=7i64 {
        let ts = days_ago(15 - i);
        set_time(&task_path(&dir, &format!("proj-{i}")), "updated", &ts);
        set_time(&task_path(&dir, &format!("child-{i}")), "updated", &ts);
    }

    let t = brief(&dir);
    // Newest 5 stalled tasks: task-8 (8d) .. task-4 (12d); not task-1 (15d).
    assert!(
        t.contains("8 doing tasks with no change for 7d moved to blocked, stalled (newest 5):"),
        "{t}"
    );
    assert!(
        t.contains("task-8 @main") && t.contains("task-4 @main"),
        "{t}"
    );
    assert!(!t.contains("task-1 @main"), "{t}");
    // Newest 5 archived projects: proj-7 (8d) .. proj-3 (12d); not proj-1 (14d).
    assert!(
        t.contains("7 open projects with no change for 7d archived (newest 5):"),
        "{t}"
    );
    assert!(
        t.contains("proj-7: Proj 7") && t.contains("proj-3: Proj 3"),
        "{t}"
    );
    assert!(!t.contains("proj-1: Proj 1"), "{t}");

    // Restoring proj-1 refreshes its 14d-old `doing` child so the next brief does not stall it.
    ok(&dir, &["plan", "--restore", "proj-1"]);
    let t2 = brief(&dir);
    assert!(!t2.contains("## Expired"), "{t2}");
    let child = fs::read_to_string(task_path(&dir, "child-1")).unwrap();
    assert!(
        child.contains("status: doing\n") && !child.contains("stalled:"),
        "{child}"
    );
}

#[test]
fn unrelated_set_never_promotes_unbracketed_edges_into_live_cycle() {
    let dir = project("r6-unbracketed-set");
    init(&dir);
    hand_task(&dir, "a", "edges: blocks:b\n");
    hand_task(&dir, "b", "edges: [blocks:a]\n");

    // Unrelated status change on `a` keeps `edges: blocks:b` unbracketed (not a live cycle).
    ok(
        &dir,
        &["plan", "--ops", r#"[{"set":{"id":"a","status":"doing"}}]"#],
    );
    let file = fs::read_to_string(task_path(&dir, "a")).unwrap();
    assert!(file.contains("edges: blocks:b\n"), "{file}");
    assert!(!file.contains("edges: [blocks:b]"), "{file}");
    let board = parsed(&ok(&dir, &["board"]));
    let warnings = format!("{:?}", board.get("warnings"));
    assert!(!warnings.contains("cycle in board edges"), "{warnings}");
}

#[test]
fn plain_self_referencing_waits_on_is_rejected_on_add_and_set() {
    let dir = project("r6-self-waits-on");
    init(&dir);
    let err = fails(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"add":{"title":"Self Add","id":"sa","waits_on":"sa"}}]"#,
        ],
    );
    assert!(err.contains("cannot wait on itself"), "{err}");

    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"add":{"title":"Self Set","id":"sb"}}]"#,
        ],
    );
    let err = fails(
        &dir,
        &["plan", "--ops", r#"[{"set":{"id":"sb","waits_on":"sb"}}]"#],
    );
    assert!(err.contains("cannot wait on itself"), "{err}");
    let chk = parsed(&ok(&dir, &["check"]));
    assert_eq!(
        chk.get("ok").and_then(Value::as_bool),
        Some(true),
        "{chk:?}"
    );
}

#[test]
fn docs_promote_closes_unclosed_code_fence_in_earlier_invariant() {
    let dir = project("r6-unclosed-fence");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--id",
            "unclosed",
            "--summary",
            "Unclosed fence note",
            "--body",
            "Snippet:\n```rust\nfn oops() {}",
        ],
    );
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--id",
            "victim",
            "--summary",
            "Victim invariant",
        ],
    );
    ok(&dir, &["promote", "--id", "unclosed", "--target", "docs"]);
    let r1 = parsed(&ok(
        &dir,
        &["promote", "--id", "victim", "--target", "docs"],
    ));
    assert_eq!(
        r1.get("unchanged").and_then(Value::as_bool),
        Some(false),
        "{r1:?}"
    );
    let r2 = parsed(&ok(
        &dir,
        &["promote", "--id", "victim", "--target", "docs"],
    ));
    assert_eq!(
        r2.get("unchanged").and_then(Value::as_bool),
        Some(true),
        "{r2:?}"
    );
    let inv = fs::read_to_string(dir.join("docs/invariants.md")).unwrap();
    assert_eq!(inv.matches("## Victim invariant").count(), 1, "{inv}");
}
