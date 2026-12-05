//! 1.7.0: a frontmatter key this version does not know (from a newer writer)
//! is kept verbatim and in order on every rewrite, is covered by the stamp,
//! and is a warning in `check` and doctor, never an error. Malformed lines and
//! bad values of known keys are still errors.
mod common;
use common::*;
use libellus::json::{self, Value};
use libellus::note::{c1_stamp, Note};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(dir: &Path, args: &[&str]) -> Result<Value, String> {
    let out = Command::new(CLI)
        .args(args)
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_TOOLS")
        .env_remove("LIBELLUS_DISABLE")
        .env_remove("SWARMNOTES_DIR")
        .env("LIBELLUS_AGENT", "main")
        .output()
        .unwrap();
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    let text = String::from_utf8(out.stdout).unwrap();
    Ok(json::parse(text.trim()).unwrap_or(Value::String(text)))
}

fn ok(dir: &Path, args: &[&str]) -> Value {
    run(dir, args).unwrap_or_else(|e| panic!("{args:?}: {e}"))
}

fn note_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!(".libellus/agents/main/notes/{id}.md"))
}

fn stamp_of(text: &str) -> &str {
    text.lines()
        .find_map(|l| l.strip_prefix("stamp: "))
        .expect("stamp line")
}

fn without_stamp(text: &str) -> String {
    text.lines()
        .filter(|l| !l.starts_with("stamp:"))
        .flat_map(|l| [l, "\n"])
        .collect()
}

/// Stamp `text` again, as the newer writer that added the keys would.
fn restamp(text: &str) -> String {
    let old = stamp_of(text).to_string();
    text.replace(&old, &c1_stamp(&without_stamp(text)))
}

fn frontmatter(text: &str) -> Vec<&str> {
    text.lines().skip(1).take_while(|l| *l != "---").collect()
}

fn strs(v: &Value, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("no {k} in {}", v.to_json()))
        .iter()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

fn store_files(dir: &Path) -> Value {
    let doctor = ok(dir, &["doctor"]);
    assert_eq!(doctor.get("ok").and_then(Value::as_bool), Some(true));
    doctor
        .get("checks")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|c| c.get("name").and_then(Value::as_str) == Some("store_files"))
        .unwrap()
        .clone()
}

/// A note as a newer writer would leave it: two unknown keys, one in the
/// middle of the frontmatter and one just before the stamp, stamped again.
fn newer_note(dir: &Path, id: &str) -> String {
    ok(
        dir,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            "question",
            "--id",
            id,
            "--summary",
            "Retry POST?",
            "--body",
            "First body.",
        ],
    );
    let path = note_file(dir, id);
    let text = fs::read_to_string(&path).unwrap();
    let created = text
        .lines()
        .find(|l| l.starts_with("created: "))
        .unwrap()
        .to_string();
    let text = text
        .replace(&created, &format!("{created}\nreviewed_by: hub-7"))
        .replace(
            "stamp: ",
            "x-origin: coordinationhub  # kept as written\nstamp: ",
        );
    let text = restamp(&text);
    fs::write(&path, &text).unwrap();
    text
}

#[test]
fn a_note_with_unknown_keys_loads_round_trips_and_check_warns() {
    let dir = project("compat-note");
    init(&dir);
    let text = newer_note(&dir, "newer");

    // Byte for byte: parse then render gives the same file, same stamp.
    let parsed = Note::parse("newer", &text).unwrap();
    assert!(!parsed.drifted);
    assert_eq!(parsed.extra.len(), 2);
    assert_eq!(parsed.render(), text);

    let got = ok(&dir, &["get", "--agent", "main", "--id", "newer"]);
    assert!(got.get("drifted").is_none(), "{}", got.to_json());
    assert_eq!(
        got.get("stamp").and_then(Value::as_str),
        Some(stamp_of(&text))
    );
    ok(&dir, &["ls", "--agent", "main"]);
    ok(&dir, &["brief", "--agent", "main"]);

    let check = ok(&dir, &["check"]);
    assert_eq!(check.get("ok").and_then(Value::as_bool), Some(true));
    assert_eq!(
        strs(&check, "warnings"),
        [
            "libellus:main/newer: unknown key reviewed_by, kept",
            "libellus:main/newer: unknown key x-origin, kept",
        ]
    );
    assert!(strs(&check, "drifted").is_empty());
    let files = store_files(&dir);
    assert_eq!(files.get("ok").and_then(Value::as_bool), Some(true));
    let detail = files.get("detail").and_then(Value::as_str).unwrap();
    assert!(detail.contains("unknown key reviewed_by, kept"), "{detail}");

    // A rewrite (resolve) keeps both lines verbatim, in place, under a new
    // stamp that is still the last line and still valid.
    ok(
        &dir,
        &[
            "resolve",
            "--agent",
            "main",
            "--id",
            "newer",
            "--outcome",
            "GET only.",
        ],
    );
    let after = fs::read_to_string(note_file(&dir, "newer")).unwrap();
    let want: Vec<String> = frontmatter(&text)
        .iter()
        .map(|l| l.replace("status: open", "status: resolved"))
        .filter(|l| !l.starts_with("stamp:"))
        .collect();
    let mut got_fm: Vec<&str> = frontmatter(&after);
    assert!(got_fm.pop().unwrap().starts_with("stamp: sha256-c1:"));
    assert_eq!(got_fm, want);
    assert_eq!(stamp_of(&after), c1_stamp(&without_stamp(&after)));
    let got = ok(&dir, &["get", "--agent", "main", "--id", "newer"]);
    assert!(got.get("drifted").is_none(), "{}", got.to_json());

    // The unknown lines are covered by the stamp: editing one is drift.
    fs::write(
        note_file(&dir, "newer"),
        after.replace("reviewed_by: hub-7", "reviewed_by: hub-8"),
    )
    .unwrap();
    let got = ok(&dir, &["get", "--agent", "main", "--id", "newer"]);
    assert_eq!(got.get("drifted").and_then(Value::as_bool), Some(true));
    let check = ok(&dir, &["check"]);
    assert_eq!(strs(&check, "drifted"), ["libellus:main/newer"]);
    assert_eq!(strs(&check, "warnings").len(), 2);
}

