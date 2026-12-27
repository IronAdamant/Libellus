//! Combined Suite #2 regressions for `Libellus`:
//! - `C2-CB-1`: Extract primitive top-level `"id"` (`number` or `string`) from oversized
//!   (`>4 MiB`) MCP JSON-RPC lines before returning `-32600` (preventing cross-seam hangs
//!   in `Mem-Harness`), while never echoing nested `"params.id"`, non-primitive `id` values
//!   (`{}`/`[]`/`bool`), oversized string IDs, or non-JSON garbage.

mod common;
use common::*;
use libellus::json::{self, Value};

#[test]
fn c2_cb_1_oversized_mcp_lines_preserve_primitive_top_level_id_and_stay_alive() {
    let dir = project("c2-cb-1");
    let big = "A".repeat(libellus::mcp::MAX_LINE + 128);

    let mut input = String::new();
    // 1. Numeric top-level id -> `-32600` with `"id":2`.
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"libellus_ls","arguments":{{"agent":"{big}"}}}}}}"#
    ));
    input.push('\n');

    // 2. String top-level id with escape -> `-32600` with `"id":"req\"-42"`.
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","id":"req\"-42","method":"tools/call","params":{{"name":"libellus_ls","arguments":{{"agent":"{big}"}}}}}}"#
    ));
    input.push('\n');

    // 3. Top-level id appearing AFTER a nested `"params":{"id":999}` object -> must echo `"top"`.
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","method":"tools/call","params":{{"id":999}},"id":"top","extra":"{big}"}}"#
    ));
    input.push('\n');

    // 4. Nested `"params":{"id":999}` with NO top-level id -> must return `"id":null`, NOT 999.
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","method":"tools/call","params":{{"id":999,"blob":"{big}"}}}}"#
    ));
    input.push('\n');

    // 5. Non-primitive object / array / boolean ids -> must return `"id":null`.
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","id":{{"obj":1}},"method":"ping","blob":"{big}"}}"#
    ));
    input.push('\n');
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","id":[1,2],"method":"ping","blob":"{big}"}}"#
    ));
    input.push('\n');
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","id":true,"method":"ping","blob":"{big}"}}"#
    ));
    input.push('\n');

    // 6. Oversized string `"id"` itself -> capped and returned as `"id":null`.
    input.push_str(&format!(
        r#"{{"jsonrpc":"2.0","id":"{big}","method":"ping"}}"#
    ));
    input.push('\n');

    // 7. Follow-up valid ping proves the server stays completely healthy.
    input.push_str(r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#);
    input.push('\n');

    let replies = talk(&dir, input.as_bytes());
    assert_eq!(
        replies.len(),
        9,
        "replies count mismatch: {}",
        replies.len()
    );

    let parsed: Vec<Value> = replies
        .iter()
        .map(|line| json::parse(line).expect("valid json-rpc reply"))
        .collect();

    let assert_oversized_err = |idx: usize, expected_id: Value| {
        let msg = &parsed[idx];
        assert_eq!(
            msg.get("id"),
            Some(&expected_id),
            "case {idx} wrong id: {}",
            replies[idx]
        );
        assert_eq!(
            msg.get("error")
                .and_then(|e| e.get("code"))
                .and_then(Value::as_i64),
            Some(-32600),
            "case {idx} wrong error code: {}",
            replies[idx]
        );
    };

    assert_oversized_err(0, Value::int(2));
    assert_oversized_err(1, Value::str("req\"-42"));
    assert_oversized_err(2, Value::str("top"));
    assert_oversized_err(3, Value::Null);
    assert_oversized_err(4, Value::Null);
    assert_oversized_err(5, Value::Null);
    assert_oversized_err(6, Value::Null);
    assert_oversized_err(7, Value::Null);

    assert_eq!(parsed[8].get("id"), Some(&Value::int(9)));
    assert!(parsed[8].get("result").is_some(), "{}", replies[8]);
}

