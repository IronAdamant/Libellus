//! The session brief: what an agent still needs after compaction.
//!
//! Sections are capped by `max_items` (at most 50) and the text by 8 KiB.
//! Open questions, decisions, findings and task costs are newest first, so a
//! host that cuts the tail keeps the latest items. Every line ends in its
//! age (`(5d)`). Text is never cut inside a line: when the brief does not
//! fit, it is composed again with fewer items per section, and the state
//! note's body is kept as whole lines and sentences with the call that
//! returns the rest. A ledger that cannot be read does not blank the notes:
//! costs are zero and `ledger_error` says why.
//!
//! The brief never shows old things as current. The state line is the
//! agent's newest `context` note, with its age and, when the agent wrote
//! notes after it, how many "may overtake it" and the call that writes a
//! fresh one, in the same line. A state retired by a later note, or older
//! than `LIBELLUS_STATE_DAYS`, is not shown: one line names it. A `doing`
//! task unchanged for `LIBELLUS_DOING_DAYS` is marked stale; a project with
//! no change for `LIBELLUS_PROJECT_DAYS` is shown as possibly stale, not as
//! work. Open questions not asked or kept for `LIBELLUS_QUESTION_DAYS` are
//! counted apart and put back to their author: answer, drop or keep. Open
//! questions that look alike fold into one line, and an open question that
//! a newer decision looks like it answers is listed under "Looks answered"
//! with the ready `libellus_resolve` call. Similarity and "Looks answered"
//! are suggestions only; the brief writes only when default expiry sweeps
//! stale questions, stalled tasks, or idle projects (`crate::expire`).

use crate::age::{self, Settings};
use crate::json::Value;
use crate::ledger::{self, Totals};
use crate::note::{self, Note};
use crate::similar;
use crate::store::Store;
use crate::tool::Args;

const MAX_ITEMS: usize = 50;
const MAX_TEXT: usize = 8192;
/// Most characters of the state note's body in the brief.
const STATE_CHARS: usize = 500;
/// Most characters of `context.body` in compact JSON briefs (the text section
/// still shows up to `STATE_CHARS`).
const COMPACT_CONTEXT_BODY_CHARS: usize = 160;
/// Hard UTF-8 byte cap for `context.body` in compact JSON briefs so multibyte
/// state bodies cannot starve warnings or `text`.
const COMPACT_CONTEXT_BODY_BYTES: usize = 200;
/// Most "Looks answered" lines in the text.
const ANSWERED_LINES: usize = 3;
/// Most open questions folded by likeness and checked against decisions;
/// older ones are listed as they are.
const MAX_COMPARED: usize = 1000;
/// Most recent decisions checked as answers.
const MAX_ANSWERS: usize = 200;
/// Most similar ids named on a folded line.
const FOLD_IDS: usize = 3;

pub fn run(a: &Args) -> Result<Value, String> {
    let agent = a.str("agent").unwrap_or_default();
    let Some(store) = Store::find_with(&a.root_opts())? else {
        return Ok(Value::obj(vec![
            ("agent", Value::str(agent)),
            ("truncated", Value::Bool(false)),
            (
                "text",
                Value::String(format!(
                    "# Libellus brief for {agent}\n\nNo notes yet, and no board or ledger. The first {}, {} or {} creates the store.\n",
                    crate::tool::seen("libellus_note"),
                    crate::tool::seen("libellus_plan"),
                    crate::tool::seen("libellus_spend"),
                )),
            ),
        ]));
    };
    let _ = crate::reap::reap_abandoned(&store.dir);
    let requested = a.uint("max_items").unwrap_or(5) as usize;
    let max = if requested == 0 {
        0
    } else {
        requested.min(MAX_ITEMS)
    };
    let loaded = note::load_all(&store, agent)?;
    let mut notes = loaded.notes;
    let now = crate::fsx::now_secs();
    let settings = Settings::from_env();
    // Expiry first, so the brief shows the store as it now is and announces
    // what it closed, once.
    let mut swept = crate::expire::Swept::default();
    crate::expire::questions(&store, agent, &mut notes, settings, now, &mut swept);
    let (totals, tasks, entry_count, ledger_error, ledger_warnings) =
        match ledger::load_report(&store, agent) {
            Ok(summed) => {
                let err = match (summed.overflow_line, store.ledger_path(agent)) {
                    (Some(line), Ok(path)) => Some(format!(
                        "{}. Totals above stop before that line.",
                        ledger::overflow_text(&path, line)
                    )),
                    _ => None,
                };
                let tasks = ledger::by_task_recent(&summed.entries)?;
                (
                    summed.totals,
                    tasks,
                    summed.entries.len(),
                    err.map(|text| cap_hint(text, agent)),
                    summed.warnings,
                )
            }
            Err(err) => (
                Totals::default(),
                Vec::new(),
                0,
                Some(cap_hint(err, agent)),
                Vec::new(),
            ),
        };
    let enabled = crate::groups::enabled(
        crate::tools::TOOLS,
        "libellus",
        crate::tools::GROUPS,
        Some(&store.project),
    );
    let board_on = enabled.tools.iter().any(|t| t.group == "board");
    let ledger_on = enabled.tools.iter().any(|t| t.group == "ledger");
    if board_on {
        crate::expire::board(&store, settings, now, &mut swept);
    }
    let board = board_on.then(|| {
        crate::board::load(&store).map(|live| (live, crate::board_view::archived_count(&store)))
    });
    let spend_watch = if ledger_on {
        crate::meter::brief_lines(&store, &crate::meter::Settings::from_env(), now)
    } else {
        Vec::new()
    };
    let integrity_problems = crate::check::integrity_problems(&store);
    let mut warnings = loaded.warnings;
    warnings.extend(ledger_warnings);
    warnings.extend(swept.errors.iter().cloned());
    for problem in &integrity_problems {
        let msg = crate::fsx::clip(problem, 300).to_string();
        if !warnings.iter().any(|w| w == &msg) {
            warnings.push(msg);
        }
    }
    let view = View::new(&notes, now, settings);
    let parts = Parts {
        agent,
        view: &view,
        board: board.as_ref(),
        totals: &totals,
        tasks: &tasks,
        entry_count,
        ledger_on,
        ledger_error: ledger_error.as_deref(),
        spend_watch: &spend_watch,
        warnings: &warnings,
        swept: &swept,
        now,
        settings,
    };

    // Compact-by-default text cap (<= 3.5 KiB) unless verbose or an explicit
    // wide `max_items > 5` request is given without `max_bytes`.
    let compact = a.compact_opts();
    let explicit_wide = a.uint("max_items").is_some_and(|n| n > 5) && compact.max_bytes.is_none();
    let text_budget = if compact.verbose || explicit_wide {
        MAX_TEXT
    } else {
        compact
            .max_bytes
            .unwrap_or(crate::compact_out::REPORT_MAX_BYTES)
    };

    // Fewer items per section until the text fits; whole lines only.
    let mut shown = max;
    let mut out = compose(&parts, shown, false);
    while out.len() > text_budget && shown > 1 {
        shown -= 1;
        out = compose(&parts, shown, true);
    }
    let mut truncated = requested > MAX_ITEMS || shown < max || out.truncated;
    let mut raw_text = out.text.clone();
    raw_text.push_str(&out.next);
    let full_localized_text = crate::tool::localize(&raw_text);
    let mut text = out.text.clone();
    if out.len() > text_budget {
        if compact.verbose || explicit_wide {
            let notice = format!(
                "\nBrief cut after a whole line to fit {MAX_TEXT} bytes. Call libellus_ls or libellus_get for the rest.\n"
            );
            let room = MAX_TEXT.saturating_sub(out.next.len() + notice.len());
            cut_whole_lines(&mut text, room);
            text.push_str(&notice);
            text.push_str(&out.next);
        } else {
            text.push_str(&out.next);
            text = crate::compact_out::shape_text(&text, compact, text_budget).text;
        }
        truncated = true;
    } else {
        text.push_str(&out.next);
    }

    let (open_groups, open_total) = view.open_page(shown);
    let old_questions: Vec<Value> = view
        .old_open
        .iter()
        .take(shown)
        .map(|n| note_json(n))
        .collect();
    let decisions = newest(&view.decisions, shown);
    let replaced = newest(&view.replaced, shown);
    let dead_ends = newest(&view.dead_ends, shown);
    let findings = newest(&view.findings, shown);
    let task_rows: Vec<(String, Value)> = tasks
        .iter()
        .take(shown)
        .map(|(key, row)| (key.clone(), row.to_value()))
        .collect();
    let shown_tasks = tasks.len().min(shown);
    let mut pairs = vec![("agent".to_string(), Value::str(agent))];
    if !integrity_problems.is_empty() {
        pairs.push((
            "store_health".to_string(),
            Value::str(crate::velum::health::HealthState::Error.as_str()),
        ));
        pairs.push((
            "store_integrity_errors".to_string(),
            Value::Array(
                integrity_problems
                    .iter()
                    .map(|p| Value::str(crate::fsx::clip(p, 300)))
                    .collect(),
            ),
        ));
    }
    if !warnings.is_empty() {
        pairs.push((
            "warnings".to_string(),
            Value::Array(warnings.iter().map(Value::str).collect()),
        ));
    }
    let compact_mode = !compact.verbose && !explicit_wide;
    pairs.extend(vec![
        ("open_questions".to_string(), groups_json(open_groups)),
        (
            "open_questions_total".to_string(),
            Value::uint(open_total as u64),
        ),
        ("old_questions".to_string(), Value::Array(old_questions)),
        (
            "old_questions_total".to_string(),
            Value::uint(view.old_open.len() as u64),
        ),
        ("recent_decisions".to_string(), notes_json(&decisions)),
        ("replaced_decisions".to_string(), notes_json(&replaced)),
        ("dead_ends".to_string(), notes_json(&dead_ends)),
        ("recent_findings".to_string(), notes_json(&findings)),
        ("context".to_string(), view.context_json(compact_mode)),
        (
            "costs".to_string(),
            Value::obj(vec![
                ("total", totals.to_value()),
                ("by_task", Value::Object(task_rows)),
                ("by_task_total", Value::uint(tasks.len() as u64)),
                (
                    "by_task_omitted",
                    Value::uint(tasks.len().saturating_sub(shown_tasks) as u64),
                ),
            ]),
        ),
        ("truncated".to_string(), Value::Bool(truncated)),
        (
            "text".to_string(),
            Value::String(crate::tool::localize(&text)),
        ),
    ]);
    match view.state {
        State::Dropped(n) | State::Retired(n) => {
            let key = if matches!(view.state, State::Retired(_)) {
                "state_retired"
            } else {
                "state_left_out"
            };
            pairs.push((
                key.to_string(),
                Value::obj(vec![
                    ("id", Value::str(&n.id)),
                    ("created", Value::str(&n.created)),
                ]),
            ));
        }
        State::None | State::Shown(_) => {}
    }
    if !view.answered.is_empty() {
        pairs.push((
            "looks_answered".to_string(),
            Value::Array(
                view.answered
                    .iter()
                    .take(shown)
                    .map(|(q, d)| {
                        Value::obj(vec![
                            ("question", Value::str(&q.id)),
                            ("decision", Value::str(&d.id)),
                            ("outcome", Value::String(answered_outcome(d))),
                        ])
                    })
                    .collect(),
            ),
        ));
    }
    if !swept.is_empty() {
        pairs.push(("expired".to_string(), expired_json(&swept)));
    }
    if !spend_watch.is_empty() {
        pairs.push((
            "spend_watch".to_string(),
            Value::Array(spend_watch.iter().map(Value::str).collect()),
        ));
    }
    let drifted = view.drifted();
    if !drifted.is_empty() {
        pairs.push((
            "drifted".to_string(),
            Value::Array(drifted.iter().map(|id| Value::str(*id)).collect()),
        ));
    }
    match &board {
        Some(Ok(_)) => {
            if let Some(b) = out.board_value {
                pairs.push(("board".to_string(), b));
            }
        }
        Some(Err(e)) => pairs.push(("board_error".to_string(), Value::str(e))),
        None => {}
    }
    if let Some(err) = ledger_error {
        pairs.push(("ledger_error".to_string(), Value::String(err)));
    }
    let reply = Value::Object(pairs);
    if compact.verbose || explicit_wide {
        Ok(reply)
    } else {
        let cap = compact
            .max_bytes
            .unwrap_or(crate::compact_out::REPORT_MAX_BYTES);
        Ok(shape_brief_reply(reply, &full_localized_text, compact, cap))
    }
}

