//! The 2026-12-11 field report: nothing the brief shows as current may be
//! overtaken. One state slot per agent and `supersedes`; a board project
//! replaced from a plain list and aged; open questions that close by lane
//! and come back to their author; a long summary kept, not refused. And a
//! store written by 1.8.0 opens unchanged.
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

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn days_ago(days: i64) -> String {
    fsx::iso_of(fsx::now_secs() - days * 86_400)
}

fn section<'a>(text: &'a str, heading: &str) -> &'a str {
    let start = text
        .find(heading)
        .unwrap_or_else(|| panic!("no {heading}:\n{text}"));
    let rest = &text[start + heading.len()..];
    let end = rest.find("\n## ").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

fn note_file(dir: &Path, id: &str) -> String {
    fs::read_to_string(dir.join(format!(".libellus/agents/main/notes/{id}.md"))).unwrap()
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

#[test]
fn a_new_state_retires_the_old_one_in_the_same_call() {
    let dir = project("f1211-slot");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "ask",
            "--summary",
            "Asked whether to delete the old folders: NOT approved. Delete nothing",
        ],
    );
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "decision",
            "--id",
            "approved",
            "--summary",
            "The owner approved the deletion; done",
        ],
    );
    // The state was written an hour ago (a note of a later call counts as
    // later; a note stamped in the state's own second does not).
    set_time(
        &dir.join(".libellus/agents/main/notes/ask.md"),
        "created",
        &fsx::iso_of(fsx::now_secs() - 3600),
    );
    // The state line says, in the same line, that a later note may overtake it.
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    assert!(
        state.starts_with("- ask: Asked whether to delete the old folders: NOT approved. Delete nothing (1h; 1 later note may overtake it. Write a fresh state: libellus_note --kind context)\n"),
        "{brief}"
    );
    // Writing a new state retires the old one in the same call.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "done",
            "--summary",
            "Old folders deleted with approval",
        ],
    ));
    assert_eq!(strs(out.get("retired")), vec!["ask"], "{}", out.to_json());
    let old = note_file(&dir, "ask");
    assert!(old.contains("\nsuperseded: true\n"), "{old}");
    assert!(old.contains("Outcome: SUPERSEDED: by done"), "{old}");
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    assert_eq!(
        state.trim_end(),
        "- done: Old folders deleted with approval (0m)",
        "{brief}"
    );
    assert!(!brief.contains("Delete nothing"), "{brief}");
    // Still readable by id.
    let got = parsed(&ok(&dir, &["get", "--id", "ask"]));
    assert_eq!(got.get("superseded").and_then(Value::as_bool), Some(true));
    // One context item among other kinds in a batch takes the slot.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"finding","id":"f","summary":"A finding"},{"kind":"context","id":"s2","summary":"Second"}]"#,
        ],
    ));
    assert_eq!(strs(out.get("retired")), vec!["done"]);
    assert!(out.get("warnings").is_none(), "{}", out.to_json());
    let brief = ok(&dir, &["brief"]);
    assert!(
        section(&brief, "## Current state\n").starts_with("- s2: Second (0m)\n"),
        "{brief}"
    );
    // The check sees nothing odd.
    let check = parsed(&ok(&dir, &["check"]));
    assert_eq!(check.get("warnings").map(Value::to_json), Some("[]".into()));
}

