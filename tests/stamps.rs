//! 1.6.0: every note Libellus writes carries a Sigillum stamp, a hand edit
//! shows as drifted, and promote records where the Relatum copy came from.
mod common;
use common::*;
use libellus::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(dir: &Path, args: &[&str]) -> Result<Value, String> {
    let out = Command::new(CLI)
        .args(args)
        .current_dir(dir)
        .env_remove("LIBELLUS_DIR")
        .env_remove("LIBELLUS_AGENT")
        .env_remove("SWARMNOTES_DIR")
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

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no {k} in {}", v.to_json()))
}

fn note_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!(".libellus/agents/main/notes/{id}.md"))
}

fn stamp_line(text: &str) -> &str {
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

fn new_note(dir: &Path, id: &str, kind: &str) -> Value {
    ok(
        dir,
        &[
            "note",
            "--agent",
            "main",
            "--kind",
            kind,
            "--id",
            id,
            "--summary",
            "Retry POST?",
            "--body",
            "First body.",
        ],
    )
}

#[test]
fn a_new_note_is_stamped_and_the_reply_says_where_and_what() {
    let dir = project("stamp-new");
    init(&dir);
    let reply = new_note(&dir, "retry-q", "question");
    assert_eq!(s(&reply, "ref"), "libellus:main/retry-q");
    let stamp = s(&reply, "stamp").to_string();
    assert!(
        stamp.starts_with("sha256-c1:") && stamp.len() == 74,
        "{stamp}"
    );
    let text = fs::read_to_string(note_file(&dir, "retry-q")).unwrap();
    assert_eq!(stamp_line(&text), stamp);
    // The stamp is the last frontmatter line and covers the file without it.
    let head = text.split("\n---\n").next().unwrap();
    assert!(head.lines().last().unwrap().starts_with("stamp: "));
    assert_eq!(libellus::note::c1_stamp(&without_stamp(&text)), stamp);

    let got = ok(&dir, &["get", "--agent", "main", "--id", "retry-q"]);
    assert_eq!(s(&got, "stamp"), stamp);
    assert_eq!(s(&got, "ref"), "libellus:main/retry-q");
    assert!(got.get("drifted").is_none(), "{}", got.to_json());

    let batch = ok(
        &dir,
        &[
            "note",
            "--agent",
            "main",
            "--notes",
            r#"[{"kind":"finding","summary":"One"},{"kind":"decision","summary":"Two","id":"two"}]"#,
        ],
    );
    let rows = batch.get("notes").and_then(Value::as_array).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(s(&rows[1], "ref"), "libellus:main/two");
    let two = fs::read_to_string(note_file(&dir, "two")).unwrap();
    assert_eq!(s(&rows[1], "stamp"), stamp_line(&two));
}

#[test]
fn resolve_stamps_again_and_returns_the_new_stamp() {
    let dir = project("stamp-resolve");
    init(&dir);
    let first = s(&new_note(&dir, "q1", "question"), "stamp").to_string();
    new_note(&dir, "q2", "question");
    let one = ok(
        &dir,
        &[
            "resolve",
            "--agent",
            "main",
            "--id",
            "q1",
            "--outcome",
            "No.",
        ],
    );
    let after = s(&one, "stamp").to_string();
    assert_ne!(after, first);
    assert_eq!(s(&one, "ref"), "libellus:main/q1");
    let text = fs::read_to_string(note_file(&dir, "q1")).unwrap();
    assert_eq!(stamp_line(&text), after);
    assert_eq!(text.matches("stamp:").count(), 1);

    // Supersede on a resolved note and a batch: each row has ref and stamp.
    let batch = ok(
        &dir,
        &[
            "resolve",
            "--agent",
            "main",
            "--items",
            r#"[{"id":"q1","outcome":"SUPERSEDED: yes after all"},{"id":"q2","outcome":"Done."}]"#,
        ],
    );
    let rows = batch.get("notes").and_then(Value::as_array).unwrap();
    for (row, id) in rows.iter().zip(["q1", "q2"]) {
        let text = fs::read_to_string(note_file(&dir, id)).unwrap();
        assert_eq!(s(row, "stamp"), stamp_line(&text));
        assert_eq!(s(row, "ref"), format!("libellus:main/{id}"));
    }
    assert_ne!(s(&rows[0], "stamp"), after);
}

#[test]
fn a_hand_edit_shows_as_drifted_everywhere_but_a_crlf_save_does_not() {
    let dir = project("stamp-drift");
    init(&dir);
    new_note(&dir, "edited", "finding");
    new_note(&dir, "windows", "finding");
    new_note(&dir, "clean", "finding");
    let path = note_file(&dir, "edited");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("First body.", "Changed by hand.")).unwrap();
    let crlf = note_file(&dir, "windows");
    let text = fs::read_to_string(&crlf).unwrap();
    fs::write(&crlf, text.replace('\n', "\r\n")).unwrap();

    let got = ok(&dir, &["get", "--agent", "main", "--id", "edited"]);
    assert_eq!(got.get("drifted").and_then(Value::as_bool), Some(true));
    assert_eq!(s(&got, "body"), "Changed by hand.");
    let win = ok(&dir, &["get", "--agent", "main", "--id", "windows"]);
    assert!(win.get("drifted").is_none(), "{}", win.to_json());
    assert!(win.get("stamp").is_some());

    let ls = ok(&dir, &["ls", "--agent", "main"]);
    let notes = ls.get("notes").and_then(Value::as_array).unwrap();
    let drifted: Vec<&str> = notes
        .iter()
        .filter(|n| n.get("drifted").and_then(Value::as_bool) == Some(true))
        .map(|n| s(n, "id"))
        .collect();
    assert_eq!(drifted, ["edited"]);
    assert!(notes.iter().all(|n| n.get("stamp").is_some()));

    // Over MCP too.
    let replies = talk(
        &dir,
        call("libellus_get", r#"{"agent":"main","id":"edited"}"#, 1).as_bytes(),
    );
    assert!(replies[0].contains(r#"\"drifted\":true"#), "{}", replies[0]);

    let brief = ok(&dir, &["brief", "--agent", "main"]);
    let brief = match brief {
        Value::String(t) => t,
        other => other.to_json(),
    };
    let line: Vec<&str> = brief
        .lines()
        .filter(|l| l.starts_with("Drifted:"))
        .collect();
    assert_eq!(line.len(), 1, "{brief}");
    assert!(
        line[0].contains("edited") && !line[0].contains("windows"),
        "{}",
        line[0]
    );

    let check = ok(&dir, &["check"]);
    assert_eq!(check.get("ok").and_then(Value::as_bool), Some(true));
    let listed: Vec<&str> = check
        .get("drifted")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(listed, ["libellus:main/edited"]);

    let doctor = ok(&dir, &["doctor"]);
    assert_eq!(doctor.get("ok").and_then(Value::as_bool), Some(true));
    let files = doctor
        .get("checks")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .find(|c| c.get("name").and_then(Value::as_str) == Some("store_files"))
        .unwrap();
    assert_eq!(files.get("ok").and_then(Value::as_bool), Some(true));
    assert!(s(files, "detail").contains("libellus:main/edited"));

    // The owner's next write stamps it again.
    ok(
        &dir,
        &[
            "resolve",
            "--agent",
            "main",
            "--id",
            "edited",
            "--outcome",
            "SUPERSEDED: kept the edit",
        ],
    );
    let got = ok(&dir, &["get", "--agent", "main", "--id", "edited"]);
    assert!(got.get("drifted").is_none());
}

#[test]
fn a_note_with_no_stamp_reads_as_before_and_a_bad_stamp_is_an_error() {
    let dir = project("stamp-old");
    init(&dir);
    new_note(&dir, "old", "question");
    new_note(&dir, "bad", "finding");
    let path = note_file(&dir, "old");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, without_stamp(&text)).unwrap();
    let got = ok(&dir, &["get", "--agent", "main", "--id", "old"]);
    assert!(got.get("stamp").is_none() && got.get("drifted").is_none());
    let check = ok(&dir, &["check"]);
    assert_eq!(
        check
            .get("drifted")
            .and_then(Value::as_array)
            .map(<[Value]>::len),
        Some(0)
    );
    // The next write gives it one.
    let r = ok(
        &dir,
        &[
            "resolve",
            "--agent",
            "main",
            "--id",
            "old",
            "--outcome",
            "Yes.",
        ],
    );
    assert!(s(&r, "stamp").starts_with("sha256-c1:"));

    let bad = note_file(&dir, "bad");
    let text = fs::read_to_string(&bad).unwrap();
    let stamp = stamp_line(&text).to_string();
    for wrong in ["sha256-c9:abc", "not a stamp", ""] {
        fs::write(&bad, text.replace(&stamp, wrong)).unwrap();
        let err = run(&dir, &["get", "--agent", "main", "--id", "bad"]).unwrap_err();
        assert!(err.contains("bad.md") && err.contains("stamp"), "{err}");
        assert!(run(&dir, &["check"]).is_err());
    }
}

#[test]
fn promote_records_source_and_returns_the_relatum_ref_and_stamp() {
    let dir = project("stamp-promote");
    init(&dir);
    fs::create_dir(dir.join(".swarmnotes")).unwrap();
    new_note(&dir, "pick-queue", "decision");
    let reply = ok(
        &dir,
        &[
            "promote",
            "--agent",
            "main",
            "--id",
            "pick-queue",
            "--scope",
            "net",
        ],
    );
    assert_eq!(s(&reply, "ref"), "relatum:net/pick-queue");
    assert_eq!(s(&reply, "source"), "libellus:main/pick-queue");
    let rel = fs::read_to_string(dir.join(".swarmnotes/net/pick-queue.md")).unwrap();
    assert_eq!(s(&reply, "stamp"), libellus::note::c1_stamp(&rel));
    let head = rel.split("\n---\n").next().unwrap();
    assert!(
        head.contains("\nsource: libellus:main/pick-queue\n"),
        "{rel}"
    );
    let source_stamp = head
        .lines()
        .find_map(|l| l.strip_prefix("source_stamp: "))
        .unwrap();
    assert_eq!(source_stamp, s(&reply, "source_stamp"));

    // The Libellus note after promotion carries exactly that stamp.
    let mine = fs::read_to_string(note_file(&dir, "pick-queue")).unwrap();
    assert!(mine.contains("promoted: net/pick-queue"));
    assert_eq!(stamp_line(&mine), source_stamp);
    let got = ok(&dir, &["get", "--agent", "main", "--id", "pick-queue"]);
    assert_eq!(s(&got, "stamp"), source_stamp);
    assert!(got.get("drifted").is_none());

    // A taken id gets a suffix; source_stamp follows the id it really got.
    fs::remove_file(dir.join(".swarmnotes/net/pick-queue.md")).unwrap();
    fs::write(dir.join(".swarmnotes/net/pick-queue.md"), "taken\n").unwrap();
    // Undo the promotion by hand (an unstamped note, as before 1.6.0).
    let second = without_stamp(&mine.replace("promoted: net/pick-queue\n", ""));
    fs::write(note_file(&dir, "pick-queue"), second).unwrap();
    let again = ok(
        &dir,
        &[
            "promote",
            "--agent",
            "main",
            "--id",
            "pick-queue",
            "--scope",
            "net",
        ],
    );
    assert_eq!(s(&again, "ref"), "relatum:net/pick-queue-2");
    let mine = fs::read_to_string(note_file(&dir, "pick-queue")).unwrap();
    assert!(mine.contains("promoted: net/pick-queue-2"));
    assert_eq!(stamp_line(&mine), s(&again, "source_stamp"));
}