/// Priority-aware compact shaper for `libellus brief` JSON envelopes.
///
/// Guarantees the serialized reply stays strictly `<= cap` bytes while
/// protecting store-integrity diagnostics (`store_health`,
/// `store_integrity_errors`, `warnings`, `board_error`, `ledger_error`) and
/// the top `## Store warnings` prefix of `text`. Expendable structured JSON
/// duplicates of `text` (`context.body`, `board`, note arrays, `costs.by_task`)
/// are trimmed before `text` is ever shortened from the tail.
fn shape_brief_reply(
    mut reply: Value,
    full_text: &str,
    compact: crate::compact_out::CompactOpts,
    cap: usize,
) -> Value {
    if reply.to_json().len() <= cap {
        return reply;
    }

    let mut omitted = 0usize;
    let mark = |v: &mut Value, n: usize| {
        set_obj_key(v, "truncated", Value::Bool(true));
        set_obj_key(v, "truncated_count", Value::uint(n.max(1) as u64));
        set_obj_key(
            v,
            "verbose_hint",
            Value::str(crate::compact_out::VERBOSE_HINT),
        );
    };
    mark(&mut reply, 1);

    // Phase A: clear `context.body` first so large state notes cannot starve
    // `text` or store-corruption warnings.
    if reply.to_json().len() > cap && clear_context_body(&mut reply) {
        omitted += 1;
        mark(&mut reply, omitted);
        if reply.to_json().len() <= cap {
            return reply;
        }
    }

    // Phase B: trim structured JSON duplicates whose content is already in `text`.
    for key in ["board", "looks_answered", "expired", "spend_watch"] {
        if reply.to_json().len() <= cap {
            return reply;
        }
        if remove_obj_key(&mut reply, key) {
            omitted += 1;
            mark(&mut reply, omitted);
        }
    }
    while reply.to_json().len() > cap && pop_cost_task(&mut reply) {
        omitted += 1;
        mark(&mut reply, omitted);
    }
    while reply.to_json().len() > cap && pop_largest_note_array(&mut reply) {
        omitted += 1;
        mark(&mut reply, omitted);
    }
    if reply.to_json().len() <= cap {
        return reply;
    }

    // Phase C: shorten `text` cleanly from the tail (whole lines) to fit the
    // remaining budget, keeping `# Libellus brief` and `## Store warnings` at
    // the top intact.
    let warning_prefix = &full_text[..warning_prefix_end(full_text)];
    let keeps_warnings = |v: &Value| {
        warning_prefix.is_empty()
            || v.get("text")
                .and_then(Value::as_str)
                .is_some_and(|t| t.starts_with(warning_prefix))
    };
    if fit_brief_text(&mut reply, full_text, cap) && keeps_warnings(&reply) {
        omitted += 1;
        mark(&mut reply, omitted);
        if reply.to_json().len() <= cap {
            return reply;
        }
        if fit_brief_text(&mut reply, full_text, cap)
            && keeps_warnings(&reply)
            && reply.to_json().len() <= cap
        {
            return reply;
        }
    }

    // Phase D: when many long diagnostics saturate `cap`, clip individual
    // diagnostic strings evenly rather than dropping distinct error entries,
    // then re-fit `text` so the top warning prefix still fits.
    for limit in [180usize, 120, 80] {
        if clip_diagnostic_strings(&mut reply, limit) {
            omitted += 1;
            mark(&mut reply, omitted);
        }
        if fit_brief_text(&mut reply, full_text, cap)
            && keeps_warnings(&reply)
            && reply.to_json().len() <= cap
        {
            return reply;
        }
    }
    if reply.to_json().len() <= cap {
        return reply;
    }

    // Phase E: final safety net for extreme `--max-bytes` values.
    crate::compact_out::shape_value(reply, compact, cap)
}

