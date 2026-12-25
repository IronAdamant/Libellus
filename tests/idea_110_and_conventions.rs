//! Integration tests for:
//! - Idea 1.10 Failure Inoculation Block Bridge (`capsule-inoculation` CLI & MCP)
//! - Per-call `project_root` dynamic git-root discovery & `$HOME`/root refusal
//! - Compact-by-default output shaping (`<= 2-4 KB`, `verbose: true`, `max_bytes`)
//! - Canonical 5-state `health` in `libellus ready --json` via `velum::health`

mod common;
use common::*;
use libellus::json::{self, Value};
use libellus::velum::health::{HealthState, ReadyEnvelope};
use libellus::velum::json::JsonValue;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(CLI)
        .args(args)
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_STORE")
        .env_remove("LIBELLUS_AGENT")
        .env_remove("LIBELLUS_TOOLS")
        .env_remove("LIBELLUS_DISABLE")
        .env_remove("SWARMNOTES_DIR")
        .output()
        .unwrap()
}

fn ok(out: &Output) -> String {
    assert!(
        out.status.success(),
        "failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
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

fn mcp_text(reply: &str) -> Value {
    let envelope = parsed(reply);
    let text = envelope
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no MCP text in {reply}"));
    let trimmed = text.trim();
    let inner = trimmed
        .strip_prefix("<stored-data>")
        .and_then(|s| s.strip_suffix("</stored-data>"))
        .map(str::trim)
        .unwrap_or(trimmed);
    parsed(inner)
}

#[test]
fn capsule_inoculation_explicit_and_legacy_cli_and_mcp() {
    let dir = project("i110-inoc");
    init(&dir);

    // 1. Explicit Idea 1.10 structured FailureCapsule fields.
    let explicit_cap = r#"{"attempt":"gen-1","failure_class":"deterministic_regression","next_role":"builder","brief_attribution_checked":true,"failing_command":"cargo test --test arena_race","exit_code":101,"source_location":"src/memory/arena.rs:142","root_error":"TSan lock-order inversion","defect_trigger_symptom":"Defect (lock order A->B) -> Trigger (concurrent packet free) -> Symptom (TSan deadlock)","one_guardrail":"Acquire arena_mu strictly before lease_table_mu; do not add a third trylock loop.","target_scope":["src/memory/arena.rs"]}"#;
    ok(&cli(
        &dir,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            "dead-end",
            "--id",
            "arena-race",
            "--summary",
            "Arena lock inversion deadlock",
            "--capsule",
            explicit_cap,
        ],
    ));

    // Round-trip through get & check.
    let got = parsed(&ok(&cli(
        &dir,
        &["get", "--agent", "main", "--id", "arena-race"],
    )));
    let cap = got.get("capsule").unwrap();
    assert_eq!(cap.get("exit_code").and_then(Value::as_i64), Some(101));
    assert_eq!(
        cap.get("source_location").and_then(Value::as_str),
        Some("src/memory/arena.rs:142")
    );
    ok(&cli(&dir, &["check"]));

    // CLI Markdown output without --agent (resolved automatically across store).
    let md = ok(&cli(&dir, &["capsule-inoculation", "--id", "arena-race"]));
    assert!(
        md.starts_with("## Failure Inoculation (Gen 1 Rolled Back)\n"),
        "{md}"
    );
    assert!(
        md.contains("- **Failing Command:** `cargo test --test arena_race` (exit `101`)"),
        "{md}"
    );
    assert!(
        md.contains("- **Location:** `src/memory/arena.rs:142`"),
        "{md}"
    );
    assert!(
        md.contains("- **Root Error:** `TSan lock-order inversion`"),
        "{md}"
    );
    assert!(
        md.contains("Defect (lock order A->B) -> Trigger (concurrent packet free) -> Symptom (TSan deadlock)"),
        "{md}"
    );
    assert!(
        md.contains("- **Guardrail:** Acquire arena_mu strictly before lease_table_mu; do not add a third trylock loop."),
        "{md}"
    );

    // CLI JSON output using libellus:<agent>/<id> ref.
    let j = parsed(&ok(&cli(
        &dir,
        &[
            "capsule-inoculation",
            "--id",
            "libellus:main/arena-race",
            "--json",
        ],
    )));
    assert_eq!(
        j.get("failing_command").and_then(Value::as_str),
        Some("cargo test --test arena_race")
    );
    assert_eq!(j.get("exit_code").and_then(Value::as_i64), Some(101));
    assert_eq!(
        j.get("source_location").and_then(Value::as_str),
        Some("src/memory/arena.rs:142")
    );
    assert_eq!(
        j.get("root_error").and_then(Value::as_str),
        Some("TSan lock-order inversion")
    );
    assert!(j
        .get("defect_trigger_symptom")
        .and_then(Value::as_str)
        .unwrap()
        .contains("TSan deadlock"));
    assert!(j
        .get("one_guardrail")
        .and_then(Value::as_str)
        .unwrap()
        .contains("arena_mu"));
    assert!(j.get("markdown").and_then(Value::as_str).is_some());

    // 2. Legacy 10-field FailureCapsule gracefully derives exit_code/location/chain/guardrail.
    let legacy_cap = r#"{"attempt":"gen-1","failure_class":"deterministic_regression","next_role":"builder","brief_attribution_checked":true,"failing_command":"cargo test --test frame","error_signature":"panic at src/frame.rs:64 (exit 101)","causal_fact":"Header length counted checksum twice","forbidden_dead_end":"Do not clamp payload_len.","guardrail":"Enforce payload_len <= buf.len() - HEADER_LEN.","target_scope":["src/frame.rs"]}"#;
    ok(&cli(
        &dir,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            "dead-end",
            "--id",
            "legacy-cap",
            "--summary",
            "Frame header panic",
            "--capsule",
            legacy_cap,
        ],
    ));
    let replies = talk(
        &dir,
        call("libellus_capsule_inoculation", r#"{"id":"legacy-cap"}"#, 1).as_bytes(),
    );
    assert!(is_ok(&replies[0]), "{}", replies[0]);
    let payload = mcp_text(&replies[0]);
    assert_eq!(payload.get("exit_code").and_then(Value::as_i64), Some(101));
    assert_eq!(
        payload.get("source_location").and_then(Value::as_str),
        Some("src/frame.rs:64")
    );
    assert!(payload
        .get("defect_trigger_symptom")
        .and_then(Value::as_str)
        .unwrap()
        .contains(
            "Defect (Header length counted checksum twice) -> Trigger (cargo test --test frame)"
        ));
    assert!(payload
        .get("one_guardrail")
        .and_then(Value::as_str)
        .unwrap()
        .contains("Do not clamp payload_len."));

    // 3. Compact cap (<= max_bytes) vs verbose: true with multi-byte UTF-8.
    let small = ok(&cli(
        &dir,
        &[
            "capsule-inoculation",
            "--id",
            "arena-race",
            "--json",
            "--max-bytes",
            "320",
        ],
    ));
    assert!(small.trim().len() <= 320, "len={}", small.trim().len());
    let small_v = parsed(&small);
    assert!(small_v.get("truncated_count").is_some());
    assert!(small_v.get("verbose_hint").is_some());

    let full = ok(&cli(
        &dir,
        &[
            "capsule-inoculation",
            "--id",
            "arena-race",
            "--json",
            "--max-bytes",
            "320",
            "--verbose",
        ],
    ));
    assert!(full.len() > 320, "verbose must bypass max-bytes cap");

    // 4. Missing note and non-capsule note fail cleanly with descriptive errors.
    let err = fails(&cli(&dir, &["capsule-inoculation", "--id", "missing"]));
    assert!(err.contains("no note \"missing\""), "{err}");
    ok(&cli(
        &dir,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            "dead-end",
            "--id",
            "plain-dead",
            "--summary",
            "Dead end without capsule",
        ],
    ));
    let err = fails(&cli(&dir, &["capsule-inoculation", "--id", "plain-dead"]));
    assert!(err.contains("not a FailureCapsule"), "{err}");
}

