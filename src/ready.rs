//! `libellus ready [--json] [--project-root PATH] [--allow-home-root]`:
//! reports store readiness using the canonical 5-state `velum::health::HealthState`
//! (`UNINDEXED | INDEXING | READY_EMPTY | READY | ERROR`) and `ReadyEnvelope`.
//!
//! Reads counters only; never writes or creates `.libellus/`. A missing store
//! reports `UNINDEXED` (`ready: false`), an empty initialized store reports
//! `READY_EMPTY` (`ready: true`), a populated store reports `READY`, and damaged
//! stores or refused `$HOME` / filesystem roots report `ERROR` and exit non-zero.

use crate::json::Value;
use crate::root_ctx::RootOpts;
use crate::store::Store;
use crate::tool::{Kind, Param};
use crate::velum::health::{HealthState, ReadyEnvelope};
use crate::VERSION;

const READY_PARAMS: &[Param] = &[
    Param {
        name: "json",
        kind: Kind::Bool,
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

pub fn run(argv: &[String]) -> i32 {
    let parsed = match crate::cli::parse_flags(READY_PARAMS, argv) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e} (ready takes --json, --project-root, --allow-home-root)");
            return 2;
        }
    };
    let json = parsed.get("json").and_then(Value::as_bool) == Some(true);
    let opts = RootOpts {
        project_root: parsed
            .get("project_root")
            .and_then(Value::as_str)
            .map(str::to_string),
        allow_home_root: parsed
            .get("allow_home_root")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let (envelope, exit_code, root_err) = probe(&opts);
    if json {
        println!("{}", envelope.to_json_string());
        if let Some(err) = root_err {
            eprintln!("error: {err}");
        }
    } else if let Some(err) = root_err {
        eprintln!("error: {err}");
    } else {
        println!("{}", envelope.summary);
    }
    exit_code
}

/// Probes store health without writing anything. Returns `(ReadyEnvelope, exit_code, root_err)`.
pub fn probe(opts: &RootOpts) -> (ReadyEnvelope, i32, Option<String>) {
    if let Err(e) = crate::root_ctx::resolve(opts) {
        let env = ReadyEnvelope::new(
            "libellus",
            VERSION,
            HealthState::Error,
            crate::fsx::clip(&e, 159),
        )
        .with_state("error")
        .with_fix("pass --project-root <git-repo> or --allow-home-root");
        return (env, 1, Some(e));
    }
    let store = match Store::find_with(opts) {
        Ok(Some(s)) => s,
        Ok(None) => {
            let env = ReadyEnvelope::new(
                "libellus",
                VERSION,
                HealthState::Unindexed,
                "no store; the first write creates it",
            )
            .with_fix("run `libellus init` or write a first note");
            return (env, 0, None);
        }
        Err(e) => {
            let env = ReadyEnvelope::new(
                "libellus",
                VERSION,
                HealthState::Error,
                crate::fsx::clip(&e, 159),
            )
            .with_state("damaged")
            .with_fix("run `libellus check` or `libellus doctor` to inspect the store");
            return (env, 1, None);
        }
    };
    let scan = match crate::check::scan(&store) {
        Ok(s) => s,
        Err(e) => {
            let env = ReadyEnvelope::new(
                "libellus",
                VERSION,
                HealthState::Error,
                crate::fsx::clip(&e, 159),
            )
            .with_state("damaged")
            .with_fix("run `libellus check` to inspect damaged store files");
            return (env, 1, None);
        }
    };
    if let Some(first_problem) = scan.problems.first() {
        let env = ReadyEnvelope::new(
            "libellus",
            VERSION,
            HealthState::Error,
            crate::fsx::clip(first_problem, 159),
        )
        .with_state("damaged")
        .with_fix("run `libellus check` to inspect damaged store files");
        return (env, 1, None);
    }
    let reading_str = scan
        .latest_reading
        .unwrap_or_else(|| "no meter reading".into());
    let populated = scan.notes_total > 0
        || scan.board_tasks > 0
        || scan.archived_projects > 0
        || scan.readings_count > 0
        || scan.ledger_entries_total > 0
        || scan.outcomes_count > 0;
    let health = if populated {
        HealthState::Ready
    } else {
        HealthState::ReadyEmpty
    };
    let summary = format!(
        "{} notes, {} open board items, latest reading: {reading_str}",
        scan.notes_total, scan.open_board_tasks
    );
    let env = ReadyEnvelope::new("libellus", VERSION, health, crate::fsx::clip(&summary, 159));
    (env, 0, None)
}