fn set_obj_key(val: &mut Value, key: &str, item: Value) {
    if let Value::Object(pairs) = val {
        if let Some((_, slot)) = pairs.iter_mut().find(|(k, _)| k == key) {
            *slot = item;
        } else {
            pairs.push((key.to_string(), item));
        }
    }
}

fn remove_obj_key(val: &mut Value, key: &str) -> bool {
    let Value::Object(pairs) = val else {
        return false;
    };
    if let Some(pos) = pairs.iter().position(|(k, _)| k == key) {
        pairs.remove(pos);
        true
    } else {
        false
    }
}

fn clear_context_body(val: &mut Value) -> bool {
    let Value::Object(pairs) = val else {
        return false;
    };
    let Some((_, Value::Object(ctx))) = pairs.iter_mut().find(|(k, _)| k == "context") else {
        return false;
    };
    let mut changed = false;
    if let Some((_, Value::String(body))) = ctx.iter_mut().find(|(k, _)| k == "body") {
        if !body.is_empty() {
            body.clear();
            changed = true;
        }
    }
    if changed {
        if let Some((_, slot)) = ctx.iter_mut().find(|(k, _)| k == "truncated") {
            *slot = Value::Bool(true);
        } else {
            ctx.push(("truncated".to_string(), Value::Bool(true)));
        }
    }
    changed
}

fn pop_cost_task(val: &mut Value) -> bool {
    let Value::Object(pairs) = val else {
        return false;
    };
    let Some((_, Value::Object(costs))) = pairs.iter_mut().find(|(k, _)| k == "costs") else {
        return false;
    };
    let popped = match costs.iter_mut().find(|(k, _)| k == "by_task") {
        Some((_, Value::Object(rows))) => rows.pop().is_some(),
        _ => false,
    };
    if popped {
        if let Some((_, slot)) = costs.iter_mut().find(|(k, _)| k == "by_task_omitted") {
            let next = slot.as_u64().unwrap_or(0).saturating_add(1);
            *slot = Value::uint(next);
        }
    }
    popped
}

fn pop_largest_note_array(val: &mut Value) -> bool {
    const NOTE_ARRAYS: &[&str] = &[
        "open_questions",
        "old_questions",
        "recent_decisions",
        "replaced_decisions",
        "dead_ends",
        "recent_findings",
    ];
    let Value::Object(pairs) = val else {
        return false;
    };
    let best = pairs
        .iter()
        .enumerate()
        .filter(|(_, (k, v))| {
            NOTE_ARRAYS.contains(&k.as_str()) && v.as_array().is_some_and(|a| !a.is_empty())
        })
        .max_by_key(|(_, (_, v))| v.to_json().len())
        .map(|(idx, _)| idx);
    let Some(idx) = best else {
        return false;
    };
    if let Value::Array(items) = &mut pairs[idx].1 {
        items.pop().is_some()
    } else {
        false
    }
}

fn warning_prefix_end(text: &str) -> usize {
    if !text.contains("## Store warnings\n") {
        return 0;
    }
    text.find("\n## Current state\n").unwrap_or(0)
}

fn fit_brief_text(reply: &mut Value, full_text: &str, cap: usize) -> bool {
    set_obj_key(reply, "text", Value::String(String::new()));
    if reply.to_json().len() > cap {
        return false;
    }
    let mut lo = 0usize;
    let mut hi = full_text.len();
    let mut best = String::new();
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let opts = crate::compact_out::CompactOpts {
            verbose: false,
            max_bytes: Some(mid),
        };
        let candidate = if mid == full_text.len() {
            full_text.to_string()
        } else {
            crate::compact_out::shape_text(full_text, opts, mid).text
        };
        set_obj_key(reply, "text", Value::String(candidate.clone()));
        if reply.to_json().len() <= cap {
            best = candidate;
            if mid == full_text.len() {
                break;
            }
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    set_obj_key(reply, "text", Value::String(best));
    true
}

fn clip_diagnostic_strings(reply: &mut Value, max_chars: usize) -> bool {
    let Value::Object(pairs) = reply else {
        return false;
    };
    let mut changed = false;
    for (k, v) in pairs.iter_mut() {
        match (k.as_str(), v) {
            ("warnings" | "store_integrity_errors", Value::Array(items)) => {
                for item in items.iter_mut() {
                    if let Value::String(s) = item {
                        let clipped = crate::fsx::clip(s, max_chars);
                        if clipped.len() < s.len() {
                            *s = clipped;
                            changed = true;
                        }
                    }
                }
            }
            ("board_error" | "ledger_error", Value::String(s)) => {
                let clipped = crate::fsx::clip(s, max_chars);
                if clipped.len() < s.len() {
                    *s = clipped;
                    changed = true;
                }
            }
            _ => {}
        }
    }
    changed
}

/// Everything the text is composed from, read once.
struct Parts<'a> {
    agent: &'a str,
    view: &'a View<'a>,
    board: Option<&'a Result<(crate::board::Board, usize), String>>,
    totals: &'a Totals,
    tasks: &'a [(String, Totals)],
    entry_count: usize,
    ledger_on: bool,
    ledger_error: Option<&'a str>,
    spend_watch: &'a [String],
    warnings: &'a [String],
    swept: &'a crate::expire::Swept,
    now: i64,
    settings: Settings,
}

