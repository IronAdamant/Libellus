//! Opt-in quality outcome ledger and aggregate KPI report.
//!
//! Outcomes live in `.libellus/outcomes.jsonl` and are strictly opt-in: reads
//! (`libellus ablation`, `libellus_ledger(ablation=true)`) NEVER create the
//! file or the `.libellus/` store. Only explicit writes (`libellus outcome` or
//! `libellus_ledger(outcome=...)`) append to it under `Locked::Outcomes`.
//!
//! Computes 5 aggregate quality KPIs (there are no A/B arms):
//! 1. First-Pass Yield (`gen1_pass_rate`)
//! 2. Clean-Slate Reset Lift (`gen2_pass_rate` on Gen-1 failures)
//! 3. Mechanical Capture Ratio (`mechanical_capture_ratio`)
//! 4. Critic Precision (`critic_precision`, with `< 0.80` alert)
//! 5. `prefill_to_decode_ratio` grouped by `risk_tier` (`R0`/`R1`/`R2`),
//!    cross-referencing `.libellus/agents/*/ledger.jsonl` when per-outcome
//!    token counts are omitted.
//!
//! Also produces a 30-task zero-catch pruning report for playbooks and lenses.

use crate::compact_out::{self, CompactOpts};
use crate::fsx;
use crate::json::{self, Value};
use crate::ledger::Entry;
use crate::root_ctx::RootOpts;
use crate::store::{Locked, Store};
use crate::tool::{Kind, Param};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const RISK_TIERS: &[&str] = &["R0", "R1", "R2"];
pub const CRITIC_PRECISION_THRESHOLD: f64 = 0.80;
pub const PRUNE_WINDOW_TASKS: usize = 30;
pub const MAX_OUTCOMES_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_OUTCOME_LINE: usize = 64 * 1024;

const KEYS: &[&str] = &[
    "ts",
    "task_id",
    "risk_tier",
    "gen1_pass",
    "gen2_pass",
    "rollback_count",
    "seam_reopens",
    "defects_mechanical",
    "defects_critic_confirmed",
    "defects_critic_false_pos",
    "wall_clock_sec",
    "committed_sha",
    "prefill_tokens",
    "decode_tokens",
    "playbooks_used",
    "lenses_used",
    "caught_by",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ts: String,
    pub task_id: String,
    pub risk_tier: String,
    pub gen1_pass: bool,
    pub gen2_pass: bool,
    pub rollback_count: u64,
    pub seam_reopens: u64,
    pub defects_mechanical: u64,
    pub defects_critic_confirmed: u64,
    pub defects_critic_false_pos: u64,
    pub wall_clock_sec: u64,
    pub committed_sha: String,
    pub prefill_tokens: Option<u64>,
    pub decode_tokens: Option<u64>,
    pub playbooks_used: Vec<String>,
    pub lenses_used: Vec<String>,
    pub caught_by: Vec<String>,
}

