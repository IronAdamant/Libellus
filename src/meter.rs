//! Meter readings and the projection built from them.
//!
//! The host's usage meter (the weekly limit, say) cannot be read by any
//! tool, so the owner reads it aloud and `libellus reading` records it in
//! `.libellus/readings.jsonl`. The ledger says how many tokens were spent
//! between two readings; together they give percent per token, and so a
//! burn rate that follows how hard the agents are working now. Libellus
//! only does the sums: it never calls a model.

use crate::age;
use crate::fsx;
use crate::json::{self, Value};
use crate::ledger::Entry;
use crate::store::{Locked, Store};

/// Setting: an agent whose context passes this many tokens is flagged.
pub const DEFAULT_CONTEXT_WARN: u64 = 350_000;
/// Setting: the percent line the projection reports first (100 always follows).
pub const DEFAULT_PAUSE_AT: u64 = 80;
/// A context figure older than this is not flagged: that agent has stopped.
pub const CONTEXT_FRESH_SECS: i64 = 12 * 3600;
/// Setting: the brief names an agent to refresh only when its newest ledger
/// entry is within this many hours. An agent that ended hours ago cannot be
/// refreshed, so naming it is stale state shown as an instruction.
pub const DEFAULT_SPEND_HOURS: u64 = 2;
/// Largest readings file read.
const MAX_READINGS_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub context_warn: u64,
    pub pause_at: u64,
    pub spend_hours: u64,
}

impl Settings {
    /// `LIBELLUS_CONTEXT_WARN`, `LIBELLUS_PAUSE_AT` and
    /// `LIBELLUS_SPEND_HOURS`, else the defaults.
    pub fn from_env() -> Settings {
        let num = |var: &str, default: u64| {
            std::env::var(var)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(default)
        };
        Settings {
            context_warn: num("LIBELLUS_CONTEXT_WARN", DEFAULT_CONTEXT_WARN),
            pause_at: num("LIBELLUS_PAUSE_AT", DEFAULT_PAUSE_AT).min(100),
            spend_hours: num("LIBELLUS_SPEND_HOURS", DEFAULT_SPEND_HOURS).min(8760),
        }
    }

    fn lines(&self) -> Vec<u64> {
        if self.pause_at >= 100 {
            vec![100]
        } else {
            vec![self.pause_at, 100]
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub ts: String,
    pub limit: String,
    pub percent: u64,
}

impl Reading {
    fn to_value(&self) -> Value {
        Value::obj(vec![
            ("limit", Value::str(&self.limit)),
            ("percent", Value::uint(self.percent)),
            ("at", Value::str(&self.ts)),
        ])
    }
}

fn readings_path(store: &Store) -> std::path::PathBuf {
    store.dir.join("readings.jsonl")
}

/// A reading into an open store.
pub fn add_in(store: &Store, limit: &str, percent: u64, at: Option<&str>) -> Result<Value, String> {
    if !fsx::valid_slug(limit) {
        return Err(format!(
            "limit \"{}\" is not a name: use lowercase letters, digits and '-' (for example weekly)",
            fsx::clip(limit, 40)
        ));
    }
    if percent > 100 {
        return Err("percent is the meter's figure, 0 to 100".into());
    }
    let ts = match at {
        Some(t) if fsx::valid_timestamp(t) => t.to_string(),
        Some(t) => {
            return Err(format!(
                "at \"{}\" is not a time like 2026-11-29T06:28:00Z",
                fsx::clip(t, 40)
            ))
        }
        None => fsx::now_iso(),
    };
    let reading = Reading {
        ts,
        limit: limit.to_string(),
        percent,
    };
    let _lock = store.lock(Locked::Readings)?;
    let path = readings_path(store);
    fsx::refuse_special(&path)?;
    let mut line = Value::obj(vec![
        ("ts", Value::str(&reading.ts)),
        ("limit", Value::str(&reading.limit)),
        ("percent", Value::uint(percent)),
    ])
    .to_json();
    line.push('\n');
    let len = match fsx::file_kind(&path)? {
        fsx::FileKind::Regular { len } => len,
        _ => 0,
    };
    if len + line.len() as u64 > MAX_READINGS_BYTES {
        return Err(format!(
            "{} is full ({len} bytes). Move it aside and record again",
            path.display()
        ));
    }
    let mut file = fsx::open_append_private(&path)?;
    std::io::Write::write_all(&mut file, line.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("cannot append to {}: {e}", path.display()))?;
    drop(file);
    Ok(Value::obj(vec![
        ("recorded", reading.to_value()),
        (
            "note",
            Value::str("libellus ledger shows the projection once there are two readings"),
        ),
    ]))
}

/// Every reading, oldest first. A damaged line is an error naming it.
pub fn load(store: &Store) -> Result<Vec<Reading>, String> {
    let path = readings_path(store);
    match fsx::file_kind(&path)? {
        fsx::FileKind::Missing => return Ok(Vec::new()),
        fsx::FileKind::Regular { len } if len <= MAX_READINGS_BYTES => {}
        fsx::FileKind::Regular { len } => {
            return Err(format!("{} is {len} bytes, over the cap", path.display()))
        }
        _ => return Err(format!("{} is not a regular file", path.display())),
    }
    let text = fsx::read_strict(&path)?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let bad = |why: &str| format!("corrupt {} line {}: {why}", path.display(), i + 1);
        let v = json::parse(line).map_err(|e| bad(&e.to_string()))?;
        let ts = v
            .get("ts")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("no ts"))?;
        let limit = v
            .get("limit")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("no limit"))?;
        let percent = v
            .get("percent")
            .and_then(Value::as_u64)
            .ok_or_else(|| bad("no percent"))?;
        if !fsx::valid_timestamp(ts) {
            return Err(bad("bad ts"));
        }
        out.push(Reading {
            ts: ts.to_string(),
            limit: limit.to_string(),
            percent,
        });
    }
    out.sort_by(|a, b| a.ts.cmp(&b.ts));
    Ok(out)
}

