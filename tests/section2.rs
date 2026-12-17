//! Section 2 (`v1.10.0`) integration tests:
//! - `2.10.1`: Opt-in `outcomes.jsonl`, `libellus outcome` / `libellus ablation` /
//!   `libellus_ledger(ablation=true)`, all 5 quality KPIs, `< 0.80` critic
//!   precision alert, spend-ledger token cross-referencing, 30-task zero-catch
//!   pruning report, and `#153` read-side non-creation.
//! - `2.10.2`: Durable Git-tracked docs promotion (`--target docs` ->
//!   `docs/decisions/` & `docs/invariants.md`, idempotent), validated
//!   `FailureCapsule` frontmatter on `kind: dead-end` notes, cycle-checked
//!   typed board edges (`#158`), owner-matched `if_assignee` claim leases
//!   (`#159`), and Ring-1 read-only lockless `ledger::load_report` fallback.
mod common;
use common::*;
use libellus::json::{self, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(CLI)
        .args(args)
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_TOOLS")
        .env_remove("LIBELLUS_DISABLE")
        .env_remove("SWARMNOTES_DIR")
        .env("LIBELLUS_AGENT", "main")
        .output()
        .unwrap()
}

fn ok(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run_ok(dir: &Path, args: &[&str]) -> String {
    ok(&cli(dir, args))
}

fn fails(out: &Output) -> String {
    assert!(
        !out.status.success(),
        "expected failure, got: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn parsed(s: &str) -> Value {
    json::parse(s.trim()).unwrap_or_else(|e| panic!("{e}: {s}"))
}

#[test]
fn ablation_kpis_ledger_cross_ref_alert_and_30_task_pruning() {
    let dir = project("s2-ablation");
    // #153 read-side non-creation on untouched directory: zero files created.
    let empty_ab = parsed(&ok(&cli(&dir, &["ablation", "--json"])));
    assert_eq!(empty_ab.get("total_tasks").and_then(Value::as_u64), Some(0));
    assert!(
        !dir.join(".libellus").exists(),
        "ablation must not create store"
    );
    let mcp_empty = talk(
        &dir,
        call("libellus_ledger", r#"{"ablation":true}"#, 1).as_bytes(),
    );
    assert!(is_ok(&mcp_empty[0]), "{}", mcp_empty[0]);
    assert!(
        !dir.join(".libellus").exists(),
        "MCP ablation must not create store"
    );

    // Even after init + spend, outcomes.jsonl stays opt-in until an outcome write.
    init(&dir);
    run_ok(
        &dir,
        &[
            "spend",
            "--agent",
            "main",
            "--task",
            "task-r2",
            "--tokens_in",
            "8000",
            "--cache_read",
            "2000",
            "--tokens_out",
            "500",
        ],
    );
    ok(&cli(&dir, &["ablation"]));
    assert!(!dir.join(".libellus/outcomes.jsonl").exists());

    // Record outcomes: one via CLI flags (cross-referencing spend ledger tokens!),
    // one via --stdin with explicit tokens and low critic precision (<0.80).
    let rec = parsed(&ok(&cli(
        &dir,
        &[
            "outcome",
            "--task_id",
            "task-r2",
            "--risk_tier",
            "R2",
            "--gen1_pass",
            "false",
            "--gen2_pass",
            "true",
            "--rollback_count",
            "1",
            "--seam_reopens",
            "1",
            "--defects_mechanical",
            "4",
            "--defects_critic_confirmed",
            "1",
            "--defects_critic_false_pos",
            "1",
            "--wall_clock_sec",
            "180",
            "--committed_sha",
            "0123456789abcdef",
            "--playbooks_used",
            "rust-safety",
            "--lenses_used",
            "security",
            "--caught_by",
            "security",
        ],
    )));
    assert_eq!(rec.get("recorded").and_then(Value::as_u64), Some(1));
    assert!(dir.join(".libellus/outcomes.jsonl").is_file());

    // Feed 30 additional R0 tasks via `outcome --stdin` with a zero-catch playbook/lens.
    let mut batch = String::new();
    for i in 0..30 {
        batch.push_str(&format!(
            "{{\"task_id\":\"leaf-{i}\",\"risk_tier\":\"R0\",\"gen1_pass\":true,\"gen2_pass\":false,\"defects_mechanical\":0,\"defects_critic_confirmed\":0,\"defects_critic_false_pos\":0,\"wall_clock_sec\":10,\"prefill_tokens\":1000,\"decode_tokens\":200,\"playbooks_used\":[\"dead-pb\"],\"lenses_used\":[\"dead-lens\"]}}\n"
        ));
    }
    let mut child = Command::new(CLI)
        .args(["outcome", "--stdin"])
        .current_dir(&dir)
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
        .write_all(batch.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let rep = parsed(&ok(&cli(&dir, &["ablation", "--json"])));
    assert_eq!(rep.get("total_tasks").and_then(Value::as_u64), Some(31));
    // gen1: 30/31; gen2 on gen1 fail: 1/1 = 1.0000
    assert_eq!(
        rep.get("gen2_pass_rate"),
        Some(&Value::Number("1.0000".into()))
    );
    // mechanical capture: 4 / (4 + 1) = 0.8000
    assert_eq!(
        rep.get("mechanical_capture_ratio"),
        Some(&Value::Number("0.8000".into()))
    );
    // critic precision: 1 / (1 + 1) = 0.5000 < 0.80 -> alert!
    assert_eq!(
        rep.get("critic_precision"),
        Some(&Value::Number("0.5000".into()))
    );
    assert_eq!(
        rep.get("critic_precision_alert").and_then(Value::as_bool),
        Some(true)
    );
    // Cross-referenced R2 spend ledger: (8000+2000)/500 = 20.0000
    let r2 = rep.get("by_risk_tier").unwrap().get("R2").unwrap();
    assert_eq!(
        r2.get("prefill_to_decode_ratio"),
        Some(&Value::Number("20.0000".into()))
    );
    let r0 = rep.get("by_risk_tier").unwrap().get("R0").unwrap();
    assert_eq!(
        r0.get("prefill_to_decode_ratio"),
        Some(&Value::Number("5.0000".into()))
    );
    // 30-task zero-catch pruning report flags dead-pb and dead-lens, not security.
    let pr = rep.get("pruning_report").unwrap();
    assert_eq!(
        pr.get("window_reached").and_then(Value::as_bool),
        Some(true)
    );
    let cands = pr.get("prune_candidates").unwrap().to_json();
    assert!(
        cands.contains("dead-pb") && cands.contains("dead-lens"),
        "{cands}"
    );
    assert!(!cands.contains("security"), "{cands}");

    // MCP `libellus_ledger` with `ablation: true` returns the same KPI report.
    let mcp = talk(
        &dir,
        call("libellus_ledger", r#"{"ablation":true}"#, 2).as_bytes(),
    );
    assert!(
        is_ok(&mcp[0]) && mcp[0].contains("critic_precision_alert") && mcp[0].contains("dead-pb"),
        "{}",
        mcp[0]
    );
    // Unknown flag exits 2.
    let bad = cli(&dir, &["ablation", "--bogus"]);
    assert_eq!(bad.status.code(), Some(2));
    ok(&cli(&dir, &["check"]));
}

#[test]
fn failure_capsule_validation_round_trip_and_docs_promotion() {
    let dir = project("s2-capsule-docs");
    init(&dir);

    // Legacy dead-end without capsule remains valid.
    run_ok(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--id",
            "legacy-dead",
            "--summary",
            "Old dead end without capsule",
        ],
    );

    // Capsule on non-dead-end is refused.
    let err = fails(&cli(
        &dir,
        &[
            "note",
            "--kind",
            "decision",
            "--summary",
            "Wrong kind",
            "--capsule",
            r#"{"attempt":"gen-1","failure_class":"deterministic_regression","next_role":"builder","brief_attribution_checked":true}"#,
        ],
    ));
    assert!(err.contains("dead-end"), "{err}");

    // brief_attribution_checked: false is refused fail-closed.
    let err = fails(&cli(
        &dir,
        &[
            "note",
            "--kind",
            "dead-end",
            "--summary",
            "Unchecked brief",
            "--capsule",
            r#"{"attempt":"gen-1","failure_class":"deterministic_regression","next_role":"builder","brief_attribution_checked":false}"#,
        ],
    ));
    assert!(err.contains("brief_attribution_checked"), "{err}");
    assert!(!err.contains("PA-04"), "{err}");

    // Full validated FailureCapsule via MCP.
    let cap_call = call(
        "libellus_note",
        r#"{"agent":"main","kind":"dead-end","id":"frame-panic","summary":"Frame header double-counted checksum","body":"See crash trace.","evidence":["trammel:p1/s2"],"capsule":{"attempt":"gen-1","failure_class":"deterministic_regression","next_role":"builder","brief_attribution_checked":true,"failing_command":"cargo test --test frame","error_signature":"panic: index 64 out of range","causal_fact":"Header counted checksum twice.","forbidden_dead_end":"Do not clamp payload_len.","guardrail":"Enforce payload_len <= buf.len() - HEADER_LEN.","target_scope":["src/frame.rs"]}}"#,
        1,
    );
    let replies = talk(&dir, cap_call.as_bytes());
    assert!(is_ok(&replies[0]), "{}", replies[0]);

    // Round-trip via get & brief & check.
    let got = parsed(&ok(&cli(&dir, &["get", "--id", "frame-panic"])));
    let cap = got.get("capsule").unwrap();
    assert_eq!(cap.get("attempt").and_then(Value::as_str), Some("gen-1"));
    assert_eq!(
        cap.get("failure_class").and_then(Value::as_str),
        Some("deterministic_regression")
    );
    assert_eq!(
        cap.get("next_role").and_then(Value::as_str),
        Some("builder")
    );
    assert_eq!(
        cap.get("brief_attribution_checked")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert!(got.get("drifted").is_none());
    let brief = ok(&cli(&dir, &["brief"]));
    assert!(
        brief.contains("[gen-1 deterministic_regression -> builder]"),
        "{brief}"
    );
    ok(&cli(&dir, &["check"]));

    // Promote decision & dead-end to Git-tracked docs (--target docs), idempotently.
    run_ok(
        &dir,
        &[
            "note",
            "--kind",
            "decision",
            "--id",
            "net/backoff",
            "--summary",
            "Use exponential backoff with jitter",
            "--body",
            "Prevents thundering herds.",
            "--tags",
            "net",
            "--evidence",
            "adsertio:claim-4",
        ],
    );
    let p1 = parsed(&ok(&cli(
        &dir,
        &["promote", "--id", "net/backoff", "--target", "docs"],
    )));
    assert_eq!(
        p1.get("promoted").and_then(Value::as_str),
        Some("docs:decisions/net-backoff.md")
    );
    assert_eq!(p1.get("unchanged").and_then(Value::as_bool), Some(false));
    let dec_doc = fs::read_to_string(dir.join("docs/decisions/net-backoff.md")).unwrap();
    assert!(dec_doc.contains("# Decision: Use exponential backoff with jitter"));
    assert!(dec_doc.contains("Prevents thundering herds."));
    assert!(dec_doc.contains("adsertio:claim-4"));

    // Repeat call is idempotent (unchanged: true, no net-backoff-2.md).
    let p1_again = parsed(&ok(&cli(
        &dir,
        &["promote", "--id", "net/backoff", "--target", "docs"],
    )));
    assert_eq!(
        p1_again.get("unchanged").and_then(Value::as_bool),
        Some(true)
    );
    assert!(!dir.join("docs/decisions/net-backoff-2.md").exists());

    // Promote dead-end with FailureCapsule to docs/invariants.md via MCP.
    let inv_mcp = talk(
        &dir,
        call(
            "libellus_promote",
            r#"{"agent":"main","id":"frame-panic","target":"docs"}"#,
            2,
        )
        .as_bytes(),
    );
    assert!(is_ok(&inv_mcp[0]), "{}", inv_mcp[0]);
    let inv_doc = fs::read_to_string(dir.join("docs/invariants.md")).unwrap();
    assert!(inv_doc.contains("## Frame header double-counted checksum"));
    assert!(inv_doc.contains("**Forbidden Dead-End:** Do not clamp payload_len."));
    assert!(inv_doc.contains("**Guardrail:** Enforce payload_len <= buf.len() - HEADER_LEN."));
    // Repeat invariant promote writes no duplicate section.
    let inv_again = parsed(&ok(&cli(
        &dir,
        &["promote", "--id", "frame-panic", "--target", "docs"],
    )));
    assert_eq!(
        inv_again.get("unchanged").and_then(Value::as_bool),
        Some(true)
    );
    let inv_doc2 = fs::read_to_string(dir.join("docs/invariants.md")).unwrap();
    assert_eq!(
        inv_doc2
            .matches("libellus:source=libellus:main/frame-panic")
            .count(),
        1
    );

    // Open question or finding cannot be promoted to target=docs.
    run_ok(
        &dir,
        &[
            "note",
            "--kind",
            "finding",
            "--id",
            "f1",
            "--summary",
            "Obs",
        ],
    );
    let err = fails(&cli(&dir, &["promote", "--id", "f1", "--target", "docs"]));
    assert!(err.contains("decision and dead-end"), "{err}");

    // Durability split: external LIBELLUS_DIR still exports docs into repo root.
    let ext_store = project("s2-ext-store").join(".libellus");
    let repo = project("s2-ext-repo");
    fs::create_dir(repo.join(".git")).unwrap();
    let sub = repo.join("crates/app");
    fs::create_dir_all(&sub).unwrap();
    let mut c = Command::new(CLI);
    c.args([
        "note",
        "--agent",
        "main",
        "--kind",
        "decision",
        "--id",
        "split-ok",
        "--summary",
        "External scratch, tracked docs",
    ])
    .current_dir(&sub)
    .env("LIBELLUS_DIR", &ext_store);
    ok(&c.output().unwrap());
    let mut p = Command::new(CLI);
    p.args([
        "promote", "--agent", "main", "--id", "split-ok", "--target", "docs",
    ])
    .current_dir(&sub)
    .env("LIBELLUS_DIR", &ext_store);
    ok(&p.output().unwrap());
    assert!(repo.join("docs/decisions/split-ok.md").is_file());
    assert!(!ext_store.parent().unwrap().join("docs").exists());

    ok(&cli(&dir, &["check"]));
}

#[test]
fn board_typed_edges_cycle_checks_and_if_assignee_claim_leases() {
    let dir = project("s2-board-edges");
    init(&dir);

    // Valid DAG with all 5 edge kinds, including natural impl(blocks:test) + test(validates:impl).
    let ops = r#"[
        {"add":{"title":"Proj","id":"p"}},
        {"add":{"title":"Old spec","id":"old","parent":"p"}},
        {"add":{"title":"Spec","id":"spec","parent":"p","edges":["supersedes:old","blocks:impl"]}},
        {"add":{"title":"Bug","id":"bug","parent":"p","edges":["discovered-from:spec","root-cause:impl"]}},
        {"add":{"title":"Impl","id":"impl","parent":"p","edges":["blocks:test"]}},
        {"add":{"title":"Test","id":"test","parent":"p","edges":["validates:impl"]}}
    ]"#;
    ok(&cli(&dir, &["plan", "--ops", ops]));

    let board_json = parsed(&ok(&cli(&dir, &["board"])));
    let board_text = board_json.get("text").and_then(Value::as_str).unwrap();
    assert!(board_text.contains("[blocks:test]"), "{board_text}");
    assert!(board_text.contains("[validates:impl]"), "{board_text}");
    assert!(
        board_text.contains("[supersedes:old, blocks:impl]"),
        "{board_text}"
    );

    // 2-node and 3-node cycles are rejected atomically.
    let err = fails(&cli(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"test","edges":["blocks:spec"]}}]"#,
        ],
    ));
    assert!(err.contains("cycle in board edges"), "{err}");

    // Deadlock between `blocks` and plain `waits_on` is rejected.
    let err = fails(&cli(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"impl","waits_on":"test"}}]"#,
        ],
    ));
    assert!(err.contains("cycle in board edges"), "{err}");

    // Typed `waits_on` syntax (`blocks:<id>`) is also cycle-checked.
    let err = fails(&cli(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"test","waits_on":"blocks:spec"}}]"#,
        ],
    ));
    assert!(err.contains("cycle in board edges"), "{err}");

    // Backwards-compatible free-text waits_on still succeeds.
    run_ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"bug","status":"blocked","waits_on":"external vendor signoff"}}]"#,
        ],
    );

    // #159 if_assignee lease guard: mismatch refused, match succeeds, concurrent race has 1 winner.
    let err = fails(&cli(
        &dir,
        &[
            "plan",
            "--agent",
            "sub-1",
            "--ops",
            r#"[{"set":{"id":"impl","if_assignee":"sub-1","status":"doing"}}]"#,
        ],
    ));
    assert!(err.contains("lease mismatch"), "{err}");

    let handles: Vec<_> = (1..=6)
        .map(|i| {
            let dir = dir.clone();
            std::thread::spawn(move || {
                let agent = format!("sub-{i}");
                let ops = format!(
                    r#"[{{"set":{{"id":"impl","if_assignee":"main","owner":"{agent}","status":"doing"}}}}]"#
                );
                cli(&dir, &["plan", "--agent", &agent, "--ops", &ops])
            })
        })
        .collect();
    let mut winners = 0;
    for h in handles {
        let out = h.join().unwrap();
        if out.status.success() {
            winners += 1;
        } else {
            let e = String::from_utf8_lossy(&out.stderr);
            assert!(e.contains("lease mismatch"), "{e}");
        }
    }
    assert_eq!(
        winners, 1,
        "exactly one agent must win the if_assignee claim lease"
    );

    // Hand-edited cycle on disk is caught by `libellus check`.
    let test_md = dir.join(".libellus/board/test.md");
    let orig = fs::read_to_string(&test_md).unwrap();
    fs::write(
        &test_md,
        orig.replace("edges: [validates:impl]", "edges: [blocks:spec]"),
    )
    .unwrap();
    let err = fails(&cli(&dir, &["check"]));
    assert!(err.contains("cycle in board edges"), "{err}");
    fs::write(&test_md, orig).unwrap();
    ok(&cli(&dir, &["check"]));
}