#[test]
fn several_context_items_in_one_batch_take_no_slot_as_in_1_8() {
    // Untagged context items in one batch (a caller that is not a compaction
    // line, whose lines are tagged from-compact and handled below): they must
    // not retire the real state or each other.
    let dir = project("f1211-many-contexts");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "real",
            "--summary",
            "The real state",
        ],
    );
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"context","id":"c1","summary":"Line one"},{"kind":"context","id":"c2","summary":"Line two"},{"kind":"context","id":"c3","summary":"Line three"}]"#,
        ],
    ));
    assert_eq!(out.get("written").and_then(Value::as_u64), Some(3));
    assert!(out.get("retired").is_none(), "{}", out.to_json());
    assert_eq!(
        strs(out.get("warnings")),
        vec!["3 context notes in one batch: none took the state slot and nothing was retired. To write your state, send one context note (alone, or as the only context item of a batch)."]
    );
    for id in ["real", "c1", "c2", "c3"] {
        let text = note_file(&dir, id);
        assert!(!text.contains("superseded"), "{id}: {text}");
    }
    let got = parsed(&ok(&dir, &["get", "--id", "real"]));
    assert!(got.get("superseded").is_none());
    // The single form still takes the slot.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "next",
            "--summary",
            "Next state",
        ],
    ));
    assert_eq!(strs(out.get("retired")), vec!["real", "c1", "c2", "c3"]);
}

#[test]
fn supersedes_retires_named_notes_and_a_bad_id_refuses_only_its_item() {
    let dir = project("f1211-supersedes");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"context","id":"state","summary":"NOT approved. Delete nothing"},{"kind":"finding","id":"slow","summary":"The build is slow"}]"#,
        ],
    );
    // A decision retires the state and a finding it overturns, in one call.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--kind",
            "decision",
            "--id",
            "go",
            "--summary",
            "Approved: delete them",
            "--supersedes",
            "state",
            "--supersedes",
            "slow",
        ],
    ));
    assert_eq!(strs(out.get("retired")), vec!["state", "slow"]);
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    assert!(
        state.starts_with("- none current: the last state note, state, was retired by a later note (0m old). Read it with libellus_get --id state; write a fresh state with libellus_note --kind context.\n"),
        "{brief}"
    );
    assert!(!brief.contains("Delete nothing"), "{brief}");
    assert!(!brief.contains("The build is slow"), "{brief}");
    let reply = talk_env(
        &dir,
        call("libellus_brief", r#"{"agent":"main"}"#, 1).as_bytes(),
        &[("LIBELLUS_AGENT", "main")],
    );
    assert!(
        reply[0].contains(r#"state_retired\":{\"id\":\"state\""#),
        "{}",
        reply[0]
    );
    // An unknown id refuses that item alone; the rest of the batch lands.
    let raw = ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"finding","id":"ok-one","summary":"Lands"},{"kind":"finding","summary":"Names a ghost","supersedes":["ghost"]}]"#,
        ],
    );
    let out = parsed(&raw);
    assert_eq!(strs(out.get("ids")), vec!["ok-one"]);
    let refused = out.get("refused").and_then(Value::as_array).unwrap();
    let reason = refused[0].get("reason").and_then(Value::as_str).unwrap();
    assert!(reason.starts_with("supersedes: no note \"ghost\""), "{raw}");
}

