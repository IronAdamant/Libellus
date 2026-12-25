//! 1.5.0: the store sets itself up, the ledger is fed, meter readings give a
//! projection, the brief warns, the board says what a task waits on, and
//! `ready` answers in one line.
mod common;
use common::*;
use libellus::json::{self, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

fn cli(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(CLI)
        .args(args)
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_AGENT")
        .env_remove("LIBELLUS_TOOLS")
        .env_remove("LIBELLUS_DISABLE")
        .env_remove("LIBELLUS_CONTEXT_WARN")
        .env_remove("LIBELLUS_PAUSE_AT")
        .output()
        .unwrap()
}

fn feed(dir: &Path, text: &str) -> std::process::Output {
    let mut child = Command::new(CLI)
        .args(["spend", "--stdin"])
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn out_json(o: &std::process::Output) -> Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    json::parse(String::from_utf8(o.stdout.clone()).unwrap().trim()).unwrap()
}

fn line(agent: &str, key: &str, at: &str, tokens: u64) -> String {
    format!(
        "{{\"agent\":\"{agent}\",\"task\":\"session\",\"tokens_in\":{tokens},\"tokens_out\":0,\"key\":\"{key}\",\"at\":\"{at}\"}}\n"
    )
}

#[test]
fn a_first_note_board_item_or_spend_creates_the_store_once() {
    for (name, args) in [
        (
            "note",
            vec![
                "note",
                "--agent",
                "main",
                "--kind",
                "finding",
                "--summary",
                "s",
            ],
        ),
        (
            "plan",
            vec![
                "plan",
                "--agent",
                "main",
                "--ops",
                r#"[{"add":{"title":"a"}}]"#,
            ],
        ),
        (
            "spend",
            vec![
                "spend",
                "--agent",
                "main",
                "--task",
                "t",
                "--tokens_in",
                "5",
            ],
        ),
    ] {
        let dir = project(&format!("r3-create-{name}"));
        let first = cli(&dir, &args);
        let v = out_json(&first);
        assert!(v.get("store_created").is_some(), "{name}: {v:?}");
        assert!(dir.join(".libellus/agents").exists());
    }
}

#[test]
fn reads_against_a_missing_store_answer_plainly_and_create_nothing() {
    let dir = project("r3-reads");
    for args in [
        vec!["ls", "--agent", "main"],
        vec!["board", "--agent", "main"],
        vec!["ledger"],
        vec!["brief", "--agent", "main"],
    ] {
        let o = cli(&dir, &args);
        assert!(
            o.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(!text.contains("init"), "{args:?} {text}");
    }
    let ls = String::from_utf8_lossy(&cli(&dir, &["ls", "--agent", "main"]).stdout).to_string();
    assert!(ls.contains("no notes yet"), "{ls}");
    assert!(!dir.join(".libellus").exists());
}

#[test]
fn stdin_records_many_lines_and_a_repeated_key_changes_nothing() {
    let dir = project("r3-stdin");
    let text = format!(
        "{}{}{}",
        line("main", "k1", "2026-11-29T01:00:00Z", 100),
        line("main", "k2", "2026-11-29T02:00:00Z", 200),
        line("sub-1", "k1", "2026-11-29T02:00:00Z", 50),
    );
    let v = out_json(&feed(&dir, &text));
    assert_eq!(v.get("recorded").and_then(Value::as_u64), Some(3));
    assert_eq!(v.get("duplicates").and_then(Value::as_u64), Some(0));
    // The same records again, and one new one.
    let again = format!("{text}{}", line("main", "k3", "2026-11-29T03:00:00Z", 1));
    let v = out_json(&feed(&dir, &again));
    assert_eq!(v.get("recorded").and_then(Value::as_u64), Some(1));
    assert_eq!(v.get("duplicates").and_then(Value::as_u64), Some(3));
    let ledger = out_json(&cli(&dir, &["ledger", "--json"]));
    let total = ledger.get("tokens_in").and_then(Value::as_u64);
    assert_eq!(total, Some(351));
    let days = ledger.get("by_day").unwrap();
    assert!(days.get("2026-11-29").is_some());
    assert!(ledger
        .get("by_agent")
        .and_then(|a| a.get("sub-1"))
        .is_some());
}

#[test]
fn a_bad_line_writes_nothing_and_unknown_fields_are_named() {
    let dir = project("r3-bad");
    init(&dir);
    let text = format!(
        "{}{}",
        line("main", "k1", "2026-11-29T01:00:00Z", 100),
        r#"{"agent":"main","task":"session","tokens_in":1,"colour":"red"}"#
    );
    let o = feed(&dir, &text);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("line 2") && err.contains("colour"), "{err}");
    assert!(!dir.join(".libellus/agents/main/ledger.jsonl").exists());
}

#[test]
fn the_one_entry_form_takes_the_new_fields_and_a_1_4_ledger_still_reads() {
    let dir = project("r3-single");
    init(&dir);
    let old = dir.join(".libellus/agents/main");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(
        old.join("ledger.jsonl"),
        "{\"ts\":\"2026-11-25T00:00:00Z\",\"agent\":\"main\",\"task\":\"old\",\"tokens_in\":7,\"tokens_out\":1,\"cost_micro_usd\":0}\n",
    )
    .unwrap();
    let args = [
        "spend",
        "--agent",
        "main",
        "--task",
        "new",
        "--tokens_in",
        "3",
        "--cache_read",
        "900",
        "--cache_write",
        "10",
        "--context",
        "123456",
        "--key",
        "r1",
        "--at",
        "2026-11-29T00:00:00Z",
    ];
    let v = out_json(&cli(&dir, &args));
    assert_eq!(v.get("recorded").and_then(Value::as_bool), Some(true));
    let v = out_json(&cli(&dir, &args));
    assert_eq!(v.get("recorded").and_then(Value::as_bool), Some(false));
    assert_eq!(v.get("duplicate").and_then(Value::as_bool), Some(true));
    let l = out_json(&cli(&dir, &["ledger"]));
    assert_eq!(l.get("tokens_in").and_then(Value::as_u64), Some(10));
    assert_eq!(l.get("cache_read").and_then(Value::as_u64), Some(900));
    let check = cli(&dir, &["check"]);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
}

#[test]
fn two_readings_give_a_projection_and_one_says_what_is_missing() {
    let dir = project("r3-projection");
    let one = out_json(&cli(
        &dir,
        &[
            "reading",
            "--limit",
            "weekly",
            "--percent",
            "60",
            "--at",
            "2026-11-29T00:00:00Z",
        ],
    ));
    assert!(one.get("store_created").is_some());
    let l = out_json(&cli(&dir, &["ledger", "--json"]));
    let p = l.get("projection").unwrap();
    assert_eq!(
        p.get("status").and_then(Value::as_str),
        Some("need_readings")
    );
    assert!(p
        .get("missing")
        .and_then(Value::as_str)
        .unwrap()
        .contains("second weekly reading"));
    out_json(&cli(
        &dir,
        &[
            "reading",
            "--limit",
            "weekly",
            "--percent",
            "70",
            "--at",
            "2026-11-29T02:00:00Z",
        ],
    ));
    let l = out_json(&cli(&dir, &["ledger", "--json"]));
    let p = l.get("projection").unwrap();
    assert_eq!(p.get("status").and_then(Value::as_str), Some("ok"), "{p:?}");
    assert_eq!(p.get("basis").and_then(Value::as_str), Some("time"));
    let lines = p.get("lines").and_then(Value::as_array).unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1].get("line").and_then(Value::as_u64), Some(100));
    // A bad time and a bad percent are refused.
    let bad = cli(&dir, &["reading", "--limit", "weekly", "--percent", "101"]);
    assert!(!bad.status.success());
    let bad = cli(
        &dir,
        &[
            "reading",
            "--limit",
            "weekly",
            "--percent",
            "5",
            "--at",
            "noon",
        ],
    );
    assert!(!bad.status.success());
    assert_eq!(
        cli(&dir, &["reading", "--limit", "weekly"]).status.code(),
        Some(2)
    );
}

