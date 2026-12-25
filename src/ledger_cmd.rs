//! Spend and ledger commands. Split out of `tools` so that file stays small.

use crate::compact_out;
use crate::fsx;
use crate::json::Value;
use crate::ledger::{self, Entry};
use crate::note;
use crate::root_ctx::RootOpts;
use crate::store::{Locked, Store};
use crate::tool::Args;

pub fn spend(a: &Args) -> Result<Value, String> {
    let (store, created) = Store::open_or_create_with(&a.root_opts())?;
    let reply = spend_in(&store, a);
    crate::store::say_created(reply, &store, created)
}

fn spend_in(store: &Store, a: &Args) -> Result<Value, String> {
    if a.has("limit") || a.has("percent") {
        let others = [
            "task",
            "step",
            "model",
            "tokens_in",
            "tokens_out",
            "cache_read",
            "cache_write",
            "context",
            "key",
            "cost_micro_usd",
            "note",
        ];
        if let Some(extra) = others.iter().find(|k| a.has(k)) {
            return Err(format!(
                "a meter reading takes limit, percent and at; drop {extra}, or drop limit and percent to record spend"
            ));
        }
        return reading_in(store, a);
    }
    if !a.has("task") {
        return Err(
            "missing required argument: task (or limit and percent for a meter reading)".into(),
        );
    }
    let agent = a.str("agent").unwrap_or_default().to_string();
    let task = a.str("task").unwrap_or_default();
    if !fsx::valid_slug(task) {
        return Err(format!(
            "invalid task \"{}\": use a slug",
            fsx::clip(task, 40)
        ));
    }
    let step = a.str("step");
    if let Some(s) = step {
        if !fsx::valid_slug(s) {
            return Err(format!("invalid step \"{}\": use a slug", fsx::clip(s, 40)));
        }
    }
    let note_red = match a.str("note") {
        Some(n) => {
            let red = crate::privacy_guard::redact_text(n, "note")?;
            note::validate_summary(&red).map_err(|e| format!("note: {e}"))?;
            Some(red)
        }
        None => None,
    };
    let (ti, to, c) = (
        a.uint("tokens_in"),
        a.uint("tokens_out"),
        a.uint("cost_micro_usd"),
    );
    if ti.is_none()
        && to.is_none()
        && c.is_none()
        && !a.has("cache_read")
        && !a.has("cache_write")
        && !a.has("context")
    {
        return Err("give at least one of tokens_in, tokens_out, cost_micro_usd, cache_read, cache_write, context".into());
    }
    let ts = match a.str("at") {
        Some(at) if fsx::valid_timestamp(at) => at.to_string(),
        Some(at) => {
            return Err(format!(
                "at \"{}\" is not a time like 2026-11-29T06:28:00Z",
                fsx::clip(at, 40)
            ))
        }
        None => fsx::now_iso(),
    };
    let key_red = match a.str("key") {
        Some(k) => {
            if !ledger::valid_key(k) {
                return Err(
                    "key must be 1 to 128 visible characters, no quotes or backslash".into(),
                );
            }
            let red = crate::privacy_guard::redact_text(k, "key")?;
            if !ledger::valid_key(&red) {
                return Err(
                    "key must be 1 to 128 visible characters, no quotes or backslash".into(),
                );
            }
            Some(red)
        }
        None => None,
    };
    let model_red = match a.str("model") {
        Some(m) => Some(crate::privacy_guard::redact_text(m, "model")?),
        None => None,
    };
    let entry = Entry {
        cache_read: a.uint("cache_read").unwrap_or(0),
        cache_write: a.uint("cache_write").unwrap_or(0),
        context: a.uint("context"),
        key: key_red,
        ts,
        agent: agent.clone(),
        task: task.to_string(),
        step: step.map(String::from),
        model: model_red,
        tokens_in: ti.unwrap_or(0),
        tokens_out: to.unwrap_or(0),
        cost_micro_usd: c.unwrap_or(0),
        note: note_red,
    };
    let recorded = ledger::append(store, &entry)?;
    let mut pairs = vec![
        ("recorded", Value::Bool(!recorded.duplicate)),
        ("task_total", recorded.task.to_value()),
        ("agent_total", recorded.agent.to_value()),
    ];
    if recorded.duplicate {
        pairs.push(("duplicate", Value::Bool(true)));
    }
    Ok(Value::obj(pairs))
}