#[test]
fn a_project_list_is_replaced_in_one_call_and_old_projects_say_so() {
    let dir = project("f1211-board");
    init(&dir);
    ok(
        &dir,
        &[
            "plan",
            "--outline",
            "- [ ] Order\n  - [x] Step 1\n  - [~] Step 2\n  - [ ] Step 3\n  - [ ] Step 4\n",
        ],
    );
    // A plain list: Step 4 first, then Step 2 (case and full stop aside),
    // then a new step. Step 3 is left out; Step 1 is done and stays.
    let out = parsed(&ok(
        &dir,
        &[
            "plan",
            "--replace",
            "order",
            "--outline",
            "- step 4.\n- Step 2\n- New step\n",
        ],
    ));
    assert_eq!(
        strs(out.get("kept")),
        vec!["step-4", "step-2"],
        "{}",
        out.to_json()
    );
    assert_eq!(strs(out.get("added")), vec!["new-step"]);
    assert_eq!(strs(out.get("closed")), vec!["step-3"]);
    let board = parsed(&ok(&dir, &["board", "--open_only", "false"]));
    let text = board.get("text").and_then(Value::as_str).unwrap();
    assert_eq!(
        text,
        "- [ ] order: Order\n  - [x] step-1: Step 1\n  - [ ] step-4: Step 4\n  - [~] step-2: Step 2\n  - [ ] new-step: New step\n  - [-] step-3: Step 3 -> Left out when the project's list was replaced\n",
        "{text}"
    );
    // Boxes set status; the project closes when the list is all done.
    let out = parsed(&ok(
        &dir,
        &[
            "plan",
            "--replace",
            "order",
            "--outline",
            "- [x] Step 4\n- [x] Step 2\n- [-] New step\n",
        ],
    ));
    assert_eq!(
        out.get("archived").map(|a| a.to_json().contains("order")),
        Some(true)
    );
    // A task is not a project; replace needs a list.
    ok(
        &dir,
        &["plan", "--outline", "- [ ] Live\n  - [ ] Doing it\n"],
    );
    let err = fails(
        &dir,
        &["plan", "--replace", "doing-it", "--outline", "- x\n"],
    );
    assert!(err.contains("replace takes a project"), "{err}");
    let err = fails(&dir, &["plan", "--replace", "live"]);
    assert!(err.contains("replace takes outline"), "{err}");

    // An age on each project; one with no change for 3 days is possibly
    // stale and its tasks are not listed as work.
    ok(
        &dir,
        &["plan", "--outline", "- [ ] Old order\n  - [~] Old step\n"],
    );
    for id in ["old-order", "old-step"] {
        set_time(
            &dir.join(format!(".libellus/board/{id}.md")),
            "updated",
            &days_ago(5),
        );
    }
    let brief = ok(&dir, &["brief"]);
    let board = section(&brief, "## Board\n");
    assert!(
        board.contains("- [ ] live > doing-it: Doing it (0m)\n"),
        "{brief}"
    );
    assert!(!board.contains("old-step: Old step"), "{brief}");
    assert!(
        board.contains("- project old-order: Old order, 1 open (5d, possibly stale: no change for 3d or more, not shown as work)\n"),
        "{brief}"
    );
    assert!(
        board.contains("- project live: Live, 1 open (0m)\n"),
        "{brief}"
    );
    assert!(
        board.contains("Replace its list: libellus_plan replace=old-order outline="),
        "{brief}"
    );
    let shown = parsed(&ok(&dir, &["board"]));
    assert!(
        shown
            .get("text")
            .and_then(Value::as_str)
            .unwrap()
            .contains("Possibly stale, no change for 3d or more: old-order (5d)."),
        "{}",
        shown.to_json()
    );
    // The limit is a setting.
    let relaxed = ok_env(&dir, &["brief"], &[("LIBELLUS_PROJECT_DAYS", "7")]);
    assert!(
        relaxed.contains("old-order > old-step: Old step (5d, stale: still doing?)"),
        "{relaxed}"
    );
    assert!(!relaxed.contains("possibly stale"), "{relaxed}");
}

