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
