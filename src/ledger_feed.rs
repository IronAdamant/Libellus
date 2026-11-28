//! `libellus spend --stdin`: the feed. One JSON object per line, all or
//! nothing, idempotent on `key` per agent. Mem-Harness sends the host's
//! token records through here so no agent has to type a figure.

use crate::fsx;
use crate::json::Value;
use crate::ledger::{self, Entry};
use crate::note;
use crate::store::Store;

/// The fields one line may carry. Anything else is refused by name.
pub const KEYS: &[&str] = &[
    "agent",
    "task",
    "step",
    "model",
    "tokens_in",
    "tokens_out",
    "cache_read",
    "cache_write",
    "context",
    "key",
    "at",
    "note",
    "cost_micro_usd",
];

const NUMBERS: &[&str] = &[
    "tokens_in",
    "tokens_out",
    "cost_micro_usd",
    "cache_read",
    "cache_write",
    "context",
];

/// Parse every line of `text` into entries. The first bad line fails the
/// whole call and is named with its line number.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let n = i + 1;
        out.push(
            parse_line(line).map_err(|why| format!("nothing recorded: stdin line {n}: {why}"))?,
        );
    }
    if out.is_empty() {
        return Err("nothing recorded: stdin held no lines. Send one JSON object per line".into());
    }
    Ok(out)
}

fn parse_line(line: &str) -> Result<Entry, String> {
    if line.len() > ledger::MAX_LEDGER_LINE {
        return Err("line is too long".into());
    }
    let v = crate::json::parse(line).map_err(|e| e.to_string())?;
    let Value::Object(pairs) = &v else {
        return Err("not a JSON object".into());
    };
    if let Some((k, _)) = pairs.iter().find(|(k, _)| !KEYS.contains(&k.as_str())) {
        return Err(format!(
            "unknown field \"{}\". Fields: {}",
            fsx::clip(k, 40),
            KEYS.join(", ")
        ));
    }
    let text_of = |k: &str| match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_str()
            .map(|t| Some(t.to_string()))
            .ok_or_else(|| format!("\"{k}\" must be a string")),
    };
    let num_of = |k: &str| match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("\"{k}\" must be a whole number")),
    };
    let agent = text_of("agent")?.ok_or("missing \"agent\"")?;
    let task = text_of("task")?.ok_or("missing \"task\"")?;
    if !fsx::valid_slug(&agent) {
        return Err(format!("agent \"{}\" is not a slug", fsx::clip(&agent, 40)));
    }
    if !fsx::valid_slug(&task) {
        return Err(format!("task \"{}\" is not a slug", fsx::clip(&task, 40)));
    }
    let ts = match text_of("at")? {
        Some(at) if fsx::valid_timestamp(&at) => at,
        Some(at) => {
            return Err(format!(
                "at \"{}\" is not a time like 2026-11-29T06:28:00Z",
                fsx::clip(&at, 40)
            ))
        }
        None => fsx::now_iso(),
    };
    let step = text_of("step")?;
    if let Some(s) = &step {
        if !fsx::valid_slug(s) {
            return Err(format!("step \"{}\" is not a slug", fsx::clip(s, 40)));
        }
    }
    let key = text_of("key")?;
    if let Some(k) = &key {
        if !ledger::valid_key(k) {
            return Err("key must be 1 to 128 visible characters, no quotes or backslash".into());
        }
    }
    let note = text_of("note")?;
    if let Some(t) = &note {
        note::validate_summary(t).map_err(|e| format!("note: {e}"))?;
    }
    let mut given = false;
    for k in NUMBERS {
        given |= num_of(k)?.is_some();
    }
    if !given {
        return Err(format!("give at least one of {}", NUMBERS.join(", ")));
    }
    Ok(Entry {
        ts,
        agent,
        task,
        step,
        model: text_of("model")?,
        tokens_in: num_of("tokens_in")?.unwrap_or(0),
        tokens_out: num_of("tokens_out")?.unwrap_or(0),
        cost_micro_usd: num_of("cost_micro_usd")?.unwrap_or(0),
        note,
        cache_read: num_of("cache_read")?.unwrap_or(0),
        cache_write: num_of("cache_write")?.unwrap_or(0),
        context: num_of("context")?,
        key,
    })
}

/// Record the lines of `text`. One lock per agent, one write per agent.
pub fn spend_stdin(text: &str) -> Result<Value, String> {
    let entries = parse(text)?;
    let (store, created) = Store::open_or_create()?;
    for e in &entries {
        store.agent_dir(&e.agent)?;
    }
    let reply = ledger::append_batch(&store, entries).map(|b| {
        Value::obj(vec![
            ("recorded", Value::uint(b.recorded)),
            ("duplicates", Value::uint(b.duplicates)),
            (
                "agents",
                Value::Object(
                    b.agents
                        .iter()
                        .map(|(a, t)| (a.clone(), t.to_value()))
                        .collect(),
                ),
            ),
        ])
    });
    crate::store::say_created(reply, &store, created)
}