#[test]
fn the_brief_warns_about_the_limit_and_a_big_context() {
    let dir = project("r3-brief");
    let now = libellus::fsx::now_secs();
    let at = |back: i64| libellus::fsx::iso_of(now - back);
    out_json(&cli(
        &dir,
        &[
            "reading",
            "--limit",
            "weekly",
            "--percent",
            "70",
            "--at",
            &at(7200),
        ],
    ));
    out_json(&cli(
        &dir,
        &[
            "reading",
            "--limit",
            "weekly",
            "--percent",
            "85",
            "--at",
            &at(60),
        ],
    ));
    let text = format!(
        "{{\"agent\":\"sub-2\",\"task\":\"build\",\"context\":400000,\"tokens_in\":1,\"key\":\"a\",\"at\":\"{}\"}}\n",
        at(30)
    );
    out_json(&feed(&dir, &text));
    let brief = cli(&dir, &["brief", "--agent", "main"]);
    let text = String::from_utf8_lossy(&brief.stdout).to_string();
    assert!(text.contains("weekly 85%"), "{text}");
    assert!(text.contains("the 80% line is passed"), "{text}");
    assert!(text.contains("Refresh these agents"), "{text}");
    assert!(text.contains("sub-2 400000"), "{text}");
    // The settings move the figures.
    let quiet = Command::new(CLI)
        .args(["brief", "--agent", "main"])
        .current_dir(&dir)
        .env("LIBELLUS_CONTEXT_WARN", "500000")
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&quiet.stdout).contains("Refresh these agents"));
}