#[test]
fn questions_close_by_lane_and_old_ones_come_back_to_their_author() {
    let dir = project("f1211-questions");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"question","id":"q-a","summary":"Which port for lane two?","lane":"lane-2"},{"kind":"question","id":"q-b","summary":"Does lane two need a lock?","lane":"lane-2"},{"kind":"question","id":"q-c","summary":"Should Probatio run on the engine crate?"},{"kind":"question","id":"q-d","summary":"Is the cache warm?"}]"#,
        ],
    );
    assert!(note_file(&dir, "q-a").contains("\nlane: lane-2\n"));
    // A typo names the lanes that exist.
    let err = fails(&dir, &["resolve", "--lane", "lane-3"]);
    assert!(
        err.contains("no open question in lane \"lane-3\". Lanes with open questions: lane-2."),
        "{err}"
    );
    // One call closes the lane's questions.
    let out = parsed(&ok(&dir, &["resolve", "--lane", "lane-2"]));
    assert_eq!(strs(out.get("ids")), vec!["q-a", "q-b"]);
    assert!(note_file(&dir, "q-b").contains("Outcome: Closed with lane lane-2"));
    // Two questions not asked for 5 days come back as answer, drop or keep.
    for id in ["q-c", "q-d"] {
        set_time(
            &dir.join(format!(".libellus/agents/main/notes/{id}.md")),
            "created",
            &days_ago(5),
        );
    }
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "question",
            "--id",
            "q-e",
            "--summary",
            "Does PUT retry?",
        ],
    );
    let brief = ok(&dir, &["brief"]);
    assert!(
        brief.contains("## Open questions (1 fresh, 2 over 3d)\n"),
        "{brief}"
    );
    let old = section(
        &brief,
        "## Old questions (2, not asked for 3d): answer, drop or keep each\n",
    );
    assert!(
        old.contains("- q-c: Should Probatio run on the engine crate? (5d)\n"),
        "{brief}"
    );
    assert!(
        old.contains(r#"Keep (asked again in 3d): libellus_resolve keep=["q-c"]."#),
        "{brief}"
    );
    // Keep renews one; a note that is not an open question is refused alone.
    let out = parsed(&ok(&dir, &["resolve", "--keep", "q-d", "--keep", "q-a"]));
    assert_eq!(strs(out.get("ids")), vec!["q-d"]);
    assert!(out.get("partial").is_some(), "{}", out.to_json());
    assert!(note_file(&dir, "q-d").contains("\nrenewed: "));
    let brief = ok(&dir, &["brief"]);
    assert!(
        brief.contains("## Open questions (2 fresh, 1 over 3d)\n"),
        "{brief}"
    );
    assert!(
        brief.contains("- q-d: Is the cache warm? (5d)\n"),
        "{brief}"
    );
    // Drop is an outcome.
    ok(
        &dir,
        &[
            "resolve",
            "--id",
            "q-c",
            "--outcome",
            "Dropped: no longer asked",
        ],
    );
    let brief = ok(&dir, &["brief"]);
    assert!(brief.contains("## Open questions (2)\n"), "{brief}");
    assert!(!brief.contains("## Old questions"), "{brief}");
    // keep and lane stand alone.
    let err = fails(
        &dir,
        &["resolve", "--keep", "q-d", "--id", "q-e", "--outcome", "x"],
    );
    assert!(
        err.contains("keep renews open questions on its own"),
        "{err}"
    );
}

#[test]
fn a_long_summary_is_kept_cut_at_a_word_and_a_batch_lands_whole() {
    let dir = project("f1211-summary");
    init(&dir);
    let long = "The owner approved deleting the four old worktrees after the review; ".repeat(4);
    let long = long.trim_end();
    assert!(long.chars().count() > 200);
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--kind",
            "finding",
            "--id",
            "long",
            "--summary",
            long,
            "--body",
            "Detail.",
        ],
    ));
    let warnings = strs(out.get("warnings"));
    assert_eq!(
        warnings,
        vec![format!(
            "summary was {} characters, over 200: cut at a word end; the whole text opens the body",
            long.chars().count()
        )]
    );
    let got = parsed(&ok(&dir, &["get", "--id", "long"]));
    let summary = got.get("summary").and_then(Value::as_str).unwrap();
    assert!(summary.chars().count() <= 200, "{summary}");
    assert!(summary.ends_with("..."), "{summary}");
    let stem = summary.trim_end_matches("...");
    assert!(long.starts_with(stem), "{summary}");
    assert_eq!(
        long.as_bytes()[stem.len()],
        b' ',
        "cut inside a word: {summary}"
    );
    assert_eq!(
        got.get("body").and_then(Value::as_str),
        Some(format!("{long}\n\nDetail.").as_str())
    );
    // A batch of long summaries lands whole: no partial, no refused.
    let item = format!(r#"{{"kind":"decision","summary":"{long}"}}"#);
    let raw = ok(&dir, &["note", "--notes", &format!("[{item},{item}]")]);
    let out = parsed(&raw);
    assert_eq!(out.get("written").and_then(Value::as_u64), Some(2), "{raw}");
    assert!(
        out.get("partial").is_none() && out.get("refused").is_none(),
        "{raw}"
    );
    assert_eq!(strs(out.get("warnings")).len(), 2, "{raw}");
    // Other faults keep the refused shape Mem-Harness reads.
    let raw = ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"finding","summary":"fine"},{"kind":"finding","summary":"a\nb"}]"#,
        ],
    );
    assert!(
        raw.starts_with(r#"{"partial":"wrote 1 of 2 notes"#),
        "{raw}"
    );
    // The schema says the limit in characters.
    let reply = talk(
        &dir,
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
    );
    assert!(reply[0].contains("up to 200 characters (longer: cut at a word, kept whole in body)"));
}

