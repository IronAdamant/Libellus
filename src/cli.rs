//! The command line: `libellus <command> --flag value ...`.
//!
//! Commands are the MCP tools without the `libellus_` prefix (note, ls, brief,
//! spend), plus init, check, hook, mcp. Flags come from the same parameter
//! table as the MCP schema. An unknown flag, a flag with no value, or a bad
//! number is an error; nothing is guessed. `LIBELLUS_AGENT` fills `--agent`
//! when the command requires an agent and the flag is omitted.

use crate::json::Value;
use crate::tool::{Kind, Param, Tool};
use crate::{store::Store, tools, SERVER, VERSION};

const HELP: &str = r#"libellus: a private notepad and number ledger for AI agents

USAGE
  libellus init                       create .libellus/ in this folder
  libellus note --agent A --kind K --summary S [--body B] [--id I] [--status open|resolved]
                [--evidence tool:ref]... [--tags T]... [--lane SLUG] [--supersedes ID]...
                [--capsule JSON | --capsule-file PATH]
  libellus note --agent A --notes '[{"kind":"decision","summary":"..."}, ...]'
                                      item keys also: supersedes (ids), lane, capsule
  libellus note --agent A --notes-file PATH      a batch of up to 50 notes
  libellus get --agent A --id I
  libellus resolve --agent A --id I --outcome TEXT [--supersede]
  libellus resolve --agent A --items '[{"id":"...","outcome":"..."}]'   (or --items-file PATH)
  libellus resolve --agent A --lane SLUG [--outcome TEXT]     close every open question of a lane
  libellus resolve --agent A --keep ID...                     keep old questions open (renewed);
                                                              reopens a question closed by expiry
  libellus plan --agent A --ops '[{"add":{"title":"...","edges":["blocks:b"]}}, {"set":{"id":"x","if_assignee":"main","status":"done"}}]'
  libellus plan --agent A --outline-file PATH [--parent ID]   (or --ops-file, --outline TEXT)
  libellus plan --agent A --replace PROJECT --outline TEXT    make the outline the project's whole list
  libellus plan --agent A --restore FOLDER                    bring an archived project back (alone)
  libellus board --agent A [--owner A] [--project ID] [--open_only false] [--include_archived]
  libellus board --html [--out PATH]          write the read-only page (default .libellus/board.html)
  libellus ls --agent A [--kind K] [--status S] [--limit N] [--offset N] [--before_id ID] [--bodies]
                [--expired]           only questions closed by expiry
  libellus brief --agent A [--max_items N] [--host text|cursor] [--verbose] [--max_bytes N]
                                              print the compaction brief as text
  libellus capsule-inoculation --id I [--agent A] [--json] [--verbose] [--max-bytes N]
                                              distill a FailureCapsule note into a Gen-2 block
  libellus promote --agent A --id I [--scope SCOPE] [--target relatum|docs]
  libellus spend --agent A --task T [--step S] [--model M] [--tokens_in N] [--tokens_out N]
                 [--cache_read N] [--cache_write N] [--context N] [--key K] [--at TIME]
                 [--cost_micro_usd N] [--note TEXT]
  libellus spend --stdin              one JSON object per line on stdin, all or nothing; a line
                                      whose key is already in that agent's ledger changes nothing
  libellus reading --limit weekly --percent 87 [--at 2026-11-29T06:28:00Z]
                                      record what the usage meter shows
  libellus ledger [--agent A] [--task T] [--step S] [--limit NAME] [--ablation] [--json]
                                      totals by agent, task, day; context sizes; projection; KPIs
  libellus outcome --task_id ID --risk_tier R0|R1|R2 --gen1_pass true|false [--gen2_pass true|false]
                   [--rollback_count N] [--seam_reopens N] [--defects_mechanical N]
                   [--defects_critic_confirmed N] [--defects_critic_false_pos N]
                   [--wall_clock_sec N] [--committed_sha SHA] [--prefill_tokens N]
                   [--decode_tokens N] [--playbooks_used P]... [--lenses_used L]...
                   [--caught_by C]... [--at TIME] | --stdin
                                      append opt-in task quality outcomes to outcomes.jsonl
  libellus ablation [--risk_tier R0|R1|R2] [--json]
                                      compute the 5 quality KPIs and the 30-task pruning report
  libellus ready [--json] [--project-root PATH] [--allow-home-root]
                                      is the store set up? (5-state health; one line)
  libellus ledger --agent A --archive   move the ledger into archive/ and start a fresh one
  libellus hook --agent NAME [--host cursor|claude|agy|generic]
  libellus hook-run session-start --agent NAME [--host claude|agy] | subagent-start
                                      what the Claude Code / AGY hooks run (reads the hook JSON on stdin)
  libellus check                      read every note, ledger and board file; fail on any damage
  libellus doctor [--fix]             diagnose the setup; exit 1 when a check fails
  libellus mcp                        start the stdio MCP server (same as libellus-mcp)
  libellus --version