fn unwrap_mcp_payload(reply_line: &str) -> (String, Value) {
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
        .expect("content[0].text")
        .to_string();
    let inner = raw
        .strip_prefix("<stored-data>\n")
        .and_then(|s| s.strip_suffix("\n</stored-data>"))
        .unwrap_or(&raw);
    let val = json::parse(inner).expect("valid inner JSON payload");
    (raw, val)
}

/// Chaos-2 regression: non-verbose `libellus brief` (CLI, MCP, and library
/// `brief::run`) MUST keep store-corruption warnings (`Warning:` for corrupt
/// ledger and corrupt board task, plus `store_health: "ERROR"`, `warnings`,
/// `store_integrity_errors`, `board_error`, `ledger_error`) visible even
/// alongside a 10,000-line `kind: context` note and additional notes while
/// staying strictly within the 3,584-byte compact MCP ceiling.
#[test]
fn chaos2_non_verbose_brief_preserves_corruption_warnings_with_huge_context_note() {
    use std::fs;
    use std::process::Command;

    let dir = project("c2-brief-warn");
    init(&dir);

    // Place a 10,000-line `kind: context` note directly in the agent's notes
    // folder (~220 KiB, valid under `MAX_NOTE_BYTES = 1 MiB`) with a valid
    // `sha256-c1:` stamp so only the ledger and board corruptions trigger warnings.
    let mut big_body = String::with_capacity(240_000);
    for i in 1..=10_000 {
        big_body.push_str(&format!("Context line {i:05} ok.\n"));
    }
    let notes_dir = dir.join(".libellus/agents/main/notes");
    fs::create_dir_all(&notes_dir).unwrap();
    let now_iso = libellus::fsx::now_iso();
    let plain = format!(
        "---\nkind: context\nstatus: resolved\nsummary: Working through large 10k-line context state\nagent: main\ncreated: {now_iso}\nseq: 1\n---\n\n{big_body}"
    );
    let stamp = libellus::note::c1_stamp(&plain);
    let sealed = plain.replacen("\n---\n", &format!("\nstamp: {stamp}\n---\n"), 1);
    fs::write(notes_dir.join("big-state.md"), sealed).unwrap();
    fs::write(dir.join(".libellus/agents/main/seq"), "1\n").unwrap();

    // Add extra notes so the JSON envelope is well above 3.5 KiB before shaping.
    for i in 1..=5 {
        let out = Command::new(CLI)
            .args([
                "note",
                "--agent",
                "main",
                "--kind",
                "decision",
                "--summary",
                &format!("Decision {i}: keep compact brief warnings pinned above state"),
            ])
            .current_dir(&dir)
            .output()
            .expect("write decision note");
        assert!(out.status.success());
    }

    // Plant corrupt ledger.jsonl AND corrupt board task.
    let ledger_path = dir.join(".libellus/agents/main/ledger.jsonl");
    fs::write(&ledger_path, "{corrupt ledger json\n").unwrap();
    let board_dir = dir.join(".libellus/board");
    fs::create_dir_all(&board_dir).unwrap();
    let bad_task = board_dir.join("t-bad.md");
    fs::write(&bad_task, "not valid frontmatter for board task\n").unwrap();

    // 1. Non-verbose CLI `libellus brief --agent main`
    let cli_out = Command::new(CLI)
        .args(["brief", "--agent", "main"])
        .current_dir(&dir)
        .output()
        .expect("run libellus brief");
    assert!(
        cli_out.status.success(),
        "brief failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_text = String::from_utf8(cli_out.stdout).expect("utf-8 brief stdout");
    assert!(
        cli_text.starts_with("# Libellus brief for main\n\n## Store warnings\n"),
        "expected ## Store warnings at top of brief:\n{cli_text}"
    );
    let warn_pos = cli_text.find("## Store warnings").unwrap();
    let state_pos = cli_text.find("## Current state").unwrap_or(cli_text.len());
    assert!(warn_pos < state_pos, "{cli_text}");
    assert!(cli_text.contains("Warning:"), "{cli_text}");
    assert!(
        cli_text.contains("corrupt ledger") || cli_text.contains("ledger.jsonl"),
        "CLI brief dropped corrupt ledger warning:\n{cli_text}"
    );
    assert!(
        cli_text.contains("t-bad") || cli_text.contains("corrupt task"),
        "CLI brief dropped corrupt board task warning:\n{cli_text}"
    );

    // 2. Non-verbose MCP `libellus_brief`
    let replies = talk(
        &dir,
        call("libellus_brief", r#"{"agent":"main"}"#, 1).as_bytes(),
    );
    assert_eq!(replies.len(), 1);
    let (raw_mcp_text, mcp_val) = unwrap_mcp_payload(&replies[0]);
    assert!(
        raw_mcp_text.len() <= 3584,
        "non-verbose MCP brief exceeded 3584B budget: len={}",
        raw_mcp_text.len()
    );
    assert_eq!(
        mcp_val.get("store_health").and_then(Value::as_str),
        Some("ERROR"),
        "missing store_health=ERROR: {}",
        mcp_val.to_json()
    );
    let warnings = mcp_val
        .get("warnings")
        .and_then(Value::as_array)
        .expect("warnings array");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("corrupt ledger"))),
        "warnings missing corrupt ledger: {}",
        mcp_val.to_json()
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("t-bad"))),
        "warnings missing corrupt board task: {}",
        mcp_val.to_json()
    );
    let integrity = mcp_val
        .get("store_integrity_errors")
        .and_then(Value::as_array)
        .expect("store_integrity_errors array");
    assert!(
        integrity
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("corrupt ledger"))),
        "store_integrity_errors missing corrupt ledger: {}",
        mcp_val.to_json()
    );
    assert!(
        integrity
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("t-bad"))),
        "store_integrity_errors missing corrupt board task: {}",
        mcp_val.to_json()
    );
    assert!(
        mcp_val
            .get("ledger_error")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("corrupt ledger")),
        "missing ledger_error: {}",
        mcp_val.to_json()
    );
    assert!(
        mcp_val
            .get("board_error")
            .and_then(Value::as_str)
            .is_some_and(|s| s.contains("t-bad")),
        "missing board_error: {}",
        mcp_val.to_json()
    );
    let mcp_brief_text = mcp_val
        .get("text")
        .and_then(Value::as_str)
        .expect("text field");
    assert!(
        mcp_brief_text.contains("## Store warnings")
            && mcp_brief_text.contains("Warning:")
            && mcp_brief_text.contains("corrupt ledger")
            && mcp_brief_text.contains("t-bad"),
        "MCP brief text dropped corruption warnings:\n{mcp_brief_text}"
    );

    // 3. Direct library `libellus::brief::run` (non-verbose, explicit project_root)
    let brief_tool = libellus::tools::TOOLS
        .iter()
        .find(|t| t.name == "libellus_brief")
        .expect("libellus_brief tool");
    let raw_args = Value::obj(vec![
        ("agent", Value::str("main")),
        ("project_root", Value::str(dir.to_str().unwrap())),
    ]);
    let validated = brief_tool.validate(&raw_args).expect("validate brief args");
    let lib_val = libellus::brief::run(&validated).expect("brief::run");
    assert!(
        lib_val.to_json().len() <= libellus::compact_out::REPORT_MAX_BYTES,
        "brief::run compact JSON len={}",
        lib_val.to_json().len()
    );
    assert_eq!(
        lib_val.get("store_health").and_then(Value::as_str),
        Some("ERROR"),
        "{}",
        lib_val.to_json()
    );
    let lib_text = lib_val
        .get("text")
        .and_then(Value::as_str)
        .expect("brief::run text");
    assert!(
        lib_text.contains("Warning:")
            && lib_text.contains("corrupt ledger")
            && lib_text.contains("t-bad"),
        "{lib_text}"
    );
}