/// Copy `from` into `to`, recursively.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            fs::copy(e.path(), &target).unwrap();
        }
    }
}

/// Every file under `dir` with its bytes, sorted by path.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, fs::read(&p).unwrap()));
            }
        }
    }
    walk(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn a_store_written_by_1_8_0_opens_unchanged() {
    let dir = project("f1211-old-store");
    let store = dir.join(".libellus");
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-1.8.0"),
        &store,
    );
    let notes = store.join("agents/main/notes");
    let before = snapshot(&notes);
    let board_before = snapshot(&store.join("board"));
    // Every read works, says nothing is wrong, and changes no note or task.
    let check = parsed(&ok(&dir, &["check"]));
    assert_eq!(
        check.get("ok").and_then(Value::as_bool),
        Some(true),
        "{}",
        check.to_json()
    );
    assert_eq!(check.get("warnings").map(Value::to_json), Some("[]".into()));
    assert_eq!(check.get("drifted").map(Value::to_json), Some("[]".into()));
    let ls = parsed(&ok(&dir, &["ls", "--bodies", "true"]));
    assert_eq!(ls.get("total").and_then(Value::as_u64), Some(7));
    for id in ["where", "use-queue", "q-port", "d-old"] {
        let got = parsed(&ok(&dir, &["get", "--id", id]));
        assert!(got.get("drifted").is_none(), "{id}");
        assert!(
            got.get("lane").is_none() && got.get("renewed").is_none(),
            "{id}"
        );
    }
    // Disable default expiry so the 2026-12-11 1.8.0 fixture verifies read-side
    // compatibility regardless of the wall-clock date.
    let brief = ok_env(
        &dir,
        &["brief"],
        &[
            ("LIBELLUS_EXPIRE_DAYS", "0"),
            ("LIBELLUS_STALL_DAYS", "0"),
            ("LIBELLUS_ARCHIVE_DAYS", "0"),
        ],
    );
    assert!(
        brief.starts_with("# Libellus brief for main\n\n## Current state\n"),
        "{brief}"
    );
    assert!(
        brief.contains("- d-old: Use 8 workers (replaced, "),
        "{brief}"
    );
    ok(&dir, &["board"]);
    ok(&dir, &["ledger"]);
    assert!(snapshot(&notes) == before, "a read changed a note");
    assert!(
        snapshot(&store.join("board")) == board_before,
        "a read changed the board"
    );
    // The first 1.9 state retires the 1.8 one; the rest are untouched.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "now",
            "--summary",
            "Deletion approved and done",
        ],
    ));
    assert_eq!(strs(out.get("retired")), vec!["where"]);
    let after = snapshot(&notes);
    let changed: Vec<&str> = after
        .iter()
        .filter(|(p, b)| before.iter().any(|(q, c)| q == p && c != b))
        .map(|(p, _)| p.as_str())
        .collect();
    assert_eq!(changed, ["where.md"]);
    let check = parsed(&ok(&dir, &["check"]));
    assert_eq!(check.get("ok").and_then(Value::as_bool), Some(true));
    assert_eq!(check.get("warnings").map(Value::to_json), Some("[]".into()));
    // A project list from 1.8 is replaced like any other.
    let out = parsed(&ok(
        &dir,
        &[
            "plan",
            "--replace",
            "order-of-the-day",
            "--outline",
            "- Step 3\n- Step 5\n",
        ],
    ));
    assert_eq!(strs(out.get("kept")), vec!["step-3"]);
    assert_eq!(strs(out.get("closed")), vec!["step-2"]);
}

