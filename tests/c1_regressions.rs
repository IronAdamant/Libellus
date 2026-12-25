//! Combined Suite #1 regressions for `Libellus`:
//! - `C1-CB-9`: `libellus_brief` and MCP read tools (`libellus_ls`,
//!   `libellus_board`, `libellus_ledger`) must surface store-integrity warnings
//!   and `store_health: "ERROR"` on corrupt files flagged `ERROR (damaged)` by
//!   `ready`/`check::scan` (invalid UTF-8 `ledger.jsonl`, corrupt `seq`, corrupt
//!   archive files) instead of silently returning empty-green with zero warnings.

mod common;
use common::*;
use libellus::json::{self, Value};
use std::fs;
use std::process::Command;

fn unwrap_mcp_payload(reply_line: &str) -> Value {
    let rpc = json::parse(reply_line).expect("valid json-rpc reply");
    let res = rpc.get("result").expect("result");
    assert_eq!(
        res.get("isError").and_then(Value::as_bool),
        Some(false),
        "expected non-error MCP reply: {reply_line}"
    );
    let raw = res
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("text"))
        .and_then(Value::as_str)
        .expect("content[0].text");
    let inner = raw
        .strip_prefix("<stored-data>\n")
        .and_then(|s| s.strip_suffix("\n</stored-data>"))
        .unwrap_or(raw);
    json::parse(inner).expect("valid inner JSON payload")
}

fn assert_ready_damaged(dir: &std::path::Path, label: &str) {
    let out = Command::new(CLI)
        .args(["ready", "--json"])
        .current_dir(dir)
        .output()
        .expect("run libellus ready --json");
    assert!(
        !out.status.success(),
        "{label}: ready --json must exit non-zero on damaged store"
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let env = json::parse(text.trim()).expect("valid ready json");
    assert_eq!(
        env.get("health").and_then(Value::as_str),
        Some("ERROR"),
        "{label}: {text}"
    );
    assert_eq!(
        env.get("state").and_then(Value::as_str),
        Some("damaged"),
        "{label}: {text}"
    );
}

fn assert_surfaces_integrity(payload: &Value, needle: &str, label: &str) {
    assert_eq!(
        payload.get("store_health").and_then(Value::as_str),
        Some("ERROR"),
        "{label}: missing store_health=ERROR in {}",
        payload.to_json()
    );
    let warnings = payload
        .get("warnings")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("{label}: missing warnings in {}", payload.to_json()));
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains(needle))),
        "{label}: warnings missing '{needle}': {}",
        payload.to_json()
    );
    let errs = payload
        .get("store_integrity_errors")
        .and_then(Value::as_array)
        .unwrap_or_else(|| {
            panic!(
                "{label}: missing store_integrity_errors in {}",
                payload.to_json()
            )
        });
    assert!(
        errs.iter()
            .any(|e| e.as_str().is_some_and(|s| s.contains(needle))),
        "{label}: store_integrity_errors missing '{needle}': {}",
        payload.to_json()
    );
}