#[test]
fn the_brief_shows_what_is_blocked_and_on_what() {
    let dir = project("r3-board");
    out_json(&cli(
        &dir,
        &[
            "plan",
            "--agent",
            "sub-1",
            "--ops",
            r#"[{"add":{"title":"Ship it","id":"ship","status":"blocked","waits_on":"review of PR 12"}}]"#,
        ],
    ));
    let brief =
        String::from_utf8_lossy(&cli(&dir, &["brief", "--agent", "main"]).stdout).to_string();
    assert!(brief.contains("blocked ship @sub-1"), "{brief}");
    assert!(brief.contains("waits on review of PR 12"), "{brief}");
    let board =
        String::from_utf8_lossy(&cli(&dir, &["board", "--agent", "main"]).stdout).to_string();
    assert!(board.contains("waits on review of PR 12"), "{board}");
    let set = cli(
        &dir,
        &[
            "plan",
            "--agent",
            "main",
            "--ops",
            r#"[{"set":{"id":"ship","waits_on":""}}]"#,
        ],
    );
    assert!(set.status.success());
    let board =
        String::from_utf8_lossy(&cli(&dir, &["board", "--agent", "main"]).stdout).to_string();
    assert!(!board.contains("waits on"), "{board}");
}

#[test]
fn ready_answers_in_one_line() {
    let dir = project("r3-ready");
    let v = out_json(&cli(&dir, &["ready", "--json"]));
    assert_eq!(v.get("health").and_then(Value::as_str), Some("UNINDEXED"));
    assert_eq!(v.get("state").and_then(Value::as_str), Some("unindexed"));
    assert_eq!(v.get("ready").and_then(Value::as_bool), Some(false));
    assert_eq!(
        v.get("summary").and_then(Value::as_str),
        Some("no store; the first write creates it")
    );
    cli(
        &dir,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            "finding",
            "--summary",
            "s",
        ],
    );
    let v = out_json(&cli(&dir, &["ready", "--json"]));
    assert_eq!(v.get("state").and_then(Value::as_str), Some("ready"));
    assert!(v
        .get("summary")
        .and_then(Value::as_str)
        .unwrap()
        .starts_with("1 notes, 0 open board items"));
    let text = cli(&dir, &["ready"]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("1 notes"));
}