#[test]
fn notes_of_the_states_own_call_are_not_later_notes() {
    let dir = project("f1211-same-call");
    init(&dir);
    // The state and a finding in one batch are one moment.
    ok(
        &dir,
        &[
            "note",
            "--notes",
            r#"[{"kind":"context","id":"b","summary":"State B"},{"kind":"finding","id":"x","summary":"x"}]"#,
        ],
    );
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    assert!(state.starts_with("- b: State B (0m)\n"), "{brief}");
    assert!(!brief.contains("may overtake"), "{brief}");
    // A note an hour after the state does count; the batch's own item still
    // does not (the state is moved back so the second is plainly later).
    set_time(
        &dir.join(".libellus/agents/main/notes/b.md"),
        "created",
        &fsx::iso_of(fsx::now_secs() - 7200),
    );
    set_time(
        &dir.join(".libellus/agents/main/notes/x.md"),
        "created",
        &fsx::iso_of(fsx::now_secs() - 7200),
    );
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "finding",
            "--id",
            "y",
            "--summary",
            "later",
        ],
    );
    let brief = ok(&dir, &["brief"]);
    assert!(
        section(&brief, "## Current state\n")
            .starts_with("- b: State B (2h; 1 later note may overtake it."),
        "{brief}"
    );
}

#[test]
fn the_spend_line_names_only_agents_with_a_recent_entry() {
    let dir = project("f1211-spend");
    init(&dir);
    let spend = |agent: &str, secs_ago: i64, key: &str| {
        ok(
            &dir,
            &[
                "spend",
                "--agent",
                agent,
                "--task",
                "build",
                "--context",
                "400000",
                "--key",
                key,
                "--at",
                &fsx::iso_of(fsx::now_secs() - secs_ago),
            ],
        );
    };
    spend("ended", 5 * 3600, "k1");
    let brief = ok(&dir, &["brief"]);
    // Nothing recent: no line at all, but the ledger still shows the agent.
    assert!(!brief.contains("Refresh these agents"), "{brief}");
    assert!(ok(&dir, &["ledger"]).contains("ended"));
    spend("live", 600, "k2");
    let brief = ok(&dir, &["brief"]);
    assert!(
        brief.contains("Refresh these agents (context past 350000): live 400000 (10m ago)."),
        "{brief}"
    );
    assert!(!brief.contains("ended 400000"), "{brief}");
    let ledger = ok(&dir, &["ledger"]);
    assert!(
        ledger.contains("ended") && ledger.contains("live"),
        "{ledger}"
    );
    // The setting widens the window.
    let wide = ok_env(&dir, &["brief"], &[("LIBELLUS_SPEND_HOURS", "8")]);
    assert!(wide.contains("ended 400000 (5h ago)"), "{wide}");
}