#[test]
fn project_root_resolves_git_root_and_refuses_home_and_fs_roots() {
    let outside = project("root-outside");
    let repo = project("root-git-repo");
    fs::create_dir(repo.join(".git")).unwrap();
    let nested = repo.join("crates/engine/src");
    fs::create_dir_all(&nested).unwrap();

    // Write from `outside` targeting `nested` via --project-root -> creates store at `repo/.libellus`!
    ok(&cli(
        &outside,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            "decision",
            "--id",
            "routed",
            "--summary",
            "Anchored at git root",
            "--project-root",
            &nested.display().to_string(),
        ],
    ));
    assert!(repo.join(".libellus/agents/main/notes/routed.md").is_file());
    assert!(!nested.join(".libellus").exists());
    assert!(!outside.join(".libellus").exists());

    // MCP per-call project_root routes from `outside` into `repo`.
    let args = format!(
        r#"{{"agent":"main","id":"routed","project_root":{}}}"#,
        Value::str(nested.display().to_string()).to_json()
    );
    let replies = talk(&outside, call("libellus_get", &args, 1).as_bytes());
    assert!(is_ok(&replies[0]), "{}", replies[0]);
    assert!(
        replies[0].contains("Anchored at git root"),
        "{}",
        replies[0]
    );

    // Hard-refuse $HOME and filesystem roots on both CLI and MCP.
    for bad in ["/", r"C:\", "/home/alice", "/Users/bob", r"C:\Users\miko5"] {
        let err = fails(&cli(
            &outside,
            &["ls", "--agent", "main", "--project-root", bad],
        ));
        assert!(err.contains("refusing"), "{bad}: {err}");

        let mcp_args = format!(
            r#"{{"agent":"main","project_root":{}}}"#,
            Value::str(bad).to_json()
        );
        let r = talk(&outside, call("libellus_ls", &mcp_args, 2).as_bytes());
        assert!(
            is_error(&r[0]) && r[0].contains("refusing"),
            "{bad}: {}",
            r[0]
        );
    }

    // Fake HOME directory is refused without override, allowed with --allow-home-root.
    let fake_home = project("root-fake-home");
    let refused = Command::new(CLI)
        .args(["init"])
        .current_dir(&fake_home)
        .env("HOME", &fake_home)
        .env("USERPROFILE", &fake_home)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_STORE")
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("refusing home directory"));

    let allowed = Command::new(CLI)
        .args(["init", "--allow-home-root"])
        .current_dir(&fake_home)
        .env("HOME", &fake_home)
        .env("USERPROFILE", &fake_home)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_STORE")
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    assert!(fake_home.join(".libellus/agents").is_dir());

    // AGY SessionStart hook skips $HOME in workspacePaths[0] and uses real git repo in [1].
    let mut child = Command::new(CLI)
        .args([
            "hook-run",
            "session-start",
            "--agent",
            "main",
            "--host",
            "agy",
        ])
        .current_dir(&outside)
        .env_remove("LIBELLUS_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let payload = format!(
        r#"{{"hookEventName":"SessionStart","workspacePaths":["C:\\Users\\miko5",{}]}}"#,
        Value::str(nested.display().to_string()).to_json()
    );
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Anchored at git root"), "{stdout}");
}