/// What the state section shows.
enum State<'a> {
    None,
    Shown(&'a Note),
    /// Older than `LIBELLUS_STATE_DAYS`: named, not shown.
    Dropped(&'a Note),
    /// Retired by a later note (`supersedes`): named, not shown.
    Retired(&'a Note),
}

/// The notes sorted into what the brief shows, newest first, with the
/// likeness and staleness worked out once.
struct View<'a> {
    notes: &'a [Note],
    /// Fresh open questions, grouped by likeness: the newest of a group first.
    open: Vec<Vec<&'a Note>>,
    /// Every open question, fresh and old.
    open_total: usize,
    fresh_total: usize,
    /// Open questions not asked or kept for `LIBELLUS_QUESTION_DAYS`,
    /// longest waiting first.
    old_open: Vec<&'a Note>,
    decisions: Vec<&'a Note>,
    replaced: Vec<&'a Note>,
    dead_ends: Vec<&'a Note>,
    findings: Vec<&'a Note>,
    state: State<'a>,
    /// The newest decision, when the shown state note is a day or more older.
    state_behind: Option<&'a Note>,
    /// Notes the agent wrote after the shown state note.
    later: usize,
    /// (open question, the newer decision that looks like its answer).
    answered: Vec<(&'a Note, &'a Note)>,
    now: i64,
}

impl<'a> View<'a> {
    fn new(notes: &'a [Note], now: i64, settings: Settings) -> View<'a> {
        let pick = |pred: &dyn Fn(&Note) -> bool| -> Vec<&'a Note> {
            notes.iter().rev().filter(|n| pred(n)).collect()
        };
        let open = pick(&|n| n.kind == "question" && n.status == "open");
        let decisions = pick(&|n| n.kind == "decision" && !n.superseded);
        let open_total = open.len();
        let question_limit = settings.question_days as i64 * age::DAY;
        let (mut old_open, open): (Vec<&Note>, Vec<&Note>) = open
            .into_iter()
            .partition(|n| age::secs_since(asked(n), now).is_some_and(|s| s > question_limit));
        old_open.reverse();
        old_open.sort_by_key(|n| crate::fsx::epoch_of(asked(n)).unwrap_or(i64::MIN));
        let fresh_total = open.len();
        let at = notes.iter().rposition(Note::is_state);
        let mut state = match at.map(|i| &notes[i]) {
            Some(n) if n.superseded => State::Retired(n),
            Some(n) => State::Shown(n),
            None => State::None,
        };
        // Later than the state means written by a later call. A call stamps
        // all its notes alike and a stamp is a whole second, so a note with
        // the state's own stamp may be from the same call: it is not counted.
        let later = at.map_or(0, |i| {
            let stamp = &notes[i].created;
            notes[i + 1..]
                .iter()
                .filter(|n| !n.superseded && n.created != *stamp)
                .count()
        });
        let mut state_behind = None;
        if let State::Shown(n) = state {
            let limit = settings.state_days as i64 * age::DAY;
            if age::secs_since(&n.created, now).is_some_and(|s| s > limit) {
                state = State::Dropped(n);
            } else if let Some(d) = decisions.first() {
                let gap = crate::fsx::epoch_of(&d.created)
                    .zip(crate::fsx::epoch_of(&n.created))
                    .map(|(d, c)| d - c);
                if gap.is_some_and(|g| g >= age::DAY) {
                    state_behind = Some(*d);
                }
            }
        }
        let all_open = pick(&|n| n.kind == "question" && n.status == "open");
        let answered = looks_answered(notes, &all_open, &decisions);
        View {
            notes,
            open: fold(open),
            open_total,
            fresh_total,
            old_open,
            replaced: pick(&|n| n.kind == "decision" && n.superseded),
            dead_ends: pick(&|n| n.kind == "dead-end" && !n.superseded),
            findings: pick(&|n| n.kind == "finding" && !n.superseded),
            decisions,
            state,
            state_behind,
            later,
            answered,
            now,
        }
    }

    /// The first `max` groups of open questions and the open total.
    fn open_page(&self, max: usize) -> (&[Vec<&'a Note>], usize) {
        (&self.open[..self.open.len().min(max)], self.open_total)
    }

    fn age(&self, n: &Note) -> String {
        age::of(&n.created, self.now)
    }

    fn drifted(&self) -> Vec<&str> {
        self.notes
            .iter()
            .filter(|n| n.drifted)
            .map(|n| n.id.as_str())
            .collect()
    }

    fn context_json(&self, compact_mode: bool) -> Value {
        let State::Shown(note) = self.state else {
            return Value::Null;
        };
        let mut value = note_json(note);
        let char_cap = if compact_mode {
            COMPACT_CONTEXT_BODY_CHARS
        } else {
            STATE_CHARS
        };
        let head = crate::text::head(&note.body, char_cap);
        let mut body = crate::text::one_line(&head.kept);
        let mut cut = head.left > 0;
        if compact_mode && body.len() > COMPACT_CONTEXT_BODY_BYTES {
            let end = crate::velum::compact::floor_char_boundary(&body, COMPACT_CONTEXT_BODY_BYTES);
            body.truncate(end);
            cut = true;
        }
        if let Value::Object(pairs) = &mut value {
            pairs.push(("body".to_string(), Value::String(body)));
            if cut {
                pairs.push(("truncated".to_string(), Value::Bool(true)));
            }
            if let Some(d) = self.state_behind {
                pairs.push(("older_than_decision".to_string(), Value::str(&d.id)));
            }
            if self.later > 0 {
                pairs.push(("later_notes".to_string(), Value::uint(self.later as u64)));
            }
        }
        value
    }
}

fn asked(n: &Note) -> &str {
    n.asked()
}

/// Group open questions (newest first) by likeness: each joins the first
/// newer group whose newest question it looks like. Only the newest
/// `MAX_COMPARED` are compared.
fn fold(open: Vec<&Note>) -> Vec<Vec<&Note>> {
    let mut groups: Vec<Vec<&Note>> = Vec::new();
    let mut heads: Vec<Vec<String>> = Vec::new();
    for (i, n) in open.into_iter().enumerate() {
        if i >= MAX_COMPARED {
            groups.push(vec![n]);
            continue;
        }
        let words = similar::words(&n.summary);
        match heads.iter().position(|h| similar::same_question(h, &words)) {
            Some(g) => groups[g].push(n),
            None => {
                groups.push(vec![n]);
                heads.push(words);
            }
        }
    }
    groups
}

/// Each open question (newest first) that a newer current decision looks
/// like it answers, with the newest such decision. A decision that names
/// the question's id (or its `libellus:` ref) in its body or evidence
/// counts too.
fn looks_answered<'a>(
    notes: &'a [Note],
    open: &[&'a Note],
    decisions: &[&'a Note],
) -> Vec<(&'a Note, &'a Note)> {
    // Every note here is an element of `notes` (oldest first), so its place
    // is its offset in the slice: newer is larger.
    let base = notes.as_ptr() as usize;
    let size = std::mem::size_of::<Note>().max(1);
    let place = |n: &Note| (n as *const Note as usize - base) / size;
    let decisions: Vec<(&Note, Vec<String>, usize)> = decisions
        .iter()
        .take(MAX_ANSWERS)
        .map(|d| (*d, similar::words(&d.summary), place(d)))
        .collect();
    let mut out = Vec::new();
    for q in open.iter().take(MAX_COMPARED) {
        let words = similar::words(&q.summary);
        let at = place(q);
        let reference = note::note_ref(&q.agent, &q.id);
        let hit = decisions.iter().find(|(d, dw, dat)| {
            *dat > at
                && (similar::answers(&words, dw)
                    || similar::names_id(&d.body, &q.id)
                    || d.body.contains(&reference)
                    || d.evidence.contains(&reference))
        });
        if let Some((d, _, _)) = hit {
            out.push((*q, *d));
        }
    }
    out
}

/// The outcome the ready resolve call writes.
fn answered_outcome(d: &Note) -> String {
    let full = format!("Answered by decision {}", d.id);
    if full.chars().count() <= note::MAX_SUMMARY {
        full
    } else {
        "Answered by a newer decision".to_string()
    }
}

/// The composed text: the body, then the `Next:` line kept apart so a cut
/// never takes it.
struct Composed {
    text: String,
    next: String,
    truncated: bool,
    board_value: Option<Value>,
}

impl Composed {
    fn len(&self) -> usize {
        self.text.len() + self.next.len()
    }
}

fn compose(p: &Parts, max: usize, shrunk: bool) -> Composed {
    let v = p.view;
    let mut truncated = false;
    let board_err = match p.board {
        Some(Err(e)) => Some(e.as_str()),
        _ => None,
    };
    let has_store_warnings =
        !p.warnings.is_empty() || p.ledger_error.is_some() || board_err.is_some();
    let mut text = format!("# Libellus brief for {}\n\n", p.agent);
    if has_store_warnings {
        text.push_str("## Store warnings\n");
        let covered_by_ledger = |w: &str| {
            p.ledger_error.is_some_and(|err| {
                err == w || err.starts_with(w) || crate::fsx::clip(err, 300) == w
            })
        };
        for warning in p.warnings {
            if !covered_by_ledger(warning) {
                text.push_str(&format!("Warning: {warning}\n"));
            }
        }
        if let Some(err) = p.ledger_error {
            text.push_str(&format!("Warning: Ledger: {err}\n"));
        }
        if let Some(err) = board_err {
            let clipped = crate::fsx::clip(err, 300);
            if !p.warnings.iter().any(|w| *w == clipped || w == err) {
                text.push_str(&format!("Warning: Board: {clipped}\n"));
            }
        }
        text.push('\n');
    }
    if let Some(line) = drifted_line(&v.drifted()) {
        text.push_str(&format!("{line}\n\n"));
    }
    text.push_str("## Current state\n");
    match v.state {
        State::Shown(note) => {
            let overtaken = match v.later {
                0 => String::new(),
                1 => "; 1 later note may overtake it. Write a fresh state: libellus_note --kind context".to_string(),
                n => format!("; {n} later notes may overtake it. Write a fresh state: libellus_note --kind context"),
            };
            text.push_str(&format!(
                "- {}: {} ({}{overtaken})\n",
                note.id,
                note.summary,
                v.age(note)
            ));
            if !note.body.trim().is_empty() {
                let head = crate::text::head(&note.body, STATE_CHARS);
                if !head.kept.is_empty() {
                    text.push_str(&format!("  {}\n", crate::text::one_line(&head.kept)));
                }
                if head.left > 0 {
                    text.push_str(&format!(
                        "  {} more characters of this note: libellus_get --id {}\n",
                        head.left, note.id
                    ));
                }
            }
        }
        State::Dropped(note) => {
            text.push_str(&format!(
                "- none shown: the newest state note, {}, is {} old, over {}d (LIBELLUS_STATE_DAYS). Read it with libellus_get --id {}; write a fresh one with libellus_note --kind context.\n",
                note.id,
                v.age(note),
                p.settings.state_days,
                note.id
            ));
        }
        State::Retired(note) => {
            text.push_str(&format!(
                "- none current: the last state note, {}, was retired by a later note ({} old). Read it with libellus_get --id {}; write a fresh state with libellus_note --kind context.\n",
                note.id,
                v.age(note),
                note.id
            ));
        }
        State::None => {
            text.push_str("- none. Write the latest state with libellus_note --kind context.\n");
        }
    }
    text.push('\n');
    let mut board_value = None;
    let mut board_open_mine = 0;
    match p.board {
        Some(Ok((live, archived))) => {
            let sec = crate::board_view::section(live, *archived, p.agent, max, p.now, p.settings);
            text.push_str(&sec.text);
            text.push('\n');
            truncated |= sec.truncated;
            board_open_mine = sec.open_mine;
            board_value = Some(sec.value);
        }
        Some(Err(e)) => text.push_str(&format!("## Board\n- cannot read the board: {e}\n\n")),
        None => {}
    }
    if !p.swept.is_empty() {
        text.push_str(&expired_section(p.swept, v.notes, p.settings, p.now));
        text.push('\n');
    }

    let (groups, open_total) = v.open_page(max);
    let fresh_total = v.fresh_total;
    let old_total = v.old_open.len();
    let days = p.settings.question_days;
    let covered: usize = groups.iter().map(Vec::len).sum();
    if open_total > 0 {
        let count = if old_total == 0 {
            format!("{fresh_total}")
        } else {
            format!("{fresh_total} fresh, {old_total} over {days}d")
        };
        if covered < fresh_total {
            truncated = true;
            text.push_str(&format!("## Open questions ({count}, showing {covered})\n"));
        } else {
            text.push_str(&format!("## Open questions ({count})\n"));
        }
    }
    for group in groups {
        let head = group[0];
        let mut line = format!(
            "- {}: {}{} ({})",
            head.id,
            head.summary,
            lane_tag(head),
            v.age(head)
        );
        if group.len() > 1 {
            let ids: Vec<&str> = group[1..]
                .iter()
                .take(FOLD_IDS)
                .map(|n| n.id.as_str())
                .collect();
            let more = group.len() - 1 - ids.len();
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            line.push_str(&format!(
                " [+{} similar: {}{more}]",
                group.len() - 1,
                ids.join(", ")
            ));
        }
        text.push_str(&line);
        text.push('\n');
    }
    if covered < fresh_total {
        text.push_str(&format!(
            "Showing the newest {covered} of {fresh_total}. {} older questions omitted.\n",
            fresh_total - covered
        ));
    }
    if old_total > 0 {
        let shown: Vec<&Note> = v.old_open.iter().take(max).copied().collect();
        text.push_str(&format!(
            "\n## Old questions ({old_total}, not asked for {days}d): answer, drop or keep each\n"
        ));
        for q in &shown {
            let kept = q
                .renewed
                .as_deref()
                .map(|r| format!(", kept {} ago", age::of(r, v.now)))
                .unwrap_or_default();
            text.push_str(&format!(
                "- {}: {}{} ({}{kept})\n",
                q.id,
                q.summary,
                lane_tag(q),
                v.age(q)
            ));
        }
        if old_total > shown.len() {
            truncated = true;
            text.push_str(&format!(
                "Showing the {} longest waiting of {old_total}.\n",
                shown.len()
            ));
        }
        if let Some(q) = shown.first() {
            let id = q.id.as_str();
            text.push_str(&format!(
            "Answer or drop: libellus_resolve items=[{{\"id\":\"{id}\",\"outcome\":\"<the answer, or Dropped: why>\"}}]. Keep (asked again in {days}d): libellus_resolve keep=[\"{id}\"].\n"
        ));
            if let Some(lane) = v.old_open.iter().find_map(|q| q.lane.as_deref()) {
                text.push_str(&format!(
                    "A finished lane closes all its questions: libellus_resolve lane={lane}.\n"
                ));
            }
        }
    }
    let answered_cap = max.min(ANSWERED_LINES);
    if answered_cap > 0 && !v.answered.is_empty() {
        let total = v.answered.len();
        text.push_str(&format!("\n## Looks answered ({total})\n"));
        let shown: Vec<&(&Note, &Note)> = v.answered.iter().take(answered_cap).collect();
        for (q, d) in &shown {
            text.push_str(&format!(
                "- {} ({}): decision {} ({}) {}\n",
                q.id,
                v.age(q),
                d.id,
                v.age(d),
                d.summary
            ));
        }
        let items: Vec<String> = shown
            .iter()
            .map(|(q, d)| {
                Value::obj(vec![
                    ("id", Value::str(&q.id)),
                    ("outcome", Value::String(answered_outcome(d))),
                ])
                .to_json()
            })
            .collect();
        text.push_str(&format!(
            "If right, resolve: libellus_resolve items=[{}]\n",
            items.join(",")
        ));
        if total > shown.len() {
            text.push_str(&format!(
                "Showing {} of {total}; the libellus_brief reply lists more in looks_answered.\n",
                shown.len()
            ));
        }
    }

    // A heading with nothing under it is left out: it reads as "there is
    // something here" and costs a line in every brief.
    let decisions = newest(&v.decisions, max);
    if !decisions.is_empty() {
        text.push_str("\n## Recent decisions\n");
    }
    for note in &decisions {
        text.push_str(&format!(
            "- {}: {} ({})\n",
            note.id,
            note.summary,
            v.age(note)
        ));
    }
    if v.decisions.len() > decisions.len() {
        truncated = true;
        text.push_str(&format!(
            "Showing the newest {} of {} current decisions.\n",
            decisions.len(),
            v.decisions.len()
        ));
    }
    if !v.replaced.is_empty() {
        let replaced = newest(&v.replaced, max);
        text.push_str("\n## Replaced decisions\n");
        for note in &replaced {
            text.push_str(&format!(
                "- {}: {} (replaced, {})\n",
                note.id,
                note.summary,
                v.age(note)
            ));
        }
        if v.replaced.len() > replaced.len() {
            truncated = true;
            text.push_str(&format!(
                "Showing the newest {} of {} replaced decisions.\n",
                replaced.len(),
                v.replaced.len()
            ));
        }
    }
    let dead_ends = newest(&v.dead_ends, max);
    if !dead_ends.is_empty() {
        text.push_str("\n## Dead ends\n");
    }
    for note in &dead_ends {
        let cap = note
            .capsule
            .as_ref()
            .map(|c| format!(" [{} {} -> {}]", c.attempt, c.failure_class, c.next_role))
            .unwrap_or_default();
        text.push_str(&format!(
            "- {}: {}{} ({})\n",
            note.id,
            note.summary,
            cap,
            v.age(note)
        ));
    }
    if v.dead_ends.len() > dead_ends.len() {
        truncated = true;
    }
    let findings = newest(&v.findings, max);
    if !findings.is_empty() {
        text.push_str("\n## Recent findings\n");
        for note in &findings {
            text.push_str(&format!(
                "- {}: {} ({})\n",
                note.id,
                note.summary,
                v.age(note)
            ));
        }
        if v.findings.len() > findings.len() {
            truncated = true;
            text.push_str(&format!(
                "Showing the newest {} of {} findings.\n",
                findings.len(),
                v.findings.len()
            ));
        }
    }
    let entries = if p.entry_count == 1 {
        "entry"
    } else {
        "entries"
    };
    text.push_str(&format!(
        "\n## Costs\n- total: {} in, {} out tokens, {} micro-USD ({} ledger {entries})\n",
        p.totals.tokens_in, p.totals.tokens_out, p.totals.cost_micro_usd, p.entry_count
    ));
    for (task, row) in p.tasks.iter().take(max) {
        text.push_str(&format!(
            "- {task}: {} in, {} out, {} micro-USD\n",
            row.tokens_in, row.tokens_out, row.cost_micro_usd
        ));
    }
    let shown_tasks = p.tasks.len().min(max);
    if p.tasks.len() > shown_tasks {
        truncated = true;
        let rest = if p.ledger_on {
            format!(" The rest are in {}.", crate::tool::seen("libellus_ledger"))
        } else {
            String::new()
        };
        text.push_str(&format!(
            "Showing {shown_tasks} of {} tasks, newest spend first.{rest}\n",
            p.tasks.len()
        ));
    }
    for line in p.spend_watch {
        text.push_str(&format!("\nSpend: {line}\n"));
    }
    if shrunk {
        text.push_str(&format!(
            "\nBrief shortened to {max} items per section to fit {MAX_TEXT} bytes. The rest: libellus_ls, libellus_board.\n"
        ));
    }

    let mut next_bits = Vec::new();
    if board_open_mine > 0 {
        next_bits.push("tick off a task with libellus_plan");
    }
    if open_total > 0 && max > 0 {
        next_bits.push("resolve an open question with libellus_resolve");
    }
    let unshared = decisions
        .iter()
        .chain(dead_ends.iter())
        .any(|n| n.promoted.is_none());
    if unshared {
        next_bits.push("share a note with libellus_promote");
    }
    let next = if next_bits.is_empty() {
        String::new()
    } else {
        format!("\nNext: {}.\n", next_bits.join("; "))
    };
    Composed {
        text,
        next,
        truncated,
        board_value,
    }
}

/// Most items of each kind the expiry announcement names; the count and
/// the call that lists the rest cover the others.
const EXPIRED_SHOWN: usize = 5;

/// The one-time announcement of what expiry closed: a count per kind, the
/// newest few, and the calls that reopen one and list the rest.
fn expired_section(
    sw: &crate::expire::Swept,
    notes: &[Note],
    settings: Settings,
    now: i64,
) -> String {
    let mut t = String::from("## Expired (closed just now, never deleted)\n");
    if !sw.questions.is_empty() {
        let n = sw.questions.len();
        let days = settings.expire_days;
        let what = if n == 1 { "question" } else { "questions" };
        t.push_str(&format!(
            "- {n} open {what} not answered or kept for {days}d closed as \"expired, unanswered\"{}:\n",
            if n > EXPIRED_SHOWN {
                format!("; the newest {EXPIRED_SHOWN}")
            } else {
                String::new()
            }
        ));
        for id in sw.questions.iter().rev().take(EXPIRED_SHOWN) {
            if let Some(q) = notes.iter().find(|q| q.id == *id) {
                t.push_str(&format!(
                    "  - {}: {}{} ({})\n",
                    q.id,
                    q.summary,
                    lane_tag(q),
                    age::of(&q.created, now)
                ));
            }
        }
        let first = sw.questions.last().map(String::as_str).unwrap_or_default();
        t.push_str(&format!(
            "  Reopen one: libellus_resolve keep=[\"{first}\"]. All expired: libellus_ls kind=question expired=true.\n"
        ));
    }
    if !sw.stalled.is_empty() {
        let n = sw.stalled.len();
        let mut newest: Vec<_> = sw.stalled.iter().collect();
        newest.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
        let list: Vec<String> = newest
            .iter()
            .take(EXPIRED_SHOWN)
            .map(|(id, title, owner, at)| format!("{id} @{owner}: {title} ({})", age::of(at, now)))
            .collect();
        let more = if n > EXPIRED_SHOWN {
            format!("; {} more in libellus_board", n - EXPIRED_SHOWN)
        } else {
            String::new()
        };
        t.push_str(&format!(
            "- {n} doing {} with no change for {}d moved to blocked, stalled{}: {}{more}.\n  Still doing? libellus_plan ops=[{{\"set\":{{\"id\":\"{}\",\"status\":\"doing\"}}}}]\n",
            if n == 1 { "task" } else { "tasks" },
            settings.stall_days,
            if n > EXPIRED_SHOWN {
                format!(" (newest {EXPIRED_SHOWN})")
            } else {
                String::new()
            },
            list.join("; "),
            newest[0].0
        ));
    }
    if !sw.archived.is_empty() {
        let n = sw.archived.len();
        let mut newest: Vec<_> = sw.archived.iter().collect();
        newest.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
        let list: Vec<String> = newest
            .iter()
            .take(EXPIRED_SHOWN)
            .map(|(id, folder, title, at)| {
                let folder = if folder == id {
                    String::new()
                } else {
                    format!(", folder {folder}")
                };
                format!("{id}: {title} ({}{folder})", age::of(at, now))
            })
            .collect();
        let more = if n > EXPIRED_SHOWN {
            format!(
                "; {} more in libellus_board include_archived",
                n - EXPIRED_SHOWN
            )
        } else {
            String::new()
        };
        t.push_str(&format!(
            "- {n} open {} with no change for {}d archived{}: {}{more}.\n  Restore: libellus_plan restore={}\n",
            if n == 1 { "project" } else { "projects" },
            settings.archive_days,
            if n > EXPIRED_SHOWN {
                format!(" (newest {EXPIRED_SHOWN})")
            } else {
                String::new()
            },
            list.join("; "),
            newest[0].1
        ));
    }
    t
}

/// The brief reply's `expired` object: every id closed, and the calls.
fn expired_json(sw: &crate::expire::Swept) -> Value {
    let ids = |v: Vec<&str>| Value::Array(v.into_iter().map(Value::str).collect());
    let mut pairs = Vec::new();
    if !sw.questions.is_empty() {
        pairs.push((
            "questions",
            ids(sw.questions.iter().map(String::as_str).collect()),
        ));
        pairs.push(("reopen", Value::str("libellus_resolve keep=[\"<id>\"]")));
    }
    if !sw.stalled.is_empty() {
        pairs.push((
            "stalled",
            ids(sw.stalled.iter().map(|s| s.0.as_str()).collect()),
        ));
    }
    if !sw.archived.is_empty() {
        pairs.push((
            "archived",
            Value::Array(
                sw.archived
                    .iter()
                    .map(|(id, folder, _, _)| {
                        Value::obj(vec![
                            ("project", Value::str(id)),
                            ("folder", Value::str(folder)),
                        ])
                    })
                    .collect(),
            ),
        ));
    }
    Value::obj(pairs)
}

/// Most drifted ids named in the brief's one line.
const DRIFT_IDS: usize = 10;

/// One line naming the notes changed outside Libellus, or none.
fn drifted_line(ids: &[&str]) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let shown = ids[..ids.len().min(DRIFT_IDS)].join(", ");
    let more = if ids.len() > DRIFT_IDS {
        format!(" and {} more", ids.len() - DRIFT_IDS)
    } else {
        String::new()
    };
    Some(format!(
        "Drifted: {shown}{more} changed outside Libellus since its last write."
    ))
}

fn cap_hint(mut err: String, agent: &str) -> String {
    if err.contains("byte cap") && !err.contains("line cap") && !err.contains("--archive") {
        err.push_str(&format!(
            " Archive it: libellus_ledger with archive true (libellus ledger --agent {agent} --archive). The old lines are kept. Notes in this brief are still listed."
        ));
    }
    err
}

/// The first `max` of a newest-first list.
fn newest<'a>(list: &[&'a Note], max: usize) -> Vec<&'a Note> {
    list.iter().take(max).copied().collect()
}