COMMON FLAGS
  --project-root PATH (--project_root)   resolve store from PATH (refuses $HOME/root)
  --allow-home-root (--allow_home_root)  override $HOME/filesystem-root refusal
  --verbose / --max-bytes N (--max_bytes) disable or tune compact-by-default output

LIBELLUS_AGENT supplies --agent when a command requires one and the flag is omitted.
libellus ledger does not use it: with no --agent it sums every agent.

Output is JSON; the exit code is 1 on any error, 2 on a usage error.
Flags accept --name value and --name=value. A value that starts with -- is
written --name -- --value."#;

pub fn run(args: &[String], as_mcp: bool) -> i32 {
    if as_mcp {
        return crate::mcp::run_cli(&SERVER, args);
    }
    let Some(cmd) = args.first() else {
        eprintln!("{HELP}");
        return 2;
    };
    // `reading` is `spend` with a meter figure: the same tool, the same lock.
    let renamed: Vec<String>;
    let args = if cmd == "reading" {
        let has = |f: &str| {
            args.iter()
                .any(|a| a == f || a.starts_with(&format!("{f}=")))
        };
        if !has("--limit") || !has("--percent") {
            eprintln!("error: reading needs --limit NAME and --percent N, for example: libellus reading --limit weekly --percent 87");
            return 2;
        }
        // A reading belongs to the project, not to an agent; the spend tool
        // asks for an agent, so give it a placeholder that is ignored.
        let mut v: Vec<String> = std::iter::once("spend".to_string())
            .chain(args[1..].iter().cloned())
            .collect();
        if !has("--agent") {
            v.push("--agent".into());
            v.push("meter".into());
        }
        renamed = v;
        &renamed[..]
    } else {
        args
    };
    let cmd = &args[0];
    // These commands take no arguments. An extra one is a usage error, not
    // something to ignore.
    let fixed = matches!(
        cmd.as_str(),
        "--version" | "-V" | "version" | "--help" | "-h" | "help" | "mcp" | "serve-mcp"
    );
    if fixed {
        if let Some(extra) = args.get(1) {
            eprintln!(
                "error: {cmd} takes no arguments, got \"{}\"",
                crate::fsx::clip(extra, 60)
            );
            return 2;
        }
    }
    match cmd.as_str() {
        "--version" | "-V" | "version" => write_out(&format!(
            "{{\"name\":\"libellus\",\"version\":\"{VERSION}\"}}\n"
        )),
        "--help" | "-h" | "help" => write_out(&format!("{HELP}\n")),
        "mcp" | "serve-mcp" => crate::mcp::serve(&SERVER),
        "init" => finish_coded(
            crate::root_ctx::parse_root_only_flags("init", &args[1..]).and_then(|opts| {
                Store::init_with(&opts)
                    .map(|s| {
                        Value::obj(vec![("store", Value::String(s.dir.display().to_string()))])
                    })
                    .map_err(|e| (1, e))
            }),
        ),
        "check" => finish_coded(
            crate::root_ctx::parse_root_only_flags("check", &args[1..])
                .and_then(|opts| crate::check::run_with(&opts).map_err(|e| (1, e))),
        ),
        "spend" if args[1..].iter().any(|a| a == "--stdin") => {
            finish_coded(crate::ledger_feed::run_stdin_cli(&args[1..]))
        }
        "ready" => crate::ready::run(&args[1..]),
        "capsule-inoculation" | "capsule_inoculation" => {
            finish_text(crate::inoculation::run_cli(&args[1..]))
        }
        "outcome" => finish_coded(crate::ablation::run_outcome_cli(&args[1..])),
        "ablation" => finish_text(crate::ablation::run_ablation_cli(&args[1..])),
        "hook-run" => crate::hook::run(&args[1..]),
        "board" if args[1..].iter().any(|a| a == "--html") => board_html(&args[1..]),
        "hook" => finish_text(crate::hook::from_argv(&args[1..]).map_err(|e| (2, e))),
        other => match tools::TOOLS
            .iter()
            .find(|t| t.name.strip_prefix("libellus_") == Some(other))
        {
            None => {
                eprintln!("unknown command \"{other}\"\n\n{HELP}");
                2
            }
            Some(tool) => {
                // `ledger --json` is the default and is accepted so scripts can say so.
                let args: Vec<String> = if other == "ledger" {
                    args.iter()
                        .filter(|a| a.as_str() != "--json")
                        .cloned()
                        .collect()
                } else {
                    args.to_vec()
                };
                let (argv, host) = if other == "brief" {
                    match split_brief_host(&args[1..]) {
                        Ok(pair) => pair,
                        Err(e) => {
                            eprintln!("error: {e}");
                            return 2;
                        }
                    }
                } else {
                    (args[1..].to_vec(), None)
                };
                match build_args(tool, &argv) {
                    Err(e) => {
                        eprintln!("error: {e}");
                        2
                    }
                    Ok(v) => {
                        let v = crate::tool::fill_agent_default(tool, v);
                        let out = tool.validate(&v).and_then(|a| (tool.run)(&a));
                        if other == "doctor" {
                            if let Ok(value) = &out {
                                let code = write_out(&format!("{}\n", value.to_json()));
                                let healthy =
                                    value.get("ok").and_then(Value::as_bool) == Some(true);
                                return if code != 0 || !healthy { 1 } else { 0 };
                            }
                        }
                        if other == "brief" {
                            if let Ok(value) = &out {
                                let text = value.get("text").and_then(Value::as_str).unwrap_or("");
                                if host.as_deref() == Some("cursor") {
                                    return write_out(&format!(
                                        "{}\n",
                                        Value::obj(vec![(
                                            "additional_context",
                                            Value::String(crate::privacy_guard::fence_hook_brief(
                                                text,
                                            )),
                                        )])
                                        .to_json()
                                    ));
                                }
                                return write_out(text);
                            }
                        }
                        finish(out)
                    }
                }
            }
        },
    }
}