#[test]
fn compact_by_default_bounds_large_outputs_with_verbose_override() {
    let dir = project("compact-defaults");
    init(&dir);

    // Populate 45 notes (each ~120 chars summary) -> raw `ls` exceeds 3 KiB.
    let batch: Vec<String> = (0..45)
        .map(|i| {
            format!(
                r#"{{"kind":"finding","id":"f-{i:02}","summary":"Finding number {i:02} with🦀 detailed context text padding to exceed compact budget cleanly"}}"#
            )
        })
        .collect();
    ok(&cli(
        &dir,
        &[
            "note",
            "--agent",
            "main",
            "--notes",
            &format!("[{}]", batch.join(",")),
        ],
    ));

    let ls_compact = ok(&cli(&dir, &["ls", "--agent", "main"]));
    assert!(
        ls_compact.trim().len() <= 3072,
        "ls compact len={}",
        ls_compact.trim().len()
    );
    let ls_v = parsed(&ls_compact);
    assert!(ls_v.get("truncated_count").and_then(Value::as_u64).unwrap() > 0);
    assert!(ls_v.get("verbose_hint").and_then(Value::as_str).is_some());
    assert_eq!(ls_v.get("total").and_then(Value::as_u64), Some(45));

    let ls_verbose = ok(&cli(&dir, &["ls", "--agent", "main", "--verbose"]));
    assert!(ls_verbose.len() > 3072);
    let ls_full = parsed(&ls_verbose);
    assert_eq!(
        ls_full
            .get("notes")
            .and_then(Value::as_array)
            .map(<[Value]>::len),
        Some(45)
    );

    // Populate a large board (> 3 KiB) and verify compact vs verbose.
    let mut outline = String::from("- [ ] Big Project\n");
    for i in 0..70 {
        outline.push_str(&format!(
            "  - [ ] Task item {i:02} with a moderately descriptive title for board compactness\n"
        ));
    }
    ok(&cli(
        &dir,
        &["plan", "--agent", "main", "--outline", &outline],
    ));
    let board_compact = ok(&cli(&dir, &["board", "--agent", "main"]));
    assert!(
        board_compact.trim().len() <= 3072,
        "board compact len={}",
        board_compact.trim().len()
    );
    let board_verbose = ok(&cli(&dir, &["board", "--agent", "main", "--verbose"]));
    assert!(board_verbose.len() > 3072);

    // Default MCP brief stays <= 3584 bytes while verbose returns full envelope.
    let brief_compact = talk(
        &dir,
        call("libellus_brief", r#"{"agent":"main"}"#, 1).as_bytes(),
    );
    assert!(is_ok(&brief_compact[0]), "{}", brief_compact[0]);
    let brief_text_raw = parsed(&brief_compact[0])
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    assert!(
        brief_text_raw.len() <= 3584,
        "brief MCP compact len={}",
        brief_text_raw.len()
    );
}

#[test]
fn ready_reports_canonical_five_state_health_never_false_green_pass() {
    let dir = project("ready-5state");

    // 1. Missing store -> UNINDEXED (`ready: false`, never PASS).
    let raw = ok(&cli(&dir, &["ready", "--json"]));
    assert!(!raw.contains("\"PASS\""), "{raw}");
    let env = ReadyEnvelope::from_json(&JsonValue::parse(raw.trim()).unwrap()).unwrap();
    assert_eq!(env.health, HealthState::Unindexed);
    assert_eq!(env.state, "unindexed");
    assert!(!env.ready);
    assert!(env.is_consistent());

    // 2. Initialized empty store -> READY_EMPTY (`state: "ready_empty"`, never PASS, never READY).
    init(&dir);
    let raw = ok(&cli(&dir, &["ready", "--json"]));
    let env = ReadyEnvelope::from_json(&JsonValue::parse(raw.trim()).unwrap()).unwrap();
    assert_eq!(env.health, HealthState::ReadyEmpty);
    assert_eq!(env.state, "ready_empty");
    assert!(env.ready);
    assert!(env.is_consistent());

    // 3. Populated store -> READY.
    ok(&cli(
        &dir,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            "finding",
            "--summary",
            "Stored fact",
        ],
    ));
    let raw = ok(&cli(&dir, &["ready", "--json"]));
    let env = ReadyEnvelope::from_json(&JsonValue::parse(raw.trim()).unwrap()).unwrap();
    assert_eq!(env.health, HealthState::Ready);
    assert!(env.ready);
    assert!(env.is_consistent());

    // 4. Damaged store -> ERROR (`ready: false`, exit code 1).
    fs::create_dir_all(dir.join(".libellus/board")).unwrap();
    fs::write(dir.join(".libellus/board/broken.md"), "not frontmatter").unwrap();
    let damaged = cli(&dir, &["ready", "--json"]);
    assert!(!damaged.status.success());
    let raw = String::from_utf8_lossy(&damaged.stdout);
    let env = ReadyEnvelope::from_json(&JsonValue::parse(raw.trim()).unwrap()).unwrap();
    assert_eq!(env.health, HealthState::Error);
    assert!(!env.ready);
    assert!(env.fix.is_some());
    assert!(env.is_consistent());

    // 5. Refused $HOME via --project-root -> ERROR JSON + non-zero exit.
    let refused = cli(&dir, &["ready", "--json", "--project-root", "/home/alice"]);
    assert!(!refused.status.success());
    let stdout = String::from_utf8_lossy(&refused.stdout);
    let env = ReadyEnvelope::from_json(&JsonValue::parse(stdout.trim()).unwrap()).unwrap();
    assert_eq!(env.health, HealthState::Error);
    assert!(!env.ready);
    assert!(env.is_consistent());
}