impl Outcome {
    /// Redact secrets in every user-controlled string field before persisting.
    fn redact(&mut self) -> Result<(), String> {
        self.task_id = crate::privacy_guard::redact_slug_safe(&self.task_id, "task_id")?;
        for (field, list) in [
            ("playbooks_used", &mut self.playbooks_used),
            ("lenses_used", &mut self.lenses_used),
            ("caught_by", &mut self.caught_by),
        ] {
            let mut cleaned = Vec::with_capacity(list.len());
            for item in list.iter() {
                let red = crate::privacy_guard::redact_text(item, field)?;
                if !cleaned.contains(&red) {
                    cleaned.push(red);
                }
            }
            *list = cleaned;
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if !fsx::valid_timestamp(&self.ts) {
            return Err(format!(
                "ts \"{}\" is not YYYY-MM-DDTHH:MM:SSZ",
                fsx::clip(&self.ts, 40)
            ));
        }
        if !valid_task_id(&self.task_id) {
            return Err(format!(
                "invalid task_id \"{}\": use 1..=128 ASCII letters, digits, '.', '_', '-' or '/'",
                fsx::clip(&self.task_id, 60)
            ));
        }
        if !RISK_TIERS.contains(&self.risk_tier.as_str()) {
            return Err(format!(
                "risk_tier \"{}\" must be one of: {}",
                fsx::clip(&self.risk_tier, 20),
                RISK_TIERS.join(", ")
            ));
        }
        if !self.committed_sha.is_empty() && !valid_sha(&self.committed_sha) {
            return Err(format!(
                "committed_sha \"{}\" must be 7 to 40 hex characters (or empty)",
                fsx::clip(&self.committed_sha, 50)
            ));
        }
        for (label, list) in [
            ("playbooks_used", &self.playbooks_used),
            ("lenses_used", &self.lenses_used),
            ("caught_by", &self.caught_by),
        ] {
            for item in list {
                if !valid_label(item) {
                    return Err(format!(
                        "bad {label} entry \"{}\": use 1..=128 single-line non-control characters",
                        fsx::clip(item, 40)
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn to_line(&self) -> String {
        let mut p = vec![
            ("ts", Value::str(&self.ts)),
            ("task_id", Value::str(&self.task_id)),
            ("risk_tier", Value::str(&self.risk_tier)),
            ("gen1_pass", Value::Bool(self.gen1_pass)),
            ("gen2_pass", Value::Bool(self.gen2_pass)),
            ("rollback_count", Value::uint(self.rollback_count)),
            ("seam_reopens", Value::uint(self.seam_reopens)),
            ("defects_mechanical", Value::uint(self.defects_mechanical)),
            (
                "defects_critic_confirmed",
                Value::uint(self.defects_critic_confirmed),
            ),
            (
                "defects_critic_false_pos",
                Value::uint(self.defects_critic_false_pos),
            ),
            ("wall_clock_sec", Value::uint(self.wall_clock_sec)),
            ("committed_sha", Value::str(&self.committed_sha)),
        ];
        if let Some(n) = self.prefill_tokens {
            p.push(("prefill_tokens", Value::uint(n)));
        }
        if let Some(n) = self.decode_tokens {
            p.push(("decode_tokens", Value::uint(n)));
        }
        if !self.playbooks_used.is_empty() {
            p.push((
                "playbooks_used",
                Value::Array(self.playbooks_used.iter().map(Value::str).collect()),
            ));
        }
        if !self.lenses_used.is_empty() {
            p.push((
                "lenses_used",
                Value::Array(self.lenses_used.iter().map(Value::str).collect()),
            ));
        }
        if !self.caught_by.is_empty() {
            p.push((
                "caught_by",
                Value::Array(self.caught_by.iter().map(Value::str).collect()),
            ));
        }
        Value::obj(p).to_json()
    }

    pub fn from_line(line: &str) -> Result<Outcome, String> {
        if line.len() > MAX_OUTCOME_LINE {
            return Err(format!("line exceeds {MAX_OUTCOME_LINE} bytes"));
        }
        let v = json::parse(line).map_err(|e| e.to_string())?;
        Outcome::from_value(&v, false)
    }

    fn from_value(v: &Value, default_ts: bool) -> Result<Outcome, String> {
        let Value::Object(pairs) = v else {
            return Err("not a JSON object".into());
        };
        if let Some((k, _)) = pairs.iter().find(|(k, _)| !KEYS.contains(&k.as_str())) {
            return Err(format!("unknown field \"{}\"", fsx::clip(k, 40)));
        }
        let req_str = |k: &str| match v.get(k) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(format!("missing or non-string \"{k}\"")),
        };
        let req_bool = |k: &str| match v.get(k) {
            Some(Value::Bool(b)) => Ok(*b),
            _ => Err(format!("missing or non-boolean \"{k}\"")),
        };
        let opt_bool = |k: &str, def: bool| match v.get(k) {
            None | Some(Value::Null) => Ok(def),
            Some(Value::Bool(b)) => Ok(*b),
            _ => Err(format!("\"{k}\" must be a boolean")),
        };
        let opt_u64 = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(x) => x
                .as_u64()
                .map(Some)
                .ok_or_else(|| format!("\"{k}\" must be a whole number")),
        };
        let opt_str = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            _ => Err(format!("\"{k}\" must be a string")),
        };
        let opt_list = |k: &str| -> Result<Vec<String>, String> {
            match v.get(k) {
                None | Some(Value::Null) => Ok(Vec::new()),
                Some(Value::Array(items)) => {
                    let mut out = Vec::new();
                    for item in items {
                        let Some(s) = item.as_str() else {
                            return Err(format!("\"{k}\" must be an array of strings"));
                        };
                        if !out.iter().any(|x| x == s) {
                            out.push(s.to_string());
                        }
                    }
                    Ok(out)
                }
                _ => Err(format!("\"{k}\" must be an array of strings")),
            }
        };
        let ts = match opt_str("ts")? {
            Some(t) => t,
            None if default_ts => fsx::now_iso(),
            None => return Err("missing \"ts\"".into()),
        };
        let mut out = Outcome {
            ts,
            task_id: req_str("task_id")?,
            risk_tier: req_str("risk_tier")?,
            gen1_pass: req_bool("gen1_pass")?,
            gen2_pass: if default_ts {
                opt_bool("gen2_pass", false)?
            } else {
                req_bool("gen2_pass")?
            },
            rollback_count: opt_u64("rollback_count")?.unwrap_or(0),
            seam_reopens: opt_u64("seam_reopens")?.unwrap_or(0),
            defects_mechanical: opt_u64("defects_mechanical")?.unwrap_or(0),
            defects_critic_confirmed: opt_u64("defects_critic_confirmed")?.unwrap_or(0),
            defects_critic_false_pos: opt_u64("defects_critic_false_pos")?.unwrap_or(0),
            wall_clock_sec: opt_u64("wall_clock_sec")?.unwrap_or(0),
            committed_sha: opt_str("committed_sha")?.unwrap_or_default(),
            prefill_tokens: opt_u64("prefill_tokens")?,
            decode_tokens: opt_u64("decode_tokens")?,
            playbooks_used: opt_list("playbooks_used")?,
            lenses_used: opt_list("lenses_used")?,
            caught_by: opt_list("caught_by")?,
        };
        if default_ts {
            out.redact()?;
        }
        out.validate()?;
        Ok(out)
    }
}

pub fn outcomes_path(store: &Store) -> PathBuf {
    store.dir.join("outcomes.jsonl")
}

/// Read all recorded outcomes. Missing file returns an empty list and creates
/// nothing (`#153`). Corrupt lines fail loudly naming the file and line.
pub fn load(store: &Store) -> Result<Vec<Outcome>, String> {
    load_at(&outcomes_path(store))
}

pub fn load_at(path: &Path) -> Result<Vec<Outcome>, String> {
    match fsx::file_kind(path)? {
        fsx::FileKind::Missing => return Ok(Vec::new()),
        fsx::FileKind::Regular { len } if len <= MAX_OUTCOMES_BYTES => {}
        fsx::FileKind::Regular { len } => {
            return Err(format!(
                "{} is {len} bytes, over the {MAX_OUTCOMES_BYTES} byte cap",
                path.display()
            ));
        }
        fsx::FileKind::Symlink => {
            return Err(format!(
                "{} is a symlink; refusing to follow it",
                path.display()
            ));
        }
        fsx::FileKind::Other => {
            return Err(format!(
                "{} is not a regular file; refusing to open it",
                path.display()
            ));
        }
    }
    let text = fsx::read_strict(path)?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row = Outcome::from_line(line)
            .map_err(|e| format!("corrupt {} line {}: {e}", path.display(), i + 1))?;
        out.push(row);
    }
    Ok(out)
}

/// Append one or more validated outcomes to `.libellus/outcomes.jsonl`.
/// Outcomes are keyed by `task_id`: a task already recorded (or repeated in
/// the same batch) is skipped rather than double-counted. Returns
/// `(recorded, skipped)`.
pub fn append_batch(store: &Store, outcomes: &[Outcome]) -> Result<(u64, u64), String> {
    if outcomes.is_empty() {
        return Err("no outcomes to record".into());
    }
    for o in outcomes {
        o.validate()?;
    }
    let _lock = store.lock(Locked::Outcomes)?;
    let path = outcomes_path(store);
    fsx::refuse_special(&path)?;
    let existing = load_at(&path)?;
    let mut seen: std::collections::HashSet<String> =
        existing.into_iter().map(|o| o.task_id).collect();
    let mut payload = String::new();
    let mut recorded: u64 = 0;
    let mut skipped: u64 = 0;
    for o in outcomes {
        if !seen.insert(o.task_id.clone()) {
            skipped += 1;
            continue;
        }
        let mut line = o.to_line();
        line.push('\n');
        if line.len() > MAX_OUTCOME_LINE {
            return Err(format!(
                "outcome line is {} bytes, over the {MAX_OUTCOME_LINE} byte cap",
                line.len()
            ));
        }
        payload.push_str(&line);
        recorded += 1;
    }
    if recorded == 0 {
        return Ok((0, skipped));
    }
    let prev_len = match fsx::file_kind(&path)? {
        fsx::FileKind::Missing => 0,
        fsx::FileKind::Regular { len } => len,
        _ => return Err(format!("{} is not a regular file", path.display())),
    };
    if prev_len > MAX_OUTCOMES_BYTES || prev_len + payload.len() as u64 > MAX_OUTCOMES_BYTES {
        return Err(format!(
            "not appended: {} would pass the {MAX_OUTCOMES_BYTES} byte cap",
            path.display()
        ));
    }
    let mut file = fsx::open_append_private(&path)?;
    if let Err(e) = file
        .write_all(payload.as_bytes())
        .and_then(|_| file.sync_all())
    {
        let _ = file.set_len(prev_len).and_then(|_| file.sync_all());
        return Err(format!("cannot append to {}: {e}", path.display()));
    }
    Ok((recorded, skipped))
}

/// Record one outcome from a JSON object (MCP `libellus_ledger outcome={...}`).
pub fn record_outcome_value(v: &Value) -> Result<Value, String> {
    record_outcome_value_with(v, &RootOpts::default())
}

/// Record one outcome using per-call `RootOpts`.
pub fn record_outcome_value_with(v: &Value, opts: &RootOpts) -> Result<Value, String> {
    let outcome = Outcome::from_value(v, true)?;
    let (store, created) = Store::open_or_create_with(opts)?;
    let (recorded, skipped) = append_batch(&store, std::slice::from_ref(&outcome))?;
    let mut pairs = vec![
        ("recorded", Value::uint(recorded)),
        ("task_id", Value::str(&outcome.task_id)),
        ("risk_tier", Value::str(&outcome.risk_tier)),
    ];
    if skipped > 0 {
        pairs.push(("skipped", Value::uint(skipped)));
        pairs.push(("already_recorded", Value::Bool(true)));
    }
    crate::store::say_created(Ok(Value::obj(pairs)), &store, created)
}

/// Read-only ablation KPI report from the current working directory.
/// Creates zero files/directories when no store or no `outcomes.jsonl` exists.
pub fn report_from_cwd(risk_tier: Option<&str>) -> Result<Value, String> {
    report_with(&RootOpts::default(), risk_tier)
}

/// Read-only ablation KPI report under per-call `RootOpts`.
pub fn report_with(opts: &RootOpts, risk_tier: Option<&str>) -> Result<Value, String> {
    check_filter_tier(risk_tier)?;
    let Some(store) = Store::find_with(opts)? else {
        return Ok(compute_report(&[], &[], risk_tier));
    };
    report(&store, risk_tier)
}

/// Read-only ablation KPI report for an open store. Never acquires write locks
/// and never creates `outcomes.jsonl`.
pub fn report(store: &Store, risk_tier: Option<&str>) -> Result<Value, String> {
    check_filter_tier(risk_tier)?;
    let outcomes = load(store)?;
    let (entries, warnings) = crate::meter::all_entries(store);
    let mut v = compute_report(&outcomes, &entries, risk_tier);
    if !warnings.is_empty() {
        if let Value::Object(ref mut pairs) = v {
            pairs.push((
                "warnings".to_string(),
                Value::Array(warnings.into_iter().map(Value::String).collect()),
            ));
        }
    }
    Ok(v)
}

#[derive(Default)]
struct TierAgg {
    tasks: u64,
    gen1_passes: u64,
    gen1_failures: u64,
    gen2_passes_after_fail: u64,
    rollbacks: u64,
    seam_reopens: u64,
    defects_mechanical: u64,
    defects_critic_confirmed: u64,
    defects_critic_false_pos: u64,
    wall_clock_sec: u64,
    prefill_tokens: u64,
    decode_tokens: u64,
}

#[derive(Default)]
struct TrackStats {
    tasks_used: usize,
    catches: usize,
    tasks_since_last_catch: usize,
}

/// Pure KPI calculation over outcomes + optional spend ledger entries.
pub fn compute_report(
    outcomes: &[Outcome],
    ledger_entries: &[Entry],
    filter_tier: Option<&str>,
) -> Value {
    let mut ledger_tokens: HashMap<&str, (u64, u64)> = HashMap::new();
    for e in ledger_entries {
        let slot = ledger_tokens.entry(e.task.as_str()).or_insert((0, 0));
        let prefill = e
            .tokens_in
            .saturating_add(e.cache_read)
            .saturating_add(e.cache_write);
        slot.0 = slot.0.saturating_add(prefill);
        slot.1 = slot.1.saturating_add(e.tokens_out);
    }

    let mut total = TierAgg::default();
    let mut by_tier: BTreeMap<&str, TierAgg> = BTreeMap::new();
    for t in RISK_TIERS {
        by_tier.insert(*t, TierAgg::default());
    }
    let mut playbooks: BTreeMap<String, TrackStats> = BTreeMap::new();
    let mut lenses: BTreeMap<String, TrackStats> = BTreeMap::new();
    let mut critic_zero_streak: usize = 0;

    let mut seen_tasks: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for o in outcomes {
        if !seen_tasks.insert(o.task_id.as_str()) {
            continue;
        }
        if filter_tier.is_some_and(|t| o.risk_tier != t) {
            continue;
        }
        let (lt_pre, lt_dec) = ledger_tokens
            .get(o.task_id.as_str())
            .copied()
            .unwrap_or((0, 0));
        let prefill = o.prefill_tokens.unwrap_or(lt_pre);
        let decode = o.decode_tokens.unwrap_or(lt_dec);

        accumulate(&mut total, o, prefill, decode);
        if let Some(slot) = by_tier.get_mut(o.risk_tier.as_str()) {
            accumulate(slot, o, prefill, decode);
        }

        if o.defects_critic_confirmed > 0 {
            critic_zero_streak = 0;
        } else {
            critic_zero_streak += 1;
        }
        let explicit = !o.caught_by.is_empty();
        for pb in &o.playbooks_used {
            let st = playbooks.entry(pb.clone()).or_default();
            st.tasks_used += 1;
            let caught = if explicit {
                o.caught_by.iter().any(|c| c == pb)
            } else {
                o.defects_mechanical > 0 || o.defects_critic_confirmed > 0
            };
            if caught {
                st.catches += 1;
                st.tasks_since_last_catch = 0;
            } else {
                st.tasks_since_last_catch += 1;
            }
        }
        for lens in &o.lenses_used {
            let st = lenses.entry(lens.clone()).or_default();
            st.tasks_used += 1;
            let caught = if explicit {
                o.caught_by.iter().any(|c| c == lens)
            } else {
                o.defects_critic_confirmed > 0
            };
            if caught {
                st.catches += 1;
                st.tasks_since_last_catch = 0;
            } else {
                st.tasks_since_last_catch += 1;
            }
        }
    }

    let gen1_pass_rate = ratio(total.gen1_passes, total.tasks);
    let gen2_pass_rate = ratio(total.gen2_passes_after_fail, total.gen1_failures);
    let overall_pass_rate = ratio(
        total.gen1_passes + total.gen2_passes_after_fail,
        total.tasks,
    );
    let mech_denom = total
        .defects_mechanical
        .saturating_add(total.defects_critic_confirmed);
    let mechanical_capture_ratio = ratio(total.defects_mechanical, mech_denom);
    let critic_denom = total
        .defects_critic_confirmed
        .saturating_add(total.defects_critic_false_pos);
    let critic_precision = ratio(total.defects_critic_confirmed, critic_denom);
    let critic_precision_alert = critic_precision.is_some_and(|p| p < CRITIC_PRECISION_THRESHOLD);
    let prefill_to_decode_ratio = ratio(total.prefill_tokens, total.decode_tokens);

    let mut alerts = Vec::new();
    if let Some(p) = critic_precision.filter(|&p| p < CRITIC_PRECISION_THRESHOLD) {
        alerts.push(format!(
            "critic_precision is {p:.4} (< {CRITIC_PRECISION_THRESHOLD:.2} threshold): prune noisy review rules or tighten disproof filters"
        ));
    }

    let mut prune_candidates = Vec::new();
    for (kind, map) in [("playbook", &playbooks), ("lens", &lenses)] {
        for (name, st) in map {
            if st.tasks_since_last_catch >= PRUNE_WINDOW_TASKS {
                prune_candidates.push(Value::obj(vec![
                    ("kind", Value::str(kind)),
                    ("name", Value::str(name)),
                    ("tasks_used", Value::uint(st.tasks_used as u64)),
                    ("catches", Value::uint(st.catches as u64)),
                    (
                        "tasks_since_last_catch",
                        Value::uint(st.tasks_since_last_catch as u64),
                    ),
                    (
                        "recommendation",
                        Value::String(format!(
                            "prune {kind} \"{name}\": 0 catches across {} consecutive tasks (>= {PRUNE_WINDOW_TASKS})",
                            st.tasks_since_last_catch
                        )),
                    ),
                ]));
            }
        }
    }
    if !prune_candidates.is_empty() {
        alerts.push(format!(
            "{} playbook/lens candidate(s) hit 0 catches over >= {PRUNE_WINDOW_TASKS} tasks; see pruning_report.prune_candidates",
            prune_candidates.len()
        ));
    }

    let tier_obj = Value::Object(
        RISK_TIERS
            .iter()
            .map(|&t| {
                let agg = &by_tier[t];
                (t.to_string(), tier_to_value(agg))
            })
            .collect(),
    );

    let pruning_report = Value::obj(vec![
        ("window_tasks", Value::uint(PRUNE_WINDOW_TASKS as u64)),
        ("total_tasks", Value::uint(total.tasks)),
        (
            "window_reached",
            Value::Bool(total.tasks >= PRUNE_WINDOW_TASKS as u64),
        ),
        (
            "critic_zero_catch_streak",
            Value::uint(critic_zero_streak as u64),
        ),
        ("prune_candidates", Value::Array(prune_candidates)),
        ("playbooks", Value::Array(track_list(&playbooks))),
        ("lenses", Value::Array(track_list(&lenses))),
    ]);

    let mut pairs = vec![
        ("total_tasks", Value::uint(total.tasks)),
        ("gen1_passes", Value::uint(total.gen1_passes)),
        ("gen1_failures", Value::uint(total.gen1_failures)),
        (
            "gen2_passes_after_fail",
            Value::uint(total.gen2_passes_after_fail),
        ),
        ("gen1_pass_rate", opt_num(gen1_pass_rate)),
        ("gen2_pass_rate", opt_num(gen2_pass_rate)),
        ("overall_pass_rate", opt_num(overall_pass_rate)),
        (
            "mechanical_capture_ratio",
            opt_num(mechanical_capture_ratio),
        ),
        ("critic_precision", opt_num(critic_precision)),
        (
            "critic_precision_threshold",
            Value::Number(format!("{CRITIC_PRECISION_THRESHOLD:.2}")),
        ),
        (
            "critic_precision_alert",
            Value::Bool(critic_precision_alert),
        ),
        ("prefill_tokens", Value::uint(total.prefill_tokens)),
        ("decode_tokens", Value::uint(total.decode_tokens)),
        ("prefill_to_decode_ratio", opt_num(prefill_to_decode_ratio)),
        ("rollback_count", Value::uint(total.rollbacks)),
        ("seam_reopens", Value::uint(total.seam_reopens)),
        ("defects_mechanical", Value::uint(total.defects_mechanical)),
        (
            "defects_critic_confirmed",
            Value::uint(total.defects_critic_confirmed),
        ),
        (
            "defects_critic_false_pos",
            Value::uint(total.defects_critic_false_pos),
        ),
        ("wall_clock_sec", Value::uint(total.wall_clock_sec)),
        ("by_risk_tier", tier_obj),
        ("pruning_report", pruning_report),
        (
            "alerts",
            Value::Array(alerts.into_iter().map(Value::String).collect()),
        ),
    ];
    if total.tasks == 0 {
        let why = match filter_tier {
            Some(t) if !outcomes.is_empty() => format!(
                "Read {} outcome(s) from outcomes.jsonl; none matched risk_tier={t}. Run libellus ablation without --risk_tier to see all.",
                seen_tasks.len()
            ),
            _ => "No outcomes recorded in outcomes.jsonl yet. Record one with libellus outcome or libellus_ledger outcome={...}.".into(),
        };
        pairs.push(("why_empty", Value::String(why)));
    }
    Value::obj(pairs)
}

fn accumulate(agg: &mut TierAgg, o: &Outcome, prefill: u64, decode: u64) {
    agg.tasks += 1;
    if o.gen1_pass {
        agg.gen1_passes += 1;
    } else {
        agg.gen1_failures += 1;
        if o.gen2_pass {
            agg.gen2_passes_after_fail += 1;
        }
    }
    agg.rollbacks = agg.rollbacks.saturating_add(o.rollback_count);
    agg.seam_reopens = agg.seam_reopens.saturating_add(o.seam_reopens);
    agg.defects_mechanical = agg.defects_mechanical.saturating_add(o.defects_mechanical);
    agg.defects_critic_confirmed = agg
        .defects_critic_confirmed
        .saturating_add(o.defects_critic_confirmed);
    agg.defects_critic_false_pos = agg
        .defects_critic_false_pos
        .saturating_add(o.defects_critic_false_pos);
    agg.wall_clock_sec = agg.wall_clock_sec.saturating_add(o.wall_clock_sec);
    agg.prefill_tokens = agg.prefill_tokens.saturating_add(prefill);
    agg.decode_tokens = agg.decode_tokens.saturating_add(decode);
}

fn tier_to_value(agg: &TierAgg) -> Value {
    Value::obj(vec![
        ("tasks", Value::uint(agg.tasks)),
        ("gen1_passes", Value::uint(agg.gen1_passes)),
        ("gen1_pass_rate", opt_num(ratio(agg.gen1_passes, agg.tasks))),
        ("gen2_passes", Value::uint(agg.gen2_passes_after_fail)),
        (
            "gen2_pass_rate",
            opt_num(ratio(agg.gen2_passes_after_fail, agg.gen1_failures)),
        ),
        ("rollbacks", Value::uint(agg.rollbacks)),
        ("seam_reopens", Value::uint(agg.seam_reopens)),
        ("defects_mechanical", Value::uint(agg.defects_mechanical)),
        (
            "defects_critic_confirmed",
            Value::uint(agg.defects_critic_confirmed),
        ),
        (
            "defects_critic_false_pos",
            Value::uint(agg.defects_critic_false_pos),
        ),
        ("wall_clock_sec", Value::uint(agg.wall_clock_sec)),
        (
            "avg_wall_clock_sec",
            opt_num(ratio(agg.wall_clock_sec, agg.tasks)),
        ),
        ("prefill_tokens", Value::uint(agg.prefill_tokens)),
        ("decode_tokens", Value::uint(agg.decode_tokens)),
        (
            "prefill_to_decode_ratio",
            opt_num(ratio(agg.prefill_tokens, agg.decode_tokens)),
        ),
    ])
}

fn track_list(map: &BTreeMap<String, TrackStats>) -> Vec<Value> {
    map.iter()
        .map(|(name, st)| {
            Value::obj(vec![
                ("name", Value::str(name)),
                ("tasks_used", Value::uint(st.tasks_used as u64)),
                ("catches", Value::uint(st.catches as u64)),
                (
                    "tasks_since_last_catch",
                    Value::uint(st.tasks_since_last_catch as u64),
                ),
            ])
        })
        .collect()
}

fn ratio(num: u64, den: u64) -> Option<f64> {
    (den > 0).then(|| num as f64 / den as f64)
}

fn opt_num(v: Option<f64>) -> Value {
    match v {
        Some(n) => Value::Number(format!("{n:.4}")),
        None => Value::Null,
    }
}

fn check_filter_tier(risk_tier: Option<&str>) -> Result<(), String> {
    if let Some(t) = risk_tier {
        if !RISK_TIERS.contains(&t) {
            return Err(format!(
                "risk_tier \"{}\" must be one of: {}",
                fsx::clip(t, 20),
                RISK_TIERS.join(", ")
            ));
        }
    }
    Ok(())
}

fn valid_task_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.contains("..")
        && !s.starts_with('/')
        && !s.ends_with('/')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

fn valid_sha(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_label(s: &str) -> bool {
    !s.trim().is_empty()
        && s == s.trim()
        && s.chars().count() <= 128
        && !s.chars().any(char::is_control)
}

const OUTCOME_PARAMS: &[Param] = &[
    Param {
        name: "task_id",
        kind: Kind::Str,
        required: true,
        doc: "",
        choices: &[],
    },
    Param {
        name: "risk_tier",
        kind: Kind::Str,
        required: true,
        doc: "",
        choices: RISK_TIERS,
    },
    Param {
        name: "gen1_pass",
        kind: Kind::Bool,
        required: true,
        doc: "",
        choices: &[],
    },
    Param {
        name: "gen2_pass",
        kind: Kind::Bool,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "rollback_count",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "seam_reopens",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "defects_mechanical",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "defects_critic_confirmed",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "defects_critic_false_pos",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "wall_clock_sec",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "committed_sha",
        kind: Kind::Str,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "prefill_tokens",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "decode_tokens",
        kind: Kind::UInt,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "playbooks_used",
        kind: Kind::StrList,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "lenses_used",
        kind: Kind::StrList,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "caught_by",
        kind: Kind::StrList,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "at",
        kind: Kind::Str,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "project_root",
        kind: Kind::Str,
        required: false,
        doc: "",
        choices: &[],
    },
    Param {
        name: "allow_home_root",
        kind: Kind::Bool,
        required: false,
        doc: "",
        choices: &[],
    },
];

/// CLI `libellus outcome --task_id ...` or `libellus outcome --stdin`.
/// Returns `Err((exit_code, msg))` so flag/usage errors exit 2.
pub fn run_outcome_cli(argv: &[String]) -> Result<Value, (i32, String)> {
    if argv.iter().any(|a| a == "--stdin") {
        let rest: Vec<String> = argv
            .iter()
            .filter(|a| a.as_str() != "--stdin")
            .cloned()
            .collect();
        let root_opts = crate::root_ctx::parse_root_only_flags("outcome --stdin", &rest)
            .map_err(|(_, _)| (2, "outcome --stdin takes no other flag".to_string()))?;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut text)
            .map_err(|e| (1, format!("cannot read stdin: {e}")))?;
        let mut batch = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let v = json::parse(line).map_err(|e| (1, format!("stdin line {}: {e}", i + 1)))?;
            let o = Outcome::from_value(&v, true)
                .map_err(|e| (1, format!("stdin line {}: {e}", i + 1)))?;
            batch.push(o);
        }
        if batch.is_empty() {
            return Err((1, "nothing recorded: stdin held no lines".into()));
        }
        let (store, created) = Store::open_or_create_with(&root_opts).map_err(|e| (1, e))?;
        let (recorded, skipped) = append_batch(&store, &batch).map_err(|e| (1, e))?;
        let mut pairs = vec![("recorded", Value::uint(recorded))];
        if skipped > 0 {
            pairs.push(("skipped", Value::uint(skipped)));
        }
        return crate::store::say_created(Ok(Value::obj(pairs)), &store, created)
            .map_err(|e| (1, e));
    }
    let parsed = crate::cli::parse_flags(OUTCOME_PARAMS, argv).map_err(|e| (2, e))?;
    let s = |k: &str| parsed.get(k).and_then(Value::as_str);
    let b = |k: &str| parsed.get(k).and_then(Value::as_bool);
    let u = |k: &str| parsed.get(k).and_then(Value::as_u64);
    let root_opts = RootOpts {
        project_root: s("project_root").map(str::to_string),
        allow_home_root: b("allow_home_root").unwrap_or(false),
    };
    let list = |k: &str| -> Vec<String> {
        parsed
            .get(k)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut outcome = Outcome {
        ts: s("at").map(String::from).unwrap_or_else(fsx::now_iso),
        task_id: s("task_id")
            .ok_or_else(|| (2, "missing required flag: --task_id".to_string()))?
            .to_string(),
        risk_tier: s("risk_tier")
            .ok_or_else(|| {
                (
                    2,
                    "missing required flag: --risk_tier (R0, R1, or R2)".to_string(),
                )
            })?
            .to_string(),
        gen1_pass: b("gen1_pass").ok_or_else(|| {
            (
                2,
                "missing required flag: --gen1_pass true|false".to_string(),
            )
        })?,
        gen2_pass: b("gen2_pass").unwrap_or(false),
        rollback_count: u("rollback_count").unwrap_or(0),
        seam_reopens: u("seam_reopens").unwrap_or(0),
        defects_mechanical: u("defects_mechanical").unwrap_or(0),
        defects_critic_confirmed: u("defects_critic_confirmed").unwrap_or(0),
        defects_critic_false_pos: u("defects_critic_false_pos").unwrap_or(0),
        wall_clock_sec: u("wall_clock_sec").unwrap_or(0),
        committed_sha: s("committed_sha").unwrap_or_default().to_string(),
        prefill_tokens: u("prefill_tokens"),
        decode_tokens: u("decode_tokens"),
        playbooks_used: list("playbooks_used"),
        lenses_used: list("lenses_used"),
        caught_by: list("caught_by"),
    };
    outcome.redact().map_err(|e| (1, e))?;
    outcome.validate().map_err(|e| (1, e))?;
    let (store, created) = Store::open_or_create_with(&root_opts).map_err(|e| (1, e))?;
    let (recorded, skipped) =
        append_batch(&store, std::slice::from_ref(&outcome)).map_err(|e| (1, e))?;
    let mut pairs = vec![
        ("recorded", Value::uint(recorded)),
        ("task_id", Value::str(&outcome.task_id)),
        ("risk_tier", Value::str(&outcome.risk_tier)),
    ];
    if skipped > 0 {
        pairs.push(("skipped", Value::uint(skipped)));
        pairs.push(("already_recorded", Value::Bool(true)));
    }
    crate::store::say_created(Ok(Value::obj(pairs)), &store, created).map_err(|e| (1, e))
}

/// CLI `libellus ablation [--json] [--risk_tier R0|R1|R2] [--project-root PATH] [--allow-home-root] [--verbose] [--max-bytes N]`.
/// Without `--json`, returns a compact text summary; with `--json`, returns
/// the compact-shaped JSON object (full with `--verbose`).
pub fn run_ablation_cli(argv: &[String]) -> Result<String, (i32, String)> {
    let params = [
        Param {
            name: "json",
            kind: Kind::Bool,
            required: false,
            doc: "",
            choices: &[],
        },
        Param {
            name: "risk_tier",
            kind: Kind::Str,
            required: false,
            doc: "",
            choices: RISK_TIERS,
        },
        Param {
            name: "project_root",
            kind: Kind::Str,
            required: false,
            doc: "",
            choices: &[],
        },
        Param {
            name: "allow_home_root",
            kind: Kind::Bool,
            required: false,
            doc: "",
            choices: &[],
        },
        Param {
            name: "verbose",
            kind: Kind::Bool,
            required: false,
            doc: "",
            choices: &[],
        },
        Param {
            name: "max_bytes",
            kind: Kind::UInt,
            required: false,
            doc: "",
            choices: &[],
        },
    ];
    let parsed = crate::cli::parse_flags(&params, argv).map_err(|e| (2, e))?;
    let as_json = parsed.get("json").and_then(Value::as_bool) == Some(true);
    let tier = parsed.get("risk_tier").and_then(Value::as_str);
    let root_opts = RootOpts {
        project_root: parsed
            .get("project_root")
            .and_then(Value::as_str)
            .map(str::to_string),
        allow_home_root: parsed
            .get("allow_home_root")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let compact = CompactOpts {
        verbose: parsed
            .get("verbose")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        max_bytes: parsed
            .get("max_bytes")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
    };
    let val = report_with(&root_opts, tier).map_err(|e| (1, e))?;
    if as_json {
        let shaped = compact_out::shape_value(val, compact, compact_out::REPORT_MAX_BYTES);
        Ok(format!("{}\n", shaped.to_json()))
    } else {
        let text = format_text(&val);
        let shaped = compact_out::shape_text(&text, compact, compact_out::REPORT_MAX_BYTES);
        let mut out = shaped.text;
        if !out.ends_with('\n') {
            out.push('\n');
        }
        Ok(out)
    }
}

/// Compact human-readable summary of a quality KPI report.
pub fn format_text(v: &Value) -> String {
    let tasks = v.get("total_tasks").and_then(Value::as_u64).unwrap_or(0);
    let mut out = String::new();
    if tasks == 0 {
        let why = v
            .get("why_empty")
            .and_then(Value::as_str)
            .unwrap_or("No outcomes recorded yet.");
        out.push_str(&format!("Quality KPIs: 0 tasks. {why}\n"));
    } else {
        let num = |k: &str| match v.get(k) {
            Some(Value::Number(n)) => n.as_str(),
            _ => "n/a",
        };
        out.push_str(&format!(
            "Quality KPIs ({tasks} tasks): gen1_pass_rate={} gen2_pass_rate={} mechanical_capture={} critic_precision={} prefill_to_decode={}\n",
            num("gen1_pass_rate"),
            num("gen2_pass_rate"),
            num("mechanical_capture_ratio"),
            num("critic_precision"),
            num("prefill_to_decode_ratio"),
        ));
        if let Some(alerts) = v.get("alerts").and_then(Value::as_array) {
            for a in alerts.iter().filter_map(Value::as_str) {
                out.push_str(&format!("alert: {a}\n"));
            }
        }
    }
    if let Some(warnings) = v.get("warnings").and_then(Value::as_array) {
        for w in warnings.iter().filter_map(Value::as_str) {
            out.push_str(&format!("warning: {w}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(task_id: &str, tier: &str, g1: bool, g2: bool) -> Outcome {
        Outcome {
            ts: "2026-12-13T10:00:00Z".into(),
            task_id: task_id.into(),
            risk_tier: tier.into(),
            gen1_pass: g1,
            gen2_pass: g2,
            rollback_count: u64::from(!g1),
            seam_reopens: 0,
            defects_mechanical: 3,
            defects_critic_confirmed: 1,
            defects_critic_false_pos: 1,
            wall_clock_sec: 120,
            committed_sha: "0123456789abcdef".into(),
            prefill_tokens: Some(4000),
            decode_tokens: Some(400),
            playbooks_used: vec!["rust-core".into()],
            lenses_used: vec!["security".into()],
            caught_by: Vec::new(),
        }
    }

    #[test]
    fn kpis_and_low_precision_alert_compute_cleanly() {
        let rows = vec![
            sample("t1", "R1", true, false),
            sample("t2", "R1", false, true),
        ];
        let v = compute_report(&rows, &[], None);
        assert_eq!(v.get("total_tasks").and_then(Value::as_u64), Some(2));
        assert_eq!(
            v.get("gen1_pass_rate"),
            Some(&Value::Number("0.5000".into()))
        );
        assert_eq!(
            v.get("gen2_pass_rate"),
            Some(&Value::Number("1.0000".into()))
        );
        assert_eq!(
            v.get("mechanical_capture_ratio"),
            Some(&Value::Number("0.7500".into()))
        );
        // 2 confirmed / (2 confirmed + 2 false_pos) = 0.5000 < 0.80 -> alert!
        assert_eq!(
            v.get("critic_precision"),
            Some(&Value::Number("0.5000".into()))
        );
        assert_eq!(
            v.get("critic_precision_alert").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            v.get("prefill_to_decode_ratio"),
            Some(&Value::Number("10.0000".into()))
        );
    }

    #[test]
    fn thirty_task_zero_catch_flags_pruning_candidate() {
        let mut rows = Vec::new();
        for i in 0..30 {
            let mut o = sample(&format!("t-{i}"), "R0", true, false);
            o.defects_mechanical = 0;
            o.defects_critic_confirmed = 0;
            o.defects_critic_false_pos = 0;
            o.playbooks_used = vec!["stale-playbook".into()];
            o.lenses_used = vec!["stale-lens".into()];
            rows.push(o);
        }
        let v = compute_report(&rows, &[], None);
        let pr = v.get("pruning_report").unwrap();
        assert_eq!(
            pr.get("window_reached").and_then(Value::as_bool),
            Some(true)
        );
        let cands = pr
            .get("prune_candidates")
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(cands.len(), 2);
    }
}