#[test]
fn ring1_readonly_ledger_fallback_keeps_brief_and_ledger_working() {
    let dir = project("s2-ring1-ro");
    init(&dir);
    run_ok(
        &dir,
        &[
            "note",
            "--kind",
            "decision",
            "--summary",
            "Ring-1 invariant",
        ],
    );
    run_ok(
        &dir,
        &[
            "spend",
            "--agent",
            "main",
            "--task",
            "audit",
            "--tokens_in",
            "1234",
            "--tokens_out",
            "567",
            "--cost_micro_usd",
            "890",
        ],
    );

    // Make the ledger lock file read-only so opening it rw returns PermissionDenied
    // on both Windows and Unix (simulating a Ring-1 read-only sandbox).
    let lock_path = dir.join(".libellus/locks/main.ledger.lock");
    assert!(lock_path.is_file());
    let mut perms = fs::metadata(&lock_path).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&lock_path, perms).unwrap();

    // Remove ledger.meta first to verify lockless read-only fallback does NOT recreate it.
    let meta_path = dir.join(".libellus/agents/main/ledger.meta");
    let _ = fs::remove_file(&meta_path);

    let brief = ok(&cli(&dir, &["brief", "--agent", "main"]));
    let ledger = parsed(&ok(&cli(&dir, &["ledger", "--agent", "main"])));

    // Restore permissions before assertions so temp cleanup never fails.
    let mut restore = fs::metadata(&lock_path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    restore.set_readonly(false);
    let _ = fs::set_permissions(&lock_path, restore);

    assert!(
        brief.contains("1234 in, 567 out tokens, 890 micro-USD"),
        "{brief}"
    );
    assert!(!brief.contains("ledger_error"), "{brief}");
    assert_eq!(ledger.get("tokens_in").and_then(Value::as_u64), Some(1234));
    assert_eq!(ledger.get("tokens_out").and_then(Value::as_u64), Some(567));
    assert!(ledger.get("ledger_error").is_none());
    assert!(
        !meta_path.exists(),
        "lockless read-only fallback must not write ledger.meta"
    );
}