const fn flag_param(name: &'static str, kind: Kind) -> Param {
    Param {
        name,
        kind,
        required: false,
        doc: "",
        choices: &[],
    }
}

/// `libellus board --html [--out PATH] [--project-root PATH] [--allow-home-root]`.
fn board_html(argv: &[String]) -> i32 {
    const PARAMS: &[Param] = &[
        flag_param("html", Kind::Bool),
        flag_param("out", Kind::Str),
        flag_param("project_root", Kind::Str),
        flag_param("allow_home_root", Kind::Bool),
    ];
    let parsed = match parse_flags(PARAMS, argv) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e} (board --html takes only --out PATH)");
            return 2;
        }
    };
    let out = parsed.get("out").and_then(Value::as_str);
    let opts = crate::root_ctx::RootOpts {
        project_root: parsed
            .get("project_root")
            .and_then(Value::as_str)
            .map(str::to_string),
        allow_home_root: parsed
            .get("allow_home_root")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    finish(Store::open_with(&opts).and_then(|store| {
        crate::html::regenerate(&store, out)
            .map(|p| Value::obj(vec![("html", Value::String(p.display().to_string()))]))
    }))
}

fn finish(r: Result<Value, String>) -> i32 {
    match r {
        Ok(v) => write_out(&format!("{}\n", v.to_json())),
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn finish_coded(r: Result<Value, (i32, String)>) -> i32 {
    match r {
        Ok(v) => write_out(&format!("{}\n", v.to_json())),
        Err((code, e)) => {
            eprintln!("error: {e}");
            code
        }
    }
}

fn finish_text(r: Result<String, (i32, String)>) -> i32 {
    match r {
        Ok(text) => write_out(&text),
        Err((code, e)) => {
            eprintln!("error: {e}");
            code
        }
    }
}

/// Write to stdout. A closed pipe (EPIPE), as in `libellus get | head`, exits 0
/// instead of panicking.
fn write_out(text: &str) -> i32 {
    let mut out = std::io::stdout().lock();
    match std::io::Write::write_all(&mut out, text.as_bytes()) {
        Ok(()) => match std::io::Write::flush(&mut out) {
            Ok(()) => 0,
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => 0,
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn build_args(tool: &Tool, argv: &[String]) -> Result<Value, String> {
    parse_flags(tool.params, argv)
}

/// Turn `--name value` flags into an argument object, checked against
/// `params`. Shared by every command that takes flags, including `hook`, so
/// `--name=value`, `--name -- --value` and the repeated-flag rule are the
/// same everywhere.
pub(crate) fn parse_flags(params: &[Param], argv: &[String]) -> Result<Value, String> {
    let mut pairs: Vec<(String, Value)> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        if argv[i] == "--" {
            return Err("\"--\" must sit between a flag and a value that starts with --".into());
        }
        let (name, inline) = split_flag(&argv[i])?;
        let mut flag = name.replace('-', "_");
        // `--notes-file PATH` reads a batch (or an outline) from a file.
        let mut from_file = false;
        if !params.iter().any(|p| p.name == flag) {
            if let Some(base) = flag.strip_suffix("_file") {
                if params.iter().any(|p| p.name == base && file_flag(p)) {
                    flag = base.to_string();
                    from_file = true;
                }
            }
        }
        let Some(param) = params.iter().find(|p| p.name == flag) else {
            return Err(format!("unknown flag --{}", flag.replace('_', "-")));
        };
        let kind = if from_file { Kind::Str } else { param.kind };
        let (value, step) = flag_value(argv, i, kind, inline)?;
        let value = match (from_file, value) {
            (true, Some(path)) => Some(read_flag_file(&path)?),
            (_, value) => value,
        };
        let shown = argv[i]
            .trim_start_matches("--")
            .split('=')
            .next()
            .unwrap_or(&flag);
        if !matches!(param.kind, Kind::StrList) && pairs.iter().any(|(k, _)| *k == flag) {
            return Err(format!("--{shown} given twice"));
        }
        match (param.kind, value) {
            (Kind::Bool, None) => {
                pairs.push((flag, Value::Bool(true)));
            }
            (Kind::Bool, Some(v)) if v == "true" || v == "false" => {
                pairs.push((flag, Value::Bool(v == "true")));
            }
            (Kind::Bool, Some(v)) => {
                return Err(format!("--{shown} must be true or false, got \"{v}\""));
            }
            (_, None) => return Err(format!("--{shown} needs a value")),
            (Kind::UInt, Some(v)) => {
                let n: u64 = v
                    .parse()
                    .map_err(|_| format!("--{shown} must be a whole number, got \"{v}\""))?;
                pairs.push((flag, Value::uint(n)));
            }
            (Kind::Int, Some(v)) => {
                let n: i64 = v
                    .parse()
                    .map_err(|_| format!("--{shown} must be an integer, got \"{v}\""))?;
                pairs.push((flag, Value::int(n)));
            }
            (Kind::StrList, Some(v)) => match pairs.iter_mut().find(|(k, _)| *k == flag) {
                Some((_, Value::Array(items))) => items.push(Value::str(v.as_str())),
                _ => pairs.push((flag, Value::Array(vec![Value::str(v.as_str())]))),
            },
            (Kind::Str, Some(v)) => {
                pairs.push((flag, Value::str(v.as_str())));
            }
            (Kind::Object(_) | Kind::FreeObject | Kind::Objects(..) | Kind::Batch(..), Some(v)) => {
                let parsed = crate::json::parse(&v)
                    .map_err(|e| format!("--{shown} is not valid JSON: {e}"))?;
                pairs.push((flag, parsed));
            }
        }
        i += step;
    }
    Ok(Value::Object(pairs))
}

/// A batch argument, or the outline, can come from a file with `--NAME-file`.
fn file_flag(p: &Param) -> bool {
    matches!(
        p.kind,
        Kind::Objects(..) | Kind::Batch(..) | Kind::Object(_) | Kind::FreeObject
    ) || p.name == "outline"
}

/// Largest file `--NAME-file` reads, the same as one MCP line.
const MAX_FLAG_FILE: u64 = 4 * 1024 * 1024;

fn read_flag_file(path: &str) -> Result<String, String> {
    let p = std::path::Path::new(path);
    match crate::fsx::file_kind(p)? {
        crate::fsx::FileKind::Regular { len } if len > MAX_FLAG_FILE => Err(format!(
            "{path} is {len} bytes, over the {MAX_FLAG_FILE} byte cap"
        )),
        crate::fsx::FileKind::Regular { .. } => crate::fsx::read_strict(p),
        crate::fsx::FileKind::Missing => Err(format!("{path} does not exist")),
        _ => Err(format!("{path} is not a regular file")),
    }
}

/// `--name`, `--name=value`, or `--name -- value`. A boolean also takes a
/// following `true` or `false`. `step` is how many argv
/// entries this flag consumed, including itself.
fn flag_value(
    argv: &[String],
    i: usize,
    kind: Kind,
    inline: Option<&str>,
) -> Result<(Option<String>, usize), String> {
    if let Some(v) = inline {
        return Ok((Some(v.to_string()), 1));
    }
    if matches!(kind, Kind::Bool) {
        // `--open_only false` as well as `--open_only=false` and a bare flag.
        return Ok(match argv.get(i + 1).map(String::as_str) {
            Some(v @ ("true" | "false")) => (Some(v.to_string()), 2),
            _ => (None, 1),
        });
    }
    match argv.get(i + 1).map(String::as_str) {
        Some("--") => {
            let value = argv.get(i + 2).ok_or_else(|| {
                format!(
                    "--{} needs a value after --",
                    argv[i].trim_start_matches("--")
                )
            })?;
            Ok((Some(value.clone()), 3))
        }
        Some(v) if !v.starts_with("--") => Ok((Some(v.to_string()), 2)),
        _ => Ok((None, 1)),
    }
}

fn split_flag(token: &str) -> Result<(&str, Option<&str>), String> {
    let rest = token
        .strip_prefix("--")
        .ok_or_else(|| format!("unexpected argument \"{token}\"; flags look like --name value"))?;
    if rest.is_empty() {
        return Err("unexpected argument \"--\"".into());
    }
    if let Some((name, value)) = rest.split_once('=') {
        if name.is_empty() {
            return Err(format!("unknown flag --={value}"));
        }
        Ok((name, Some(value)))
    } else {
        Ok((rest, None))
    }
}

/// `--host` is a CLI presentation flag for `brief`, not an MCP argument.
fn split_brief_host(argv: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let mut rest = Vec::new();
    let mut host = None;
    let mut i = 0;
    while i < argv.len() {
        if argv[i] == "--host" || argv[i].starts_with("--host=") {
            let (value, step) = if let Some(v) = argv[i].strip_prefix("--host=") {
                (v.to_string(), 1)
            } else if argv.get(i + 1).is_some_and(|v| v == "--") {
                let v = argv
                    .get(i + 2)
                    .ok_or_else(|| "--host needs a value after --".to_string())?;
                (v.clone(), 3)
            } else {
                let v = argv
                    .get(i + 1)
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| "--host needs a value".to_string())?;
                (v.clone(), 2)
            };
            if value != "text" && value != "cursor" {
                return Err(format!("--host must be text or cursor, got \"{value}\""));
            }
            if host.is_some() {
                return Err("--host given twice".into());
            }
            host = Some(value);
            i += step;
        } else {
            rest.push(argv[i].clone());
            i += 1;
        }
    }
    Ok((rest, host))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flag a tool takes must be in the usage text, so the next new one is
    /// not forgotten in silence.
    #[test]
    fn the_help_names_every_flag_a_tool_takes() {
        let mut missing = Vec::new();
        for tool in tools::TOOLS {
            for p in tool.params {
                let flag = format!("--{}", p.name);
                if !HELP.contains(&flag) {
                    missing.push(format!("{} {flag}", tool.name));
                }
            }
        }
        assert!(missing.is_empty(), "not in the help: {missing:?}");
        // The 1.9.0 arguments, and the batch item keys that go with them.
        for need in [
            "--supersedes",
            "--lane",
            "--keep",
            "--replace",
            "supersedes (ids), lane",
        ] {
            assert!(HELP.contains(need), "the help lacks {need}");
        }
    }
}