#[test]
fn eight_writers_feed_overlapping_keys_and_each_key_counts_once() {
    let dir = project("r3-eight");
    init(&dir);
    let mut handles = Vec::new();
    for w in 0..8 {
        let dir = dir.clone();
        handles.push(thread::spawn(move || {
            // Every writer sends keys 0..40 for main and a few of its own for sub-1.
            let mut text = String::new();
            for k in 0..40 {
                text.push_str(&line("main", &format!("k{k}"), "2026-11-29T01:00:00Z", 1));
            }
            for k in 0..3 {
                text.push_str(&line(
                    "sub-1",
                    &format!("w{w}-{k}"),
                    "2026-11-29T01:00:00Z",
                    1,
                ));
            }
            let o = feed(&dir, &text);
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let l = out_json(&cli(&dir, &["ledger", "--json"]));
    let by = l.get("by_agent").unwrap();
    assert_eq!(
        by.get("main")
            .and_then(|m| m.get("entries"))
            .and_then(Value::as_u64),
        Some(40)
    );
    assert_eq!(
        by.get("sub-1")
            .and_then(|m| m.get("entries"))
            .and_then(Value::as_u64),
        Some(24)
    );
    let check = cli(&dir, &["check"]);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    assert!(strays(&dir).is_empty(), "{:?}", strays(&dir));
}

#[test]
fn read_only_tools_are_marked_and_the_others_are_not() {
    let dir = project("r3-readonly");
    init(&dir);
    let replies = talk(
        &dir,
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{},\"clientInfo\":{\"name\":\"t\",\"version\":\"1\"}}}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
    );
    let listed = json::parse(&replies[1]).unwrap();
    let tools = listed
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
        .unwrap()
        .to_vec();
    for t in &tools {
        let name = t.get("name").and_then(Value::as_str).unwrap();
        let marked = t
            .get("annotations")
            .and_then(|a| a.get("readOnlyHint"))
            .and_then(Value::as_bool)
            == Some(true);
        // The brief is not read-only since round 6: it closes what expired.
        let should = [
            "libellus_get",
            "libellus_ls",
            "libellus_board",
            "libellus_capsule_inoculation",
        ]
        .contains(&name);
        assert_eq!(marked, should, "{name}");
    }
}

#[test]
fn hints_never_name_a_switched_off_group_and_follow_the_prefix() {
    let dir = project("r3-hints");
    out_json(&cli(
        &dir,
        &[
            "plan",
            "--agent",
            "main",
            "--ops",
            r#"[{"add":{"title":"a"}}]"#,
        ],
    ));
    for i in 0..8 {
        out_json(&feed(
            &dir,
            &format!("{{\"agent\":\"main\",\"task\":\"t{i}\",\"tokens_in\":1,\"key\":\"k{i}\"}}\n"),
        ));
    }
    let run = |env: &[(&str, &str)]| {
        let mut c = Command::new(CLI);
        c.args(["brief", "--agent", "main", "--max_items", "2"])
            .current_dir(&dir);
        for (k, v) in env {
            c.env(k, v);
        }
        String::from_utf8_lossy(&c.output().unwrap().stdout).to_string()
    };
    let off = run(&[("LIBELLUS_DISABLE", "ledger,board")]);
    for name in [
        "libellus_ledger",
        "libellus_board",
        "libellus_plan",
        "libellus_spend",
    ] {
        assert!(!off.contains(name), "{name} in {off}");
    }
    let on = run(&[("MEM_HARNESS_TOOL_PREFIX", "lib_")]);
    assert!(on.contains("lib_libellus_ledger"), "{on}");
}
