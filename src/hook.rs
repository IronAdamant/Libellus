//! Host hooks. `libellus hook` prints a snippet for a person to paste; it
//! installs nothing. `libellus hook-run` is what a Claude Code hook runs: it
//! reads the hook's JSON on stdin and prints the brief as
//! `hookSpecificOutput.additionalContext`.
//!
//! The Claude snippet uses the exec form (`command` plus `args`), so no shell
//! reads it: the same text works under cmd, PowerShell and Git Bash.

use crate::fsx;
use crate::json::{self, Value};
use crate::tool::{Kind, Param};
use std::io::Read;

/// The flags `libellus hook` takes. They go through the same parser as the
/// tool commands.
const PARAMS: &[Param] = &[
    Param {
        name: "agent",
        kind: Kind::Str,
        required: false,
        doc: "The agent whose brief the hook prints.",
        choices: &[],
    },
    Param {
        name: "host",
        kind: Kind::Str,
        required: false,
        doc: "cursor, claude, agy or generic.",
        choices: &[],
    },
];

fn env_agent() -> Option<String> {
    std::env::var("LIBELLUS_AGENT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn check_agent(agent: &str) -> Result<(), String> {
    if !fsx::valid_slug(agent) || fsx::reserved_name(agent) {
        return Err(format!(
            "invalid agent \"{}\": use lowercase letters, digits and '-'",
            fsx::clip(agent, 40)
        ));
    }
    Ok(())
}

pub fn from_argv(argv: &[String]) -> Result<String, String> {
    let parsed = crate::cli::parse_flags(PARAMS, argv)
        .map_err(|e| format!("{e} (hook takes --agent and --host)"))?;
    let agent = parsed
        .get("agent")
        .and_then(Value::as_str)
        .map(String::from);
    let host = parsed
        .get("host")
        .and_then(Value::as_str)
        .unwrap_or("generic")
        .to_string();
    let agent = match agent {
        Some(name) => name,
        None => env_agent().ok_or_else(|| "missing --agent (or set LIBELLUS_AGENT)".to_string())?,
    };
    check_agent(&agent)?;
    snippet(&agent, &host)
}

/// The JSON for `.claude/settings.json`: SessionStart at startup, resume and
/// after compaction, and SubagentStart for every sub-agent.
pub fn claude_json(agent: &str) -> Value {
    let exec = |args: Vec<&str>| {
        Value::obj(vec![
            ("type", Value::str("command")),
            ("command", Value::str("libellus")),
            (
                "args",
                Value::Array(args.into_iter().map(Value::str).collect()),
            ),
        ])
    };
    Value::obj(vec![(
        "hooks",
        Value::obj(vec![
            (
                "SessionStart",
                Value::Array(vec![Value::obj(vec![
                    ("matcher", Value::str("startup|resume|compact")),
                    (
                        "hooks",
                        Value::Array(vec![exec(vec![
                            "hook-run",
                            "session-start",
                            "--agent",
                            agent,
                        ])]),
                    ),
                ])]),
            ),
            (
                "SubagentStart",
                Value::Array(vec![Value::obj(vec![(
                    "hooks",
                    Value::Array(vec![exec(vec!["hook-run", "subagent-start"])]),
                )])]),
            ),
        ]),
    )])
}

/// The JSON for AGY's `.agents/hooks.json` (or `~/.gemini/config/hooks.json`).
pub fn agy_json(agent: &str) -> Value {
    Value::obj(vec![(
        "libellus",
        Value::obj(vec![(
            "SessionStart",
            Value::Array(vec![Value::obj(vec![
                ("type", Value::str("command")),
                (
                    "command",
                    Value::str(format!(
                        "libellus hook-run session-start --agent {agent} --host agy"
                    )),
                ),
            ])]),
        )]),
    )])
}

fn snippet(agent: &str, host: &str) -> Result<String, String> {
    let cmd = format!("libellus brief --agent {agent}");
    let text = match host {
        "generic" => format!(
            "# Run this at session start and after compaction, and put the text into the session.\n{cmd}\n"
        ),
        "claude" => format!(
            "# Paste the JSON into .claude/settings.json (merge it into an existing \"hooks\" object).\n\
             # SessionStart runs at startup, on resume and after compaction, and adds the same\n\
             # text as `{cmd}` to the session.\n\
             # SubagentStart gives each sub-agent its own Libellus name (<agent_type>-<8 characters\n\
             # of agent_id>) and its brief, including its board tasks, before its first prompt.\n\
             # The exec form (command plus args) runs without a shell, so it works the same on\n\
             # Windows, macOS and Linux. libellus must be on PATH.\n\
             {}\n",
            pretty(&claude_json(agent), 0)
        ),
        "cursor" => format!(
            "# Paste the JSON into .cursor/hooks.json.\n\
             # sessionStart runs when a chat starts. The command prints {{\"additional_context\": ...}}\n\
             # and Cursor adds that text to the session.\n\
             # preCompact cannot put text back into the model. After compaction, run `{cmd}`\n\
             # again (or call libellus_brief) and put the text into the session yourself.\n\
             {{\n  \"version\": 1,\n  \"hooks\": {{\n    \"sessionStart\": [\n      {{ \"command\": \"{cmd} --host cursor\" }}\n    ]\n  }}\n}}\n"
        ),
        "agy" => format!(
            "# Paste the JSON into .agents/hooks.json or ~/.gemini/config/hooks.json.\n\
             # SessionStart runs when a conversation starts, reads workspace cwd from AGY stdin,\n\
             # and prints {{\"injectSteps\": [...]}} with the same brief as `{cmd}`.\n\
             # After /compact, call libellus_brief directly.\n\
             {}\n",
            pretty(&agy_json(agent), 0)
        ),
        other => {
            return Err(format!(
                "unknown host \"{other}\" (use cursor, claude, agy or generic)"
            ))
        }
    };
    Ok(text)
}

/// Indented JSON for a person to read and paste.
fn pretty(v: &Value, depth: usize) -> String {
    let pad = "  ".repeat(depth + 1);
    let end = "  ".repeat(depth);
    match v {
        Value::Object(pairs) if !pairs.is_empty() => {
            let items: Vec<String> = pairs
                .iter()
                .map(|(k, v)| {
                    let mut key = String::new();
                    json::write_string(k, &mut key);
                    format!("{pad}{key}: {}", pretty(v, depth + 1))
                })
                .collect();
            format!("{{\n{}\n{end}}}", items.join(",\n"))
        }
        Value::Array(items) if items.iter().any(|i| matches!(i, Value::Object(_))) => {
            let items: Vec<String> = items
                .iter()
                .map(|i| format!("{pad}{}", pretty(i, depth + 1)))
                .collect();
            format!("[\n{}\n{end}]", items.join(",\n"))
        }
        other => other.to_json(),
    }
}

/// The Libellus agent name for a Claude Code sub-agent:
/// `<agent_type>-<last 8 letters and digits of agent_id>`, lowercased, with
/// anything that is not a letter or digit turned into `-`. The type part is
/// at most 40 characters and is `sub` when empty.
pub fn subagent_name(agent_type: &str, agent_id: &str) -> String {
    let kind = fsx::slug_from(agent_type, 1, "sub");
    let mut kind: String = kind.chars().take(40).collect();
    while kind.ends_with('-') {
        kind.pop();
    }
    let id = agent_id.strip_prefix("agent-").unwrap_or(agent_id);
    let tail: Vec<char> = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let short: String = tail[tail.len().saturating_sub(8)..].iter().collect();
    if short.is_empty() {
        kind
    } else {
        format!("{kind}-{short}")
    }
}

fn output(event: &str, text: &str) -> String {
    let v = Value::obj(vec![(
        "hookSpecificOutput",
        Value::obj(vec![
            ("hookEventName", Value::str(event)),
            ("additionalContext", Value::str(text)),
        ]),
    )]);
    format!("{}\n", v.to_json())
}

fn brief_text_with(agent: &str, root_opts: &crate::root_ctx::RootOpts) -> Result<String, String> {
    // A project that has not used Libellus yet gets no injected text.
    if crate::store::Store::find_with(root_opts)?.is_none() {
        return Err("no .libellus store here yet; nothing to brief".into());
    }
    let tool = crate::tools::TOOLS
        .iter()
        .find(|t| t.name == "libellus_brief")
        .ok_or("no brief tool")?;
    let mut pairs = vec![("agent", Value::str(agent))];
    if let Some(pr) = root_opts.project_root.as_deref() {
        pairs.push(("project_root", Value::str(pr)));
    }
    if root_opts.allow_home_root {
        pairs.push(("allow_home_root", Value::Bool(true)));
    }
    let args = tool.validate(&Value::obj(pairs))?;
    let v = (tool.run)(&args)?;
    let raw = v
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok(crate::privacy_guard::fence_hook_brief(&raw))
}

fn agy_output(text: &str) -> String {
    let v = Value::obj(vec![(
        "injectSteps",
        Value::Array(vec![Value::obj(vec![(
            "systemMessage",
            Value::obj(vec![("systemMessage", Value::str(text))]),
        )])]),
    )]);
    format!("{}\n", v.to_json())
}

enum AgyWorkspace {
    /// Stdin was not an AGY payload and `--host` was not `agy`.
    NotAgy,
    /// AGY payload had no `cwd` and no `workspacePaths`.
    NoPaths,
    /// Resolved a valid non-`$HOME`, non-fs-root workspace directory.
    Resolved(std::path::PathBuf),
    /// AGY supplied `cwd`/`workspacePaths`, and EVERY supplied path was refused
    /// (e.g. `$HOME`, filesystem root, or ADS) — must NOT fall back to inherited
    /// CWD or `LIBELLUS_DIR` to avoid cross-repo brief leakage.
    Refused,
}

fn resolve_agy_workspace(stdin: &str) -> AgyWorkspace {
    let Ok(doc) = json::parse(stdin.trim()) else {
        return AgyWorkspace::NotAgy;
    };
    let is_agy = doc.get("hookEventName").is_some() || doc.get("conversationId").is_some();
    let cwd = doc
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(std::path::Path::new);
    let workspaces: Vec<&str> = doc
        .get("workspacePaths")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    if cwd.is_none() && workspaces.is_empty() {
        return if is_agy {
            AgyWorkspace::NoPaths
        } else {
            AgyWorkspace::NotAgy
        };
    }
    if let Ok(root) = crate::velum::root::select_workspace_root(cwd, &workspaces, false) {
        return AgyWorkspace::Resolved(root);
    }
    // Non-git workspace fallback: pick first non-$HOME/non-root existing candidate.
    for cand in cwd
        .into_iter()
        .chain(workspaces.iter().map(std::path::Path::new))
    {
        if let Ok(clean) = crate::velum::root::validate_root_path(cand, false) {
            let resolved = std::fs::canonicalize(&clean)
                .map(|c| crate::velum::root::strip_verbatim_prefix(&c))
                .unwrap_or(clean);
            if crate::velum::root::validate_root_path(&resolved, false).is_ok() && resolved.is_dir()
            {
                return AgyWorkspace::Resolved(resolved);
            }
        }
    }
    AgyWorkspace::Refused
}

/// What a hook-run prints, from its arguments and the hook's stdin. `Err`
/// is a message for stderr; the hook still exits 0 so a broken store or bad
/// input never stops the session.
pub fn hook_output(argv: &[String], stdin: &str) -> Result<String, String> {
    let Some(event) = argv.first() else {
        return Err("hook-run needs session-start or subagent-start".into());
    };
    match event.as_str() {
        "session-start" => {
            let parsed = crate::cli::parse_flags(PARAMS, &argv[1..])?;
            let host = parsed
                .get("host")
                .and_then(Value::as_str)
                .unwrap_or("claude");
            if host != "claude" && host != "agy" {
                return Err(format!("unknown host \"{host}\" (use claude or agy)"));
            }
            let ws = resolve_agy_workspace(stdin);
            let agy = host == "agy" || !matches!(ws, AgyWorkspace::NotAgy);
            let root_opts = match ws {
                AgyWorkspace::Resolved(path) => crate::root_ctx::RootOpts {
                    project_root: Some(path.display().to_string()),
                    allow_home_root: false,
                },
                AgyWorkspace::Refused => {
                    // Fail closed: emit empty AGY protojson with zero cross-repo or $HOME leak.
                    return if agy {
                        Ok("{}\n".to_string())
                    } else {
                        Err("refusing home or filesystem-root workspace in hook stdin".into())
                    };
                }
                AgyWorkspace::NoPaths | AgyWorkspace::NotAgy => {
                    crate::root_ctx::RootOpts::default()
                }
            };
            let agent = match parsed.get("agent").and_then(Value::as_str) {
                Some(a) => a.to_string(),
                None => env_agent().ok_or("hook-run session-start needs --agent")?,
            };
            check_agent(&agent)?;
            match brief_text_with(&agent, &root_opts) {
                Ok(text) if agy => Ok(agy_output(&text)),
                Ok(text) => Ok(output("SessionStart", &text)),
                Err(_) if agy => Ok("{}\n".to_string()),
                Err(e) => Err(e),
            }
        }
        "subagent-start" => {
            if argv.len() > 1 {
                return Err("hook-run subagent-start takes no flags".into());
            }
            let input =
                json::parse(stdin.trim()).map_err(|e| format!("hook input is not JSON: {e}"))?;
            if !matches!(input, Value::Object(_)) {
                return Err("hook input is not a JSON object".into());
            }
            let agent_type = input
                .get("agent_type")
                .and_then(Value::as_str)
                .unwrap_or("");
            let agent_id = input.get("agent_id").and_then(Value::as_str).unwrap_or("");
            if agent_type.is_empty() && agent_id.is_empty() {
                return Err("hook input has no agent_type or agent_id".into());
            }
            let name = subagent_name(agent_type, agent_id);
            let head = format!(
                "Your Libellus agent name is {name}. Pass agent \"{name}\" to every libellus_* call, unless the prompt that started you names another Libellus agent (such as sub-2); then use that name and call libellus_brief with it first. Tasks for you are on the shared board: libellus_board, and tick them off with libellus_plan.\n\n"
            );
            let brief = brief_text_with(&name, &crate::root_ctx::RootOpts::default())?;
            Ok(output("SubagentStart", &format!("{head}{brief}")))
        }
        other => Err(format!(
            "unknown hook \"{}\" (use session-start or subagent-start)",
            fsx::clip(other, 40)
        )),
    }
}

fn wants_agy_stdin(argv: &[String]) -> bool {
    argv.iter().any(|a| a == "--host=agy")
        || argv.windows(2).any(|w| w[0] == "--host" && w[1] == "agy")
        || argv
            .windows(3)
            .any(|w| w[0] == "--host" && w[1] == "--" && w[2] == "agy")
}

/// `libellus hook-run ...`. Always exits 0.
pub fn run(argv: &[String]) -> i32 {
    let mut input = String::new();
    let wants_stdin = argv.first().is_some_and(|e| e == "subagent-start") || wants_agy_stdin(argv);
    if wants_stdin {
        let mut limited = std::io::stdin().lock().take(1_048_576);
        if let Err(e) = limited.read_to_string(&mut input) {
            eprintln!("libellus hook-run: cannot read the hook input: {e}");
            return 0;
        }
    }
    match hook_output(argv, &input) {
        Ok(text) => {
            let mut out = std::io::stdout().lock();
            let _ = std::io::Write::write_all(&mut out, text.as_bytes());
            let _ = std::io::Write::flush(&mut out);
        }
        Err(e) => eprintln!("libellus hook-run: {e}"),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn snippets_name_the_brief_command() {
        let text = from_argv(&args(&["--agent", "main", "--host", "generic"])).unwrap();
        assert!(text.contains("libellus brief --agent main\n"), "{text}");
        assert!(text.contains("session start") && text.contains("after compaction"));
        let claude = from_argv(&args(&["--agent", "main", "--host", "claude"])).unwrap();
        assert!(claude.contains("libellus brief --agent main"));
        assert!(claude.contains("after compaction"));
        let cursor = from_argv(&args(&["--agent", "main", "--host", "cursor"])).unwrap();
        assert!(cursor.contains("libellus brief --agent main --host cursor"));
        assert!(cursor.contains("preCompact cannot put text back"));
        let agy = from_argv(&args(&["--agent", "main", "--host", "agy"])).unwrap();
        assert!(agy.contains(".agents/hooks.json"), "{agy}");
        assert!(
            agy.contains("libellus hook-run session-start --agent main --host agy"),
            "{agy}"
        );
        assert!(from_argv(&args(&["--agent", "Main"])).is_err());
        assert!(from_argv(&args(&["--agent", "main", "--host", "nope"])).is_err());
        assert!(from_argv(&args(&["--colour", "red"])).is_err());
        assert!(from_argv(&args(&["--agent"])).is_err());
        assert!(hook_output(
            &args(&["session-start", "--agent", "main", "--host", "nope"]),
            ""
        )
        .is_err());
        assert!(!wants_agy_stdin(&args(&[
            "session-start",
            "--agent",
            "agy"
        ])));
        assert!(wants_agy_stdin(&args(&[
            "session-start",
            "--agent",
            "main",
            "--host",
            "agy"
        ])));
        assert!(wants_agy_stdin(&args(&[
            "session-start",
            "--agent",
            "main",
            "--host=agy"
        ])));
    }

    #[test]
    fn subagent_names_are_slugs() {
        assert_eq!(subagent_name("Explore", "agent-abc123"), "explore-abc123");
        assert_eq!(
            subagent_name("code-reviewer", "agent-0123456789abcdef"),
            "code-reviewer-89abcdef"
        );
        assert_eq!(subagent_name("", "XYZ"), "sub-xyz");
        assert_eq!(subagent_name("CON", ""), "con-sub");
        let long = subagent_name(&"a".repeat(90), "agent-1");
        assert!(fsx::valid_slug(&long), "{long}");
    }
}