/// Read every agent's ledger for the meter. A ledger that cannot be read is
/// skipped and named in the second value.
pub fn all_entries(store: &Store) -> (Vec<Entry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    for agent in store.agents().unwrap_or_default() {
        match crate::ledger::read(store, &agent) {
            Ok(r) => entries.extend(r.entries),
            Err(e) => skipped.push(e),
        }
    }
    (entries, skipped)
}

fn fresh(e: &Entry) -> u64 {
    e.tokens_in
        .saturating_add(e.tokens_out)
        .saturating_add(e.cache_write)
}

/// "about 5 h", "about 40 min".
fn span(hours: f64) -> String {
    if hours >= 1.0 {
        format!("about {} h", hours.round() as u64)
    } else {
        format!("about {} min", (hours * 60.0).round().max(1.0) as u64)
    }
}

/// The projection for one limit. `now` is seconds since 1970.
pub struct Projection {
    pub value: Value,
    /// One sentence, for the brief and for people.
    pub summary: String,
    /// True when some stated line is passed or near.
    pub passed: bool,
}

/// Burn rate and the time each line is reached, from the readings of one
/// limit (a reading lower than the one before it starts a new window: the
/// meter reset) and the tokens recorded between them.
pub fn project(
    all: &[Reading],
    limit: Option<&str>,
    entries: &[Entry],
    settings: &Settings,
    now: i64,
) -> Projection {
    let limit_name = match limit {
        Some(l) => l.to_string(),
        None => match all.last() {
            Some(r) => r.limit.clone(),
            None => {
                let summary = "no meter reading yet. Record one: libellus reading --limit weekly --percent <n>".to_string();
                return Projection {
                    value: Value::obj(vec![
                        ("status", Value::str("no_readings")),
                        ("summary", Value::str(&summary)),
                    ]),
                    summary,
                    passed: false,
                };
            }
        },
    };
    let mut window: Vec<&Reading> = Vec::new();
    for r in all.iter().filter(|r| r.limit == limit_name) {
        if window.last().is_some_and(|prev| r.percent < prev.percent) {
            window.clear();
        }
        window.push(r);
    }
    let Some(last) = window.last().copied() else {
        let summary = format!(
            "no reading of {limit_name} yet. Record one: libellus reading --limit {limit_name} --percent <n>"
        );
        return Projection {
            value: Value::obj(vec![
                ("status", Value::str("no_readings")),
                ("limit", Value::str(&limit_name)),
                ("summary", Value::str(&summary)),
            ]),
            summary,
            passed: false,
        };
    };
    let first = window[0];
    let last_t = fsx::epoch_of(&last.ts).unwrap_or(0);
    let first_t = fsx::epoch_of(&first.ts).unwrap_or(0);
    let head = format!("{} {}% at {}", limit_name, last.percent, clock(&last.ts));
    let latest = Value::obj(vec![
        ("percent", Value::uint(last.percent)),
        ("at", Value::str(&last.ts)),
    ]);
    if window.len() < 2 || last_t <= first_t {
        let missing = format!(
            "need a second {limit_name} reading, taken a while after this one, to measure the rate. Record it: libellus reading --limit {limit_name} --percent <n>"
        );
        let summary = format!("{head}; {missing}");
        return Projection {
            value: Value::obj(vec![
                ("status", Value::str("need_readings")),
                ("limit", Value::str(&limit_name)),
                ("latest", latest),
                ("readings", Value::uint(window.len() as u64)),
                ("missing", Value::String(missing)),
                ("summary", Value::str(&summary)),
            ]),
            summary,
            passed: last.percent >= settings.pause_at,
        };
    }
    let dp = (last.percent - first.percent) as f64;
    let hours = (last_t - first_t) as f64 / 3600.0;
    let tokens_between: u64 = entries
        .iter()
        .filter_map(|e| Some((fsx::epoch_of(&e.ts)?, fresh(e))))
        .filter(|(t, _)| *t > first_t && *t <= last_t)
        .fold(0u64, |a, (_, n)| a.saturating_add(n));
    let tokens_since: u64 = entries
        .iter()
        .filter_map(|e| Some((fsx::epoch_of(&e.ts)?, fresh(e))))
        .filter(|(t, _)| *t > last_t && *t <= now)
        .fold(0u64, |a, (_, n)| a.saturating_add(n));
    let since_hours = ((now - last_t).max(0)) as f64 / 3600.0;
    if dp <= 0.0 {
        let summary = format!(
            "{head}; no rise since {}, so no time to the line can be given",
            clock(&first.ts)
        );
        return Projection {
            value: Value::obj(vec![
                ("status", Value::str("flat")),
                ("limit", Value::str(&limit_name)),
                ("latest", latest),
                ("summary", Value::str(&summary)),
            ]),
            summary,
            passed: last.percent >= settings.pause_at,
        };
    }
    let (basis, rate, est_now) = if tokens_between > 0 && tokens_since > 0 && since_hours >= 0.02 {
        let per_token = dp / tokens_between as f64;
        (
            "tokens",
            per_token * tokens_since as f64 / since_hours,
            last.percent as f64 + per_token * tokens_since as f64,
        )
    } else {
        let rate = dp / hours;
        ("time", rate, last.percent as f64 + rate * since_hours)
    };
    let mut lines = Vec::new();
    let mut ahead: Vec<String> = Vec::new();
    let mut passed_text: Vec<String> = Vec::new();
    for line in settings.lines() {
        let l = line as f64;
        if est_now >= l {
            lines.push(Value::obj(vec![
                ("line", Value::uint(line)),
                ("passed", Value::Bool(true)),
            ]));
            passed_text.push(format!("the {line}% line is passed"));
        } else {
            let h = (l - est_now) / rate;
            let at = fsx::iso_of(now + (h * 3600.0) as i64);
            lines.push(Value::obj(vec![
                ("line", Value::uint(line)),
                ("passed", Value::Bool(false)),
                ("hours", Value::Number(format!("{h:.1}"))),
                ("at", Value::String(at)),
            ]));
            ahead.push(format!("{line}% in {}", span(h)));
        }
    }
    let mut summary = head;
    if !ahead.is_empty() {
        summary.push_str(&format!("; at this rate {}", ahead.join(", ")));
    }
    for p in &passed_text {
        summary.push_str(&format!("; {p}"));
    }
    let value = Value::obj(vec![
        ("status", Value::str("ok")),
        ("limit", Value::str(&limit_name)),
        ("latest", latest),
        ("basis", Value::str(basis)),
        ("rate_percent_per_hour", Value::Number(format!("{rate:.2}"))),
        (
            "estimated_percent_now",
            Value::Number(format!("{est_now:.1}")),
        ),
        ("lines", Value::Array(lines)),
        ("summary", Value::str(&summary)),
    ]);
    Projection {
        value,
        summary,
        passed: !passed_text.is_empty(),
    }
}