/// Move the ledger aside into `archive/` and start a fresh one. The old bytes
/// are kept. Totals after this call are for the new file only.
/// `libellus reading`: what the owner read from the host's meter.
pub fn reading_in(store: &Store, a: &Args) -> Result<Value, String> {
    let limit = a
        .str("limit")
        .ok_or("missing required argument: limit (weekly, for example)")?;
    let percent = a
        .uint("percent")
        .ok_or("missing required argument: percent")?;
    crate::meter::add_in(store, limit, percent, a.str("at"))
}

pub fn archive(agent: &str) -> Result<Value, String> {
    archive_with(agent, &RootOpts::default())
}

pub fn archive_with(agent: &str, opts: &RootOpts) -> Result<Value, String> {
    let store = Store::open_with(opts)?;
    let path = store.ledger_path(agent)?;
    if let Some(dir) = path.parent() {
        fsx::make_private_dir(dir)?;
    }
    let _lock = store.lock(Locked::Ledger(agent))?;
    fsx::refuse_special(&path)?;
    let len = match fsx::file_kind(&path)? {
        fsx::FileKind::Missing => {
            return Err(format!("no ledger to archive for agent \"{agent}\""));
        }
        fsx::FileKind::Regular { len: 0 } => {
            return Err(format!(
                "ledger {} is empty; nothing to archive",
                path.display()
            ));
        }
        fsx::FileKind::Regular { len } => len,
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
    };
    let archive_dir = store.archive_dir(agent)?;
    fsx::make_private_dir(&archive_dir)?;
    let stamp: String = fsx::now_iso()
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'T' || *c == 'Z')
        .collect();
    let mut dest = archive_dir.join(format!("ledger-{stamp}.jsonl"));
    let mut n = 2u32;
    while matches!(
        fsx::file_kind(&dest)?,
        fsx::FileKind::Regular { .. } | fsx::FileKind::Symlink | fsx::FileKind::Other
    ) {
        dest = archive_dir.join(format!("ledger-{stamp}-{n}.jsonl"));
        n += 1;
        if n > 1000 {
            return Err("could not pick an archive name".into());
        }
    }
    fsx::rename(&path, &dest).map_err(|e| {
        format!(
            "cannot archive {} to {}: {e}. The ledger was not changed.",
            path.display(),
            dest.display()
        )
    })?;
    let meta = path.with_file_name("ledger.meta");
    if matches!(fsx::file_kind(&meta)?, fsx::FileKind::Regular { .. }) {
        let meta_dest = dest.with_extension("meta");
        let _ = fsx::rename(&meta, &meta_dest);
    }
    Ok(Value::obj(vec![
        ("agent", Value::str(agent)),
        ("archived", Value::String(dest.display().to_string())),
        ("bytes", Value::uint(len)),
    ]))
}