fn notes_json(notes: &[&Note]) -> Value {
    Value::Array(notes.iter().copied().map(note_json).collect())
}

/// Open questions as listed: the newest of each group, with the ids of the
/// questions folded into it under `similar`.
fn groups_json(groups: &[Vec<&Note>]) -> Value {
    Value::Array(
        groups
            .iter()
            .map(|g| {
                let mut v = note_json(g[0]);
                if g.len() > 1 {
                    if let Value::Object(pairs) = &mut v {
                        pairs.push((
                            "similar".to_string(),
                            Value::Array(g[1..].iter().map(|n| Value::str(&n.id)).collect()),
                        ));
                    }
                }
                v
            })
            .collect(),
    )
}

/// ` [lane x]` for a note that has a lane.
fn lane_tag(n: &Note) -> String {
    n.lane
        .as_deref()
        .map(|l| format!(" [lane {l}]"))
        .unwrap_or_default()
}

fn note_json(note: &Note) -> Value {
    let mut pairs = vec![
        ("id", Value::str(&note.id)),
        ("kind", Value::str(&note.kind)),
        ("status", Value::str(&note.status)),
        ("summary", Value::str(&note.summary)),
        ("created", Value::str(&note.created)),
    ];
    if let Some(seq) = note.seq {
        pairs.push(("seq", Value::uint(seq)));
    }
    if note.superseded {
        pairs.push(("superseded", Value::Bool(true)));
    }
    if !note.evidence.is_empty() {
        pairs.push((
            "evidence",
            Value::Array(note.evidence.iter().map(Value::str).collect()),
        ));
    }
    if let Some(promoted) = &note.promoted {
        pairs.push(("promoted", Value::str(promoted)));
    }
    if let Some(lane) = &note.lane {
        pairs.push(("lane", Value::str(lane)));
    }
    if let Some(renewed) = &note.renewed {
        pairs.push(("renewed", Value::str(renewed)));
    }
    if let Some(capsule) = &note.capsule {
        pairs.push(("capsule", capsule.to_value()));
    }
    Value::obj(pairs)
}