/// `HH:MM UTC` of a checked timestamp.
fn clock(ts: &str) -> String {
    format!("{} UTC", &ts[11..16])
}

/// Each agent's latest context size, biggest first. `refresh` is true when
/// the figure is fresh (within 12 hours of `now`) and past the warning size.
pub fn contexts(entries: &[Entry], settings: &Settings, now: i64) -> Vec<Value> {
    let mut latest: std::collections::HashMap<&str, &Entry> = std::collections::HashMap::new();
    for e in entries.iter().filter(|e| e.context.is_some()) {
        let slot = latest.entry(e.agent.as_str()).or_insert(e);
        if e.ts >= slot.ts {
            *slot = e;
        }
    }
    let mut rows: Vec<(&str, &Entry)> = latest.into_iter().collect();
    rows.sort_by(|a, b| b.1.context.cmp(&a.1.context).then(a.0.cmp(b.0)));
    rows.into_iter()
        .map(|(agent, e)| {
            let tokens = e.context.unwrap_or(0);
            let recent = fsx::epoch_of(&e.ts).is_some_and(|t| now - t <= CONTEXT_FRESH_SECS);
            Value::obj(vec![
                ("agent", Value::str(agent)),
                ("tokens", Value::uint(tokens)),
                ("at", Value::str(&e.ts)),
                (
                    "refresh",
                    Value::Bool(recent && tokens > settings.context_warn),
                ),
            ])
        })
        .collect()
}