pub fn report(a: &Args) -> Result<Value, String> {
    let Some(store) = Store::find_with(&a.root_opts())? else {
        let mut pairs = match ledger::Totals::default().to_value() {
            Value::Object(p) => p,
            _ => Vec::new(),
        };
        pairs.push((
            "message".to_string(),
            Value::str("no ledger yet; the first spend creates it"),
        ));
        return Ok(Value::Object(pairs));
    };
    let task = a.str("task");
    let step = a.str("step");
    if let Some(name) = task {
        if !fsx::valid_slug(name) {
            return Err(format!(
                "invalid task \"{}\": use a slug",
                fsx::clip(name, 40)
            ));
        }
    }
    if let Some(name) = step {
        if !fsx::valid_slug(name) {
            return Err(format!(
                "invalid step \"{}\": use a slug",
                fsx::clip(name, 40)
            ));
        }
    }
    let agents = match a.str("agent") {
        Some(name) => {
            store.agent_dir(name)?;
            vec![name.to_string()]
        }
        None => store.agents()?,
    };
    let mut entries = Vec::new();
    // Every agent's lines, whatever the filters: the projection and the
    // context sizes are about the whole project.
    let mut everything: Vec<Entry> = Vec::new();
    // Every problem is kept: a left-out line and an overflow can both apply.
    let mut problems: Vec<String> = Vec::new();
    for name in &agents {
        let summed = ledger::load_report(&store, name)?;
        let mut rows = summed.entries;
        if let Some(warning) = summed.warnings.into_iter().next() {
            problems.push(warning);
        }
        if let Some(line) = summed.overflow_line {
            let path = store.ledger_path(name)?;
            problems.push(format!(
                "{}. Totals stop before that line.",
                ledger::overflow_text(&path, line)
            ));
        }
        everything.extend(rows.iter().cloned());
        if let Some(task) = task {
            rows.retain(|e| e.task == task);
        }
        if let Some(step) = step {
            rows.retain(|e| e.step.as_deref() == Some(step));
        }
        entries.extend(rows);
    }
    let (totals, combined) = ledger::sum_prefix(&entries);
    if let Some(index) = combined {
        entries.truncate(index);
        problems.push(
            "ledger totals overflowed a 64-bit number while adding agents together. Totals stop before that point.".into(),
        );
    }
    let mut pairs = match totals.to_value() {
        Value::Object(fields) => fields,
        _ => Vec::new(),
    };
    pairs.insert(
        0,
        (
            "agents".to_string(),
            Value::Array(agents.iter().map(Value::str).collect()),
        ),
    );
    if task.is_none() {
        pairs.push((
            "by_task".to_string(),
            totals_map(&ledger::by_task(&entries)?),
        ));
    }
    if step.is_none() {
        pairs.push((
            "by_step".to_string(),
            totals_map(&ledger::by_step(&entries)?),
        ));
    }
    pairs.push(("by_agent".to_string(), by_agent(&entries)));
    pairs.push(("by_day".to_string(), by_day(&entries)));
    let settings = crate::meter::Settings::from_env();
    let now = fsx::now_secs();
    if a.str("agent").is_some() {
        // The other agents' lines are needed for the meter.
        let (all, _) = crate::meter::all_entries(&store);
        everything = all;
    }
    pairs.push((
        "context".to_string(),
        Value::obj(vec![
            ("refresh_past", Value::uint(settings.context_warn)),
            (
                "agents",
                Value::Array(crate::meter::contexts(&everything, &settings, now)),
            ),
        ]),
    ));
    let readings = crate::meter::load(&store)?;
    let projection = crate::meter::project(&readings, a.str("limit"), &everything, &settings, now);
    let shown: Vec<Value> = readings
        .iter()
        .rev()
        .take(10)
        .rev()
        .map(|r| {
            Value::obj(vec![
                ("limit", Value::str(&r.limit)),
                ("percent", Value::uint(r.percent)),
                ("at", Value::str(&r.ts)),
            ])
        })
        .collect();
    pairs.push(("readings".to_string(), Value::Array(shown)));
    pairs.push(("projection".to_string(), projection.value));
    if !problems.is_empty() {
        pairs.push((
            "ledger_error".to_string(),
            Value::String(problems.join("; ")),
        ));
    }
    Ok(compact_out::shape_value(
        Value::Object(pairs),
        a.compact_opts(),
        compact_out::REPORT_MAX_BYTES,
    ))
}

fn by_agent(entries: &[Entry]) -> Value {
    let mut map: std::collections::BTreeMap<&str, ledger::Totals> =
        std::collections::BTreeMap::new();
    for e in entries {
        let _ = map.entry(e.agent.as_str()).or_default().add(e);
    }
    Value::Object(
        map.into_iter()
            .map(|(k, t)| (k.to_string(), t.to_value()))
            .collect(),
    )
}

fn by_day(entries: &[Entry]) -> Value {
    let mut map: std::collections::BTreeMap<&str, ledger::Totals> =
        std::collections::BTreeMap::new();
    for e in entries {
        let _ = map.entry(&e.ts[..10]).or_default().add(e);
    }
    Value::Object(
        map.into_iter()
            .map(|(k, t)| (k.to_string(), t.to_value()))
            .collect(),
    )
}

fn totals_map(rows: &[(String, ledger::Totals)]) -> Value {
    Value::Object(
        rows.iter()
            .map(|(k, t)| (k.clone(), t.to_value()))
            .collect(),
    )
}