/// Cut `text` to at most `max_bytes`, at the end of a whole line.
fn cut_whole_lines(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let at = text[..end].rfind('\n').map_or(0, |i| i + 1);
    text.truncate(at);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-09T12:00:00Z";

    fn now() -> i64 {
        crate::fsx::epoch_of(NOW).unwrap()
    }

    fn n(seq: u64, id: &str, kind: &str, summary: &str, created: &str) -> Note {
        Note {
            id: id.into(),
            kind: kind.into(),
            status: if kind == "question" {
                "open"
            } else {
                "resolved"
            }
            .into(),
            summary: summary.into(),
            agent: "main".into(),
            created: created.into(),
            evidence: Vec::new(),
            tags: Vec::new(),
            promoted: None,
            seq: Some(seq),
            superseded: false,
            lane: None,
            renewed: None,
            expired: None,
            capsule: None,
            body: String::new(),
            stamp: None,
            drifted: false,
            extra: Vec::new(),
        }
    }

    fn text_of(notes: &[Note], settings: Settings, max: usize) -> String {
        let view = View::new(notes, now(), settings);
        let totals = Totals::default();
        let parts = Parts {
            agent: "main",
            view: &view,
            board: None,
            totals: &totals,
            tasks: &[],
            entry_count: 0,
            ledger_on: false,
            ledger_error: None,
            spend_watch: &[],
            warnings: &[],
            swept: &crate::expire::Swept::default(),
            now: now(),
            settings,
        };
        let c = compose(&parts, max, false);
        format!("{}{}", c.text, c.next)
    }

    /// The 1.8 limits: a week for state, no old questions in these tests.
    fn week() -> Settings {
        Settings {
            state_days: 7,
            question_days: 30,
            ..Settings::default()
        }
    }

    #[test]
    fn every_line_has_an_age_and_old_state_is_flagged() {
        let notes = vec![
            n(
                1,
                "where",
                "context",
                "On the retry branch",
                "2026-12-05T12:00:00Z",
            ),
            n(
                2,
                "q1",
                "question",
                "Does PUT retry?",
                "2026-12-06T12:00:00Z",
            ),
            n(
                3,
                "dead",
                "dead-end",
                "Global middleware",
                "2026-12-07T12:00:00Z",
            ),
            n(
                4,
                "f1",
                "finding",
                "POST is retried",
                "2026-12-09T09:00:00Z",
            ),
            n(
                5,
                "use-queue",
                "decision",
                "Use a queue",
                "2026-12-09T11:30:00Z",
            ),
        ];
        let t = text_of(&notes, week(), 5);
        assert!(
            t.contains("- where: On the retry branch (4d; 4 later notes may overtake it. Write a fresh state: libellus_note --kind context)\n"),
            "{t}"
        );
        assert!(!t.contains("older than the newest decision"), "{t}");
        assert!(t.contains("- q1: Does PUT retry? (3d)\n"), "{t}");
        assert!(t.contains("- dead: Global middleware (2d)\n"), "{t}");
        assert!(t.contains("- f1: POST is retried (3h)\n"), "{t}");
        assert!(t.contains("- use-queue: Use a queue (30m)\n"), "{t}");
        // A state as new as the newest decision says nothing more.
        let fresh = vec![
            n(
                1,
                "use-queue",
                "decision",
                "Use a queue",
                "2026-12-09T09:00:00Z",
            ),
            n(
                2,
                "where",
                "context",
                "On the retry branch",
                "2026-12-09T08:00:00Z",
            ),
        ];
        let t = text_of(&fresh, Settings::default(), 5);
        assert!(t.contains("- where: On the retry branch (4h)\n"), "{t}");
        assert!(!t.contains("overtake"), "{t}");
    }

    #[test]
    fn state_past_the_limit_is_left_out_with_one_line() {
        let notes = vec![n(
            1,
            "where",
            "context",
            "On the retry branch",
            "2026-11-29T12:00:00Z",
        )];
        let t = text_of(&notes, Settings::default(), 5);
        assert!(!t.contains("On the retry branch"), "{t}");
        assert!(
            t.contains("- none shown: the newest state note, where, is 10d old, over 3d (LIBELLUS_STATE_DAYS). Read it with libellus_get --id where; write a fresh one with libellus_note --kind context.\n"),
            "{t}"
        );
        let wide = Settings {
            state_days: 14,
            ..Settings::default()
        };
        let t = text_of(&notes, wide, 5);
        assert!(t.contains("- where: On the retry branch (10d)"), "{t}");
    }

    #[test]
    fn the_state_body_is_cut_at_a_sentence_with_the_call_for_the_rest() {
        let mut state = n(1, "where", "context", "State", "2026-12-09T11:00:00Z");
        let sentence = "This sentence is exactly fifty characters long ok. ";
        state.body = sentence.repeat(12);
        let t = text_of(&[state], Settings::default(), 5);
        let line = t.lines().find(|l| l.starts_with("  This")).unwrap();
        assert!(line.ends_with("long ok."), "{line}");
        assert!(line.chars().count() <= STATE_CHARS + 2, "{line}");
        assert!(
            t.contains("  100 more characters of this note: libellus_get --id where\n")
                || t.contains("more characters of this note: libellus_get --id where\n"),
            "{t}"
        );
        assert!(!t.contains("..."), "{t}");
    }

    #[test]
    fn near_duplicate_questions_fold_into_one_line() {
        let notes = vec![
            n(
                1,
                "vigil-a",
                "question",
                "Does Vigil need a review before the next release?",
                "2026-12-05T12:00:00Z",
            ),
            n(
                2,
                "other",
                "question",
                "Should Probatio run on the engine crate?",
                "2026-12-06T12:00:00Z",
            ),
            n(
                3,
                "vigil-b",
                "question",
                "The owner noted Vigil needs review; should it be done before release?",
                "2026-12-08T12:00:00Z",
            ),
        ];
        let t = text_of(&notes, week(), 5);
        assert!(t.contains("## Open questions (3)\n"), "{t}");
        assert!(
            t.contains("- vigil-b: The owner noted Vigil needs review; should it be done before release? (1d) [+1 similar: vigil-a]\n"),
            "{t}"
        );
        assert!(!t.contains("- vigil-a:"), "{t}");
        assert!(
            t.contains("- other: Should Probatio run on the engine crate? (3d)\n"),
            "{t}"
        );
    }

    #[test]
    fn a_question_a_newer_decision_answers_is_offered_not_resolved() {
        let mut by_id = n(
            4,
            "rename",
            "decision",
            "Keep the 1.4.1 retry",
            "2026-12-08T12:00:00Z",
        );
        by_id.body = "Settles q-retry: the retry stays.".into();
        let notes = vec![
            n(
                1,
                "q-vigil",
                "question",
                "Does Vigil need a review before the release?",
                "2026-12-04T12:00:00Z",
            ),
            n(
                2,
                "q-retry",
                "question",
                "Is the rename loop worth keeping?",
                "2026-12-04T12:00:00Z",
            ),
            n(
                3,
                "d-vigil",
                "decision",
                "Vigil gets a review before the 1.2 release",
                "2026-12-08T12:00:00Z",
            ),
            by_id,
            // A decision older than the question answers nothing.
            n(
                5,
                "q-old",
                "question",
                "Use a durable queue for retries?",
                "2026-12-08T13:00:00Z",
            ),
            n(
                0,
                "d-old",
                "decision",
                "Use a durable queue for retries",
                "2026-12-01T12:00:00Z",
            ),
        ];
        let mut sorted = notes.clone();
        sorted.sort_by_key(|n| n.seq);
        let t = text_of(&sorted, week(), 5);
        assert!(t.contains("## Looks answered (2)\n"), "{t}");
        assert!(
            t.contains("- q-retry (5d): decision rename (1d) Keep the 1.4.1 retry\n"),
            "{t}"
        );
        assert!(
            t.contains("- q-vigil (5d): decision d-vigil (1d) Vigil gets a review before the 1.2 release\n"),
            "{t}"
        );
        assert!(
            t.contains(r#"If right, resolve: libellus_resolve items=[{"id":"q-retry","outcome":"Answered by decision rename"},{"id":"q-vigil","outcome":"Answered by decision d-vigil"}]"#),
            "{t}"
        );
        assert!(!t.contains("- q-old ("), "{t}");
        // Still open: the brief only suggests.
        assert!(t.contains("## Open questions (3)"), "{t}");
    }

    #[test]
    fn a_retired_state_is_named_not_shown_and_retired_notes_leave_the_brief() {
        let mut old = n(
            1,
            "where",
            "context",
            "NOT approved. Delete nothing",
            "2026-12-09T08:00:00Z",
        );
        old.superseded = true;
        let mut gone = n(2, "f-old", "finding", "Old finding", "2026-12-09T08:30:00Z");
        gone.superseded = true;
        let notes = vec![
            old,
            gone,
            n(
                3,
                "approved",
                "decision",
                "Deletion approved and done",
                "2026-12-09T09:00:00Z",
            ),
        ];
        let t = text_of(&notes, Settings::default(), 5);
        assert!(!t.contains("Delete nothing"), "{t}");
        assert!(!t.contains("Old finding"), "{t}");
        assert!(
            t.contains("- none current: the last state note, where, was retired by a later note (4h old). Read it with libellus_get --id where; write a fresh state with libellus_note --kind context.\n"),
            "{t}"
        );
    }

    #[test]
    fn old_questions_are_counted_apart_and_put_back_to_their_author() {
        let mut kept = n(
            1,
            "q-kept",
            "question",
            "Is the cache warm?",
            "2026-11-20T12:00:00Z",
        );
        kept.renewed = Some("2026-12-08T12:00:00Z".into());
        let mut laned = n(
            2,
            "q-lane",
            "question",
            "Which port for lane two?",
            "2026-12-01T12:00:00Z",
        );
        laned.lane = Some("lane-2".into());
        let notes = vec![
            kept,
            laned,
            n(
                3,
                "q-old",
                "question",
                "Should the hub keep locks?",
                "2026-12-02T12:00:00Z",
            ),
            n(
                4,
                "q-new",
                "question",
                "Does PUT retry?",
                "2026-12-09T10:00:00Z",
            ),
        ];
        let t = text_of(&notes, Settings::default(), 5);
        assert!(
            t.contains("## Open questions (2 fresh, 2 over 3d)\n"),
            "{t}"
        );
        assert!(t.contains("- q-new: Does PUT retry? (2h)\n"), "{t}");
        assert!(t.contains("- q-kept: Is the cache warm? (19d)\n"), "{t}");
        let old = t
            .split("## Old questions (2, not asked for 3d): answer, drop or keep each\n")
            .nth(1)
            .unwrap_or_else(|| panic!("{t}"));
        assert!(
            old.starts_with("- q-lane: Which port for lane two? [lane lane-2] (8d)\n- q-old: Should the hub keep locks? (7d)\n"),
            "{t}"
        );
        assert!(
            old.contains(r#"Answer or drop: libellus_resolve items=[{"id":"q-lane","outcome":"<the answer, or Dropped: why>"}]. Keep (asked again in 3d): libellus_resolve keep=["q-lane"]."#),
            "{t}"
        );
        assert!(
            old.contains(
                "A finished lane closes all its questions: libellus_resolve lane=lane-2.\n"
            ),
            "{t}"
        );
        // Nothing old: the 1.8 heading.
        let t = text_of(&notes[3..], Settings::default(), 5);
        assert!(t.contains("## Open questions (1)\n"), "{t}");
        assert!(!t.contains("## Old questions"), "{t}");
    }

    #[test]
    fn whole_lines_only() {
        let mut s = String::from("one\ntwo\nthree\n");
        cut_whole_lines(&mut s, 9);
        assert_eq!(s, "one\ntwo\n");
        let mut s = String::from("one\ntwo\n");
        cut_whole_lines(&mut s, 2);
        assert_eq!(s, "");
    }
}