/// The agents past the context warning whose newest ledger entry is within
/// `LIBELLUS_SPEND_HOURS`, each with the age of that entry. `None` when there
/// are none: an agent that ended hours ago cannot be refreshed.
fn refresh_line(entries: &[Entry], settings: &Settings, now: i64) -> Option<String> {
    let limit = settings.spend_hours as i64 * 3600;
    let over: Vec<String> = contexts(entries, settings, now)
        .iter()
        .filter(|c| c.get("refresh").and_then(Value::as_bool) == Some(true))
        .filter_map(|c| {
            let secs = age::secs_since(c.get("at").and_then(Value::as_str)?, now)?;
            (secs <= limit).then(|| {
                format!(
                    "{} {} ({} ago)",
                    c.get("agent").and_then(Value::as_str).unwrap_or(""),
                    c.get("tokens").and_then(Value::as_u64).unwrap_or(0),
                    age::short(secs)
                )
            })
        })
        .collect();
    (!over.is_empty()).then(|| {
        format!(
            "Refresh these agents (context past {}): {}.",
            settings.context_warn,
            over.join(", ")
        )
    })
}

/// The warning lines for the brief: the projection sentence when there is a
/// reading, and the agents that should be refreshed. Empty when quiet.
pub fn brief_lines(store: &Store, settings: &Settings, now: i64) -> Vec<String> {
    let readings = load(store).unwrap_or_default();
    let (entries, _) = all_entries(store);
    let mut out = Vec::new();
    if !readings.is_empty() {
        let p = project(&readings, None, &entries, settings, now);
        out.push(p.summary);
    }
    out.extend(refresh_line(&entries, settings, now));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(ts: &str, p: u64) -> Reading {
        Reading {
            ts: ts.into(),
            limit: "weekly".into(),
            percent: p,
        }
    }

    fn spend(ts: &str, n: u64) -> Entry {
        Entry {
            ts: ts.into(),
            agent: "main".into(),
            task: "t".into(),
            step: None,
            model: None,
            tokens_in: n,
            tokens_out: 0,
            cost_micro_usd: 0,
            note: None,
            cache_read: 0,
            cache_write: 0,
            context: None,
            key: None,
        }
    }

    const S: Settings = Settings {
        context_warn: 350_000,
        pause_at: 80,
        spend_hours: 2,
    };

    #[test]
    fn one_reading_says_what_is_missing() {
        let p = project(&[reading("2026-11-29T06:00:00Z", 70)], None, &[], &S, 0);
        assert_eq!(
            p.value.get("status").and_then(Value::as_str),
            Some("need_readings")
        );
        assert!(p.summary.contains("need a second weekly reading"));
        let none = project(&[], None, &[], &S, 0);
        assert_eq!(
            none.value.get("status").and_then(Value::as_str),
            Some("no_readings")
        );
    }

    #[test]
    fn rate_by_time_and_by_tokens() {
        let r = [
            reading("2026-11-29T00:00:00Z", 60),
            reading("2026-11-29T04:00:00Z", 80),
        ];
        // 5 points an hour. Four hours on, nothing recorded: time basis.
        let now = fsx::epoch_of("2026-11-29T05:00:00Z").unwrap();
        let p = project(&r, None, &[], &S, now);
        assert_eq!(p.value.get("basis").and_then(Value::as_str), Some("time"));
        assert!(
            p.summary.contains("the 80% line is passed"),
            "{}",
            p.summary
        );
        assert!(p.summary.contains("100% in about 3 h"), "{}", p.summary);
        // With tokens: 1,000,000 between the readings, then 1,000,000 in the
        // next hour: the rate is the same 5 points an hour.
        let e = [
            spend("2026-11-29T02:00:00Z", 1_000_000),
            spend("2026-11-29T04:30:00Z", 1_000_000),
        ];
        let p = project(&r, None, &e, &S, now);
        assert_eq!(p.value.get("basis").and_then(Value::as_str), Some("tokens"));
        assert!(
            p.summary.contains("weekly 80% at 04:00 UTC"),
            "{}",
            p.summary
        );
        // A burst of work: twice the tokens in the hour, twice the rate.
        let busy = [
            spend("2026-11-29T02:00:00Z", 1_000_000),
            spend("2026-11-29T04:30:00Z", 2_000_000),
        ];
        let q = project(&r, None, &busy, &S, now);
        let rate = |p: &Projection| match p.value.get("rate_percent_per_hour") {
            Some(Value::Number(n)) => n.parse::<f64>().unwrap(),
            _ => 0.0,
        };
        assert!((rate(&q) - 2.0 * rate(&p)).abs() < 0.05);
    }

    #[test]
    fn a_drop_starts_a_new_window() {
        let r = [
            reading("2026-11-22T00:00:00Z", 90),
            reading("2026-11-29T00:00:00Z", 2),
        ];
        let p = project(&r, None, &[], &S, 0);
        assert_eq!(
            p.value.get("status").and_then(Value::as_str),
            Some("need_readings")
        );
    }

    #[test]
    fn context_is_flagged_only_when_fresh_and_big() {
        let mut big = spend("2026-11-29T06:00:00Z", 1);
        big.context = Some(400_000);
        let mut old = spend("2026-11-20T06:00:00Z", 1);
        old.agent = "sub-1".into();
        old.context = Some(500_000);
        let now = fsx::epoch_of("2026-11-29T07:00:00Z").unwrap();
        let rows = contexts(&[big, old], &S, now);
        assert_eq!(rows[0].get("agent").and_then(Value::as_str), Some("sub-1"));
        assert_eq!(rows[0].get("refresh").and_then(Value::as_bool), Some(false));
        assert_eq!(rows[1].get("refresh").and_then(Value::as_bool), Some(true));
    }

    #[test]
    fn only_recent_agents_are_named_for_a_refresh_with_their_age() {
        let mut live = spend("2026-11-29T06:30:00Z", 1);
        live.agent = "live".into();
        live.context = Some(400_000);
        let mut gone = spend("2026-11-29T01:00:00Z", 1);
        gone.agent = "gone".into();
        gone.context = Some(500_000);
        let now = fsx::epoch_of("2026-11-29T07:00:00Z").unwrap();
        // "gone" ended six hours ago: still in the ledger, not in the line.
        let line = refresh_line(&[live.clone(), gone.clone()], &S, now).unwrap();
        assert_eq!(
            line,
            "Refresh these agents (context past 350000): live 400000 (30m ago)."
        );
        // No recent agent: no line.
        assert_eq!(refresh_line(&[gone.clone()], &S, now), None);
        // The setting moves the window.
        let wide = Settings {
            spend_hours: 8,
            ..S
        };
        let line = refresh_line(&[live, gone], &wide, now).unwrap();
        assert!(line.contains("gone 500000 (6h ago)"), "{line}");
    }
}