/// What Mem-Harness 0.11.0 and older send after a compaction: lines as
/// `context` items tagged `from-compact`.
#[test]
fn compaction_lines_from_an_older_harness_never_take_the_state_slot() {
    let dir = project("f1211-compact");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--agent",
            "probe",
            "--kind",
            "context",
            "--summary",
            "s",
            "--id",
            "probe/state",
        ],
    );
    let state_of = |dir: &Path| {
        let brief = ok(dir, &["brief", "--agent", "probe"]);
        section(&brief, "## Current state\n").to_string()
    };
    // Several lines.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--agent",
            "probe",
            "--notes",
            r#"[{"kind":"context","summary":"p one","tags":["from-compact"]},{"kind":"context","summary":"p two","tags":["from-compact"]},{"kind":"finding","summary":"p three"}]"#,
        ],
    ));
    assert!(out.get("retired").is_none(), "{}", out.to_json());
    let warnings = strs(out.get("warnings"));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("from-compact"), "{warnings:?}");
    assert!(
        state_of(&dir).starts_with("- probe/state: s ("),
        "{}",
        state_of(&dir)
    );
    // One line: it used to take the slot and retire the real state.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--agent",
            "probe",
            "--notes",
            r#"[{"kind":"context","summary":"p four","tags":["from-compact"]},{"kind":"finding","summary":"p five"}]"#,
        ],
    ));
    assert!(out.get("retired").is_none(), "{}", out.to_json());
    assert_eq!(strs(out.get("warnings")).len(), 1, "{}", out.to_json());
    assert!(
        state_of(&dir).starts_with("- probe/state: s ("),
        "{}",
        state_of(&dir)
    );
    // The single form too; the line is kept as a finding with its tag.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--agent",
            "probe",
            "--kind",
            "context",
            "--summary",
            "p six",
            "--tags",
            "from-compact",
            "--id",
            "p-six",
        ],
    ));
    assert_eq!(out.get("kind").and_then(Value::as_str), Some("finding"));
    assert!(out.get("retired").is_none(), "{}", out.to_json());
    assert_eq!(strs(out.get("warnings")).len(), 1, "{}", out.to_json());
    let got = parsed(&ok(&dir, &["get", "--agent", "probe", "--id", "p-six"]));
    assert_eq!(got.get("kind").and_then(Value::as_str), Some("finding"));
    assert!(got.to_json().contains("from-compact"), "{}", got.to_json());
    assert!(
        state_of(&dir).starts_with("- probe/state: s ("),
        "{}",
        state_of(&dir)
    );
    let real = fs::read_to_string(dir.join(".libellus/agents/probe/notes/probe/state.md")).unwrap();
    assert!(!real.contains("superseded"), "{real}");
    // An untagged state still takes the slot and retires the old one.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--agent",
            "probe",
            "--kind",
            "context",
            "--summary",
            "next",
            "--id",
            "next",
        ],
    ));
    assert_eq!(strs(out.get("retired")), vec!["probe/state"]);
}

#[test]
fn a_from_compact_context_note_written_by_1_8_is_never_the_state() {
    let dir = project("f1211-old-compact");
    init(&dir);
    ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "real",
            "--summary",
            "The real state",
        ],
    );
    // As 1.8 stored it: kind context, tagged, written after the real state.
    set_time(
        &dir.join(".libellus/agents/main/notes/real.md"),
        "created",
        &days_ago(1),
    );
    let notes = dir.join(".libellus/agents/main/notes");
    fs::write(
        notes.join("line.md"),
        format!(
            "---\nkind: context\nstatus: resolved\nsummary: A compaction line\nagent: main\ncreated: {}\ntags: [from-compact]\n---\n\nbody\n",
            fsx::now_iso()
        )
,
    )
    .unwrap();
    let brief = ok(&dir, &["brief"]);
    let state = section(&brief, "## Current state\n");
    assert!(
        state.starts_with("- real: The real state (1d; 1 later note"),
        "{brief}"
    );
    assert!(!state.contains("A compaction line"), "{brief}");
    // A new state does not rewrite the compaction line.
    let out = parsed(&ok(
        &dir,
        &[
            "note",
            "--kind",
            "context",
            "--id",
            "new",
            "--summary",
            "New state",
        ],
    ));
    assert_eq!(strs(out.get("retired")), vec!["real"]);
}

#[test]
fn ready_counts_notes_in_folders() {
    let dir = project("f1211-ready");
    init(&dir);
    for id in ["a", "b/c", "b/d", "e/f"] {
        ok(
            &dir,
            &["note", "--kind", "finding", "--id", id, "--summary", id],
        );
    }
    let ready = ok(&dir, &["ready"]);
    assert!(ready.starts_with("4 notes,"), "{ready}");
}