#[test]
fn c1_cb_9_brief_and_mcp_read_tools_surface_corrupt_ledger_seq_and_archive() {
    let dir = project("c1-cb-9");
    init(&dir);

    // 1. Invalid UTF-8 `.libellus/agents/main/ledger.jsonl` (exact C1-CB-9 repro).
    let main_dir = dir.join(".libellus/agents/main");
    fs::create_dir_all(&main_dir).unwrap();
    let ledger_path = main_dir.join("ledger.jsonl");
    let bad_utf8: &[u8] = &[0xFF, 0xFE, 0x00, b'\n'];
    fs::write(&ledger_path, bad_utf8).unwrap();
    assert_ready_damaged(&dir, "invalid-utf8 ledger");

    let mut reqs = String::new();
    reqs += &call("libellus_brief", r#"{"agent":"main"}"#, 1);
    reqs += &call("libellus_brief", r#"{"agent":"probe"}"#, 2);
    reqs += &call("libellus_ls", r#"{"agent":"main"}"#, 3);
    reqs += &call("libellus_board", r#"{"agent":"main"}"#, 4);
    let replies = talk(&dir, reqs.as_bytes());
    assert_eq!(replies.len(), 4);

    let brief_main = unwrap_mcp_payload(&replies[0]);
    assert_surfaces_integrity(&brief_main, "UTF-8", "brief(main) invalid-utf8 ledger");
    assert!(
        brief_main
            .get("ledger_error")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("UTF-8")),
        "brief(main) must preserve ledger_error: {}",
        brief_main.to_json()
    );
    assert!(
        brief_main
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|t| t.contains("Warning:") && t.contains("UTF-8")),
        "brief(main) text must surface integrity warning: {}",
        brief_main.to_json()
    );

    let brief_probe = unwrap_mcp_payload(&replies[1]);
    assert_surfaces_integrity(&brief_probe, "UTF-8", "brief(probe) invalid-utf8 ledger");

    let ls_main = unwrap_mcp_payload(&replies[2]);
    assert_surfaces_integrity(&ls_main, "UTF-8", "ls(main) invalid-utf8 ledger");

    let board_main = unwrap_mcp_payload(&replies[3]);
    assert_surfaces_integrity(&board_main, "UTF-8", "board(main) invalid-utf8 ledger");

    // Corrupt file must remain byte-identical on disk (zero silent wipes).
    assert_eq!(fs::read(&ledger_path).unwrap(), bad_utf8);
    fs::remove_file(&ledger_path).unwrap();

    // 2. Corrupt `.libellus/agents/main/seq`.
    let seq_path = main_dir.join("seq");
    fs::write(&seq_path, b"NOT_A_SEQ\n").unwrap();
    assert_ready_damaged(&dir, "corrupt agent seq");
    let mut seq_reqs = String::new();
    seq_reqs += &call("libellus_brief", r#"{"agent":"main"}"#, 1);
    seq_reqs += &call("libellus_ls", r#"{"agent":"main"}"#, 2);
    seq_reqs += &call("libellus_ledger", r#"{"agent":"main"}"#, 3);
    let seq_replies = talk(&dir, seq_reqs.as_bytes());
    for (idx, label) in [(0, "brief seq"), (1, "ls seq"), (2, "ledger seq")] {
        let p = unwrap_mcp_payload(&seq_replies[idx]);
        assert_surfaces_integrity(&p, "seq", label);
    }
    fs::remove_file(&seq_path).unwrap();

    // 3. Corrupt `.libellus/agents/main/archive/ledger-bad.jsonl`.
    let arch_dir = main_dir.join("archive");
    fs::create_dir_all(&arch_dir).unwrap();
    let bad_arch = arch_dir.join("ledger-20261225T000000Z.jsonl");
    fs::write(&bad_arch, "{BROKEN\n").unwrap();
    assert_ready_damaged(&dir, "corrupt archive ledger");
    let mut arch_reqs = String::new();
    arch_reqs += &call("libellus_brief", r#"{"agent":"main"}"#, 1);
    arch_reqs += &call("libellus_ledger", r#"{"agent":"main"}"#, 2);
    let arch_replies = talk(&dir, arch_reqs.as_bytes());
    assert_surfaces_integrity(
        &unwrap_mcp_payload(&arch_replies[0]),
        "corrupt ledger",
        "brief archive",
    );
    assert_surfaces_integrity(
        &unwrap_mcp_payload(&arch_replies[1]),
        "corrupt ledger",
        "ledger archive",
    );
    fs::remove_file(&bad_arch).unwrap();

    // 4. Corrupt `.libellus/board/seq`.
    let board_dir = dir.join(".libellus/board");
    fs::create_dir_all(&board_dir).unwrap();
    let board_seq = board_dir.join("seq");
    fs::write(&board_seq, b"GARBAGE\n").unwrap();
    assert_ready_damaged(&dir, "corrupt board seq");
    let mut b_reqs = String::new();
    b_reqs += &call("libellus_brief", r#"{"agent":"main"}"#, 1);
    b_reqs += &call("libellus_board", r#"{"agent":"main"}"#, 2);
    let b_replies = talk(&dir, b_reqs.as_bytes());
    assert_surfaces_integrity(&unwrap_mcp_payload(&b_replies[0]), "seq", "brief board/seq");
    assert_surfaces_integrity(&unwrap_mcp_payload(&b_replies[1]), "seq", "board board/seq");
    fs::remove_file(&board_seq).unwrap();

    // 5. Healthy store returns zero integrity warnings or store_health error fields.
    let ready_ok = Command::new(CLI)
        .args(["ready", "--json"])
        .current_dir(&dir)
        .output()
        .expect("healthy ready --json");
    assert!(ready_ok.status.success());
    let mut ok_reqs = String::new();
    ok_reqs += &call("libellus_brief", r#"{"agent":"main"}"#, 1);
    ok_reqs += &call("libellus_ls", r#"{"agent":"main"}"#, 2);
    ok_reqs += &call("libellus_board", r#"{"agent":"main"}"#, 3);
    let ok_replies = talk(&dir, ok_reqs.as_bytes());
    for (idx, label) in [
        (0, "healthy brief"),
        (1, "healthy ls"),
        (2, "healthy board"),
    ] {
        let p = unwrap_mcp_payload(&ok_replies[idx]);
        assert!(
            p.get("store_health").is_none(),
            "{label}: unexpected store_health: {}",
            p.to_json()
        );
        assert!(
            p.get("store_integrity_errors").is_none(),
            "{label}: unexpected store_integrity_errors: {}",
            p.to_json()
        );
        assert!(
            p.get("warnings").is_none(),
            "{label}: unexpected warnings: {}",
            p.to_json()
        );
    }
}