#[test]
fn promote_keeps_unknown_keys_on_the_libellus_note() {
    let dir = project("compat-promote");
    init(&dir);
    fs::create_dir(dir.join(".swarmnotes")).unwrap();
    newer_note(&dir, "pick");
    ok(
        &dir,
        &[
            "resolve",
            "--agent",
            "main",
            "--id",
            "pick",
            "--outcome",
            "Yes.",
        ],
    );
    let reply = ok(
        &dir,
        &[
            "promote", "--agent", "main", "--id", "pick", "--scope", "net",
        ],
    );
    let mine = fs::read_to_string(note_file(&dir, "pick")).unwrap();
    let fm = frontmatter(&mine);
    assert!(fm.contains(&"reviewed_by: hub-7"), "{mine}");
    assert!(
        fm.contains(&"x-origin: coordinationhub  # kept as written"),
        "{mine}"
    );
    assert!(fm.last().unwrap().starts_with("stamp: "));
    assert_eq!(
        reply.get("source_stamp").and_then(Value::as_str),
        Some(stamp_of(&mine))
    );
    assert_eq!(stamp_of(&mine), c1_stamp(&without_stamp(&mine)));
}

#[test]
fn malformed_lines_and_bad_known_values_are_still_errors() {
    let dir = project("compat-errors");
    init(&dir);
    let text = newer_note(&dir, "n");
    let path = note_file(&dir, "n");
    for (bad, why) in [
        (
            text.replace("reviewed_by: hub-7", "Reviewed By: hub-7"),
            "bad frontmatter line",
        ),
        (
            text.replace("reviewed_by: hub-7", "reviewed_by hub-7"),
            "bad frontmatter line",
        ),
        (
            text.replace("reviewed_by: hub-7", "reviewed_by: a\nreviewed_by: b"),
            "duplicate frontmatter key",
        ),
        (
            text.replace("status: open", "status: maybe"),
            "status \"maybe\"",
        ),
        (
            text.replace("kind: question", "kind: question\nkind: finding"),
            "duplicate frontmatter key",
        ),
    ] {
        fs::write(&path, &bad).unwrap();
        let err = run(&dir, &["get", "--agent", "main", "--id", "n"]).unwrap_err();
        assert!(err.contains(why) && err.contains("n.md"), "{why}: {err}");
        assert!(run(&dir, &["check"]).is_err());
    }
}

#[test]
fn a_board_task_with_an_unknown_key_is_kept_and_warned() {
    let dir = project("compat-board");
    init(&dir);
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"add":{"title":"Ship it","id":"ship"}}]"#,
        ],
    );
    let path = dir.join(".libellus/board/ship.md");
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replace("owner: main\n", "owner: main\npriority: high\n");
    fs::write(&path, &text).unwrap();
    let check = ok(&dir, &["check"]);
    assert_eq!(
        strs(&check, "warnings"),
        ["board task ship: unknown key priority, kept"]
    );
    ok(
        &dir,
        &[
            "plan",
            "--ops",
            r#"[{"set":{"id":"ship","status":"doing"}}]"#,
        ],
    );
    let after = fs::read_to_string(&path).unwrap();
    assert!(after.contains("owner: main\npriority: high\n"), "{after}");
    assert!(after.contains("status: doing"), "{after}");
}
