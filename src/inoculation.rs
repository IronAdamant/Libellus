//! Idea 1.10 Failure Inoculation Block Bridge.
//!
//! Distills a stored `FailureCapsule` dead-end note into a concise, self-contained
//! Gen-2 Failure Inoculation Block (`failing_command`, `exit_code`,
//! `source_location`, `root_error`, `defect_trigger_symptom`, `one_guardrail`,
//! plus `markdown`) suitable for zero-history Gen-2 worker seeding without
//! carrying over Gen 1's polluted transcript.
//!
//! Seamlessly supports both explicit structured Idea 1.10 fields and existing
//! 10-field `FailureCapsule` notes (falling back to `error_signature`,
//! `causal_fact`, `guardrail`, `forbidden_dead_end`, `target_scope`, and
//! structured body lines). Strictly bounded via `crate::compact_out`
//! (`<= 2048` bytes default unless `verbose: true` or `max_bytes` overrides).

use crate::capsule::FailureCapsule;
use crate::compact_out::{self, CompactOpts, INOCULATION_MAX_BYTES};
use crate::json::Value;
use crate::note::{self, Note};
use crate::root_ctx::RootOpts;
use crate::store::Store;
use crate::tool::{Args, Kind, Param};

/// Structured Gen-2 failure inoculation distilled from a `FailureCapsule` note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InoculationBlock {
    pub id: String,
    pub agent: String,
    pub note_ref: String,
    pub attempt: String,
    pub failure_class: String,
    pub next_role: String,
    pub failing_command: Option<String>,
    pub exit_code: Option<i32>,
    pub source_location: Option<String>,
    pub root_error: String,
    pub defect_trigger_symptom: String,
    pub one_guardrail: String,
    pub markdown: String,
}

impl InoculationBlock {
    /// Distills a validated `FailureCapsule` note into an inoculation block.
    /// Fails cleanly when `note` has no `FailureCapsule` frontmatter.
    pub fn from_note(note: &Note) -> Result<Self, String> {
        let Some(cap) = &note.capsule else {
            return Err(format!(
                "note \"{}\" (agent \"{}\", kind \"{}\") is not a FailureCapsule (missing capsule frontmatter on a kind: dead-end note)",
                note.id, note.agent, note.kind
            ));
        };
        Ok(Self::from_parts(note, cap))
    }

    fn from_parts(note: &Note, cap: &FailureCapsule) -> Self {
        let failing_command = cap.failing_command.clone().or_else(|| {
            extract_body_field(
                &note.body,
                &["failing command", "failing_command", "command"],
            )
        });
        let exit_code = cap
            .exit_code
            .or_else(|| failing_command.as_deref().and_then(extract_exit_code))
            .or_else(|| cap.error_signature.as_deref().and_then(extract_exit_code))
            .or_else(|| {
                extract_body_field(&note.body, &["exit code", "exit_code", "status"]).and_then(
                    |s| {
                        s.trim()
                            .parse::<i32>()
                            .ok()
                            .or_else(|| extract_exit_code(&s))
                    },
                )
            })
            .or_else(|| extract_exit_code(&note.body));
        let source_location = cap
            .source_location
            .clone()
            .or_else(|| {
                extract_body_field(
                    &note.body,
                    &["location", "source location", "source_location"],
                )
            })
            .or_else(|| {
                cap.error_signature
                    .as_deref()
                    .and_then(extract_source_location)
            })
            .or_else(|| cap.causal_fact.as_deref().and_then(extract_source_location))
            .or_else(|| extract_source_location(&note.body))
            .or_else(|| {
                note.evidence
                    .iter()
                    .find_map(|e| extract_source_location(e))
            })
            .or_else(|| cap.target_scope.first().cloned());
        let root_error = cap
            .root_error
            .clone()
            .or_else(|| cap.error_signature.clone())
            .or_else(|| {
                extract_body_field(
                    &note.body,
                    &["root error", "root_error", "error signature", "error"],
                )
            })
            .unwrap_or_else(|| note.summary.clone());
        let defect_trigger_symptom =
            derive_causal_chain(note, cap, failing_command.as_deref(), &root_error);
        let one_guardrail = derive_guardrail(note, cap);
        let markdown = render_markdown(
            &cap.attempt,
            failing_command.as_deref(),
            exit_code,
            source_location.as_deref(),
            &root_error,
            &defect_trigger_symptom,
            &one_guardrail,
        );
        Self {
            id: note.id.clone(),
            agent: note.agent.clone(),
            note_ref: note::note_ref(&note.agent, &note.id),
            attempt: cap.attempt.clone(),
            failure_class: cap.failure_class.clone(),
            next_role: cap.next_role.clone(),
            failing_command,
            exit_code,
            source_location,
            root_error,
            defect_trigger_symptom,
            one_guardrail,
            markdown,
        }
    }

    /// Serialises to compact-shaped JSON (`<= max_bytes`, default 2048) unless `verbose`.
    pub fn to_shaped_value(&self, opts: CompactOpts) -> Value {
        let shaped_md = compact_out::shape_text(&self.markdown, opts, INOCULATION_MAX_BYTES);
        let opt_s = |v: Option<&str>| v.map(Value::str).unwrap_or(Value::Null);
        let obj = Value::obj(vec![
            ("id", Value::str(&self.id)),
            ("agent", Value::str(&self.agent)),
            ("ref", Value::str(&self.note_ref)),
            ("attempt", Value::str(&self.attempt)),
            ("failure_class", Value::str(&self.failure_class)),
            ("next_role", Value::str(&self.next_role)),
            ("failing_command", opt_s(self.failing_command.as_deref())),
            (
                "exit_code",
                self.exit_code
                    .map(|c| Value::int(i64::from(c)))
                    .unwrap_or(Value::Null),
            ),
            ("source_location", opt_s(self.source_location.as_deref())),
            ("root_error", Value::str(&self.root_error)),
            (
                "defect_trigger_symptom",
                Value::str(&self.defect_trigger_symptom),
            ),
            ("one_guardrail", Value::str(&self.one_guardrail)),
            ("markdown", Value::String(shaped_md.text)),
        ]);
        compact_out::shape_value(obj, opts, INOCULATION_MAX_BYTES)
    }

    /// Formats the Markdown block directly, shaped to `<= max_bytes` unless `verbose`.
    pub fn to_shaped_markdown(&self, opts: CompactOpts) -> String {
        let mut text = compact_out::shape_text(&self.markdown, opts, INOCULATION_MAX_BYTES).text;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text
    }
}

/// MCP handler for `libellus_capsule_inoculation`.
pub fn run_mcp(a: &Args) -> Result<Value, String> {
    let block = load_block(
        &a.root_opts(),
        a.str("agent"),
        a.str("id").unwrap_or_default(),
    )?;
    Ok(block.to_shaped_value(a.compact_opts()))
}

const fn p(name: &'static str, kind: Kind, required: bool) -> Param {
    Param {
        name,
        kind,
        required,
        doc: "",
        choices: &[],
    }
}

const CLI_PARAMS: &[Param] = &[
    p("id", Kind::Str, true),
    p("agent", Kind::Str, false),
    p("json", Kind::Bool, false),
    p("verbose", Kind::Bool, false),
    p("max_bytes", Kind::UInt, false),
    p("project_root", Kind::Str, false),
    p("allow_home_root", Kind::Bool, false),
];

/// CLI handler for `libellus capsule-inoculation --id <note> [--agent A] [--json]
/// [--verbose] [--max-bytes N] [--project-root PATH] [--allow-home-root]`.
pub fn run_cli(argv: &[String]) -> Result<String, (i32, String)> {
    let parsed = crate::cli::parse_flags(CLI_PARAMS, argv).map_err(|e| (2, e))?;
    let Some(id) = parsed.get("id").and_then(Value::as_str) else {
        return Err((2, "missing required flag: --id <note>".into()));
    };
    let agent = parsed.get("agent").and_then(Value::as_str);
    let as_json = parsed.get("json").and_then(Value::as_bool) == Some(true);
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
    let compact_opts = CompactOpts {
        verbose: parsed
            .get("verbose")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        max_bytes: parsed
            .get("max_bytes")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
    };
    let block = load_block(&root_opts, agent, id).map_err(|e| (1, e))?;
    if as_json {
        Ok(format!(
            "{}\n",
            block.to_shaped_value(compact_opts).to_json()
        ))
    } else {
        Ok(block.to_shaped_markdown(compact_opts))
    }
}

fn load_block(
    root_opts: &RootOpts,
    explicit_agent: Option<&str>,
    raw_id: &str,
) -> Result<InoculationBlock, String> {
    let (parsed_agent, id) = split_ref(explicit_agent, raw_id);
    let store = Store::open_with(root_opts)?;
    let note = match parsed_agent {
        Some(agent) => note::load_one(&store, agent, id)?,
        None => find_note_for_id(&store, id)?,
    };
    InoculationBlock::from_note(&note)
}

fn split_ref<'a>(explicit_agent: Option<&'a str>, raw_id: &'a str) -> (Option<&'a str>, &'a str) {
    if explicit_agent.is_some() {
        return (explicit_agent, raw_id);
    }
    if let Some(rest) = raw_id.strip_prefix("libellus:") {
        if let Some((agent, id)) = rest.split_once('/') {
            if !agent.is_empty() && !id.is_empty() {
                return (Some(agent), id);
            }
        }
    }
    (None, raw_id)
}

fn find_note_for_id(store: &Store, id: &str) -> Result<Note, String> {
    if let Some(env_agent) = std::env::var("LIBELLUS_AGENT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        if let Ok(path) = note::note_path(store, &env_agent, id) {
            if crate::fsx::path_exists_nofollow(&path) {
                return note::load_one(store, &env_agent, id);
            }
        }
    }
    let mut matches: Vec<String> = Vec::new();
    for agent in store.agents()? {
        if let Ok(path) = note::note_path(store, &agent, id) {
            if crate::fsx::path_exists_nofollow(&path) {
                matches.push(agent);
            }
        }
    }
    match matches.len() {
        0 => Err(format!(
            "no note \"{id}\" found in store. List ids with libellus_ls, or pass --agent <agent>."
        )),
        1 => note::load_one(store, &matches[0], id),
        _ => Err(format!(
            "note \"{id}\" exists for multiple agents ({}); pass --agent <agent> to disambiguate",
            matches.join(", ")
        )),
    }
}

fn derive_causal_chain(
    note: &Note,
    cap: &FailureCapsule,
    failing_command: Option<&str>,
    root_error: &str,
) -> String {
    if let Some(chain) = &cap.defect_trigger_symptom {
        return chain.clone();
    }
    if let Some(from_body) = extract_body_field(
        &note.body,
        &[
            "causal chain",
            "defect_trigger_symptom",
            "defect -> trigger -> symptom",
        ],
    ) {
        return from_body;
    }
    if let Some(fact) = cap.causal_fact.as_deref().filter(|f| f.contains("->")) {
        return fact.to_string();
    }
    let defect = cap.causal_fact.as_deref().unwrap_or(&note.summary);
    let trigger = failing_command.unwrap_or(&cap.failure_class);
    format!("Defect ({defect}) -> Trigger ({trigger}) -> Symptom ({root_error})")
}

fn derive_guardrail(note: &Note, cap: &FailureCapsule) -> String {
    if let Some(g) = &cap.one_guardrail {
        return g.clone();
    }
    match (&cap.guardrail, &cap.forbidden_dead_end) {
        (Some(g), Some(f)) if g.ends_with('.') || g.ends_with(';') => format!("{g} {f}"),
        (Some(g), Some(f)) => format!("{g}; {f}"),
        (Some(g), None) => g.clone(),
        (None, Some(f)) => f.clone(),
        (None, None) => extract_body_field(
            &note.body,
            &["guardrail", "one_guardrail", "forbidden dead-end"],
        )
        .unwrap_or_else(|| {
            "Do not repeat the rolled-back approach; isolate the root defect before editing."
                .to_string()
        }),
    }
}

fn inline_code(s: &str) -> String {
    format!("`{}`", s.replace('`', "'"))
}

fn render_markdown(
    attempt: &str,
    failing_command: Option<&str>,
    exit_code: Option<i32>,
    source_location: Option<&str>,
    root_error: &str,
    causal_chain: &str,
    guardrail: &str,
) -> String {
    let gen = attempt
        .strip_prefix("gen-")
        .map(|n| format!("Gen {n}"))
        .unwrap_or_else(|| attempt.to_string());
    let cmd_part = match (failing_command, exit_code) {
        (Some(cmd), Some(code)) => format!("{} (exit `{code}`)", inline_code(cmd)),
        (Some(cmd), None) => inline_code(cmd),
        (None, Some(code)) => format!("(not recorded; exit `{code}`)"),
        (None, None) => "(not recorded)".to_string(),
    };
    let loc_part = source_location
        .map(inline_code)
        .unwrap_or_else(|| "(not recorded)".to_string());
    let raw = format!(
        "## Failure Inoculation ({gen} Rolled Back)\n\
         - **Failing Command:** {cmd_part}\n\
         - **Location:** {loc_part}\n\
         - **Root Error:** {}\n\
         - **Causal Chain:** {}\n\
         - **Guardrail:** {guardrail}\n",
        inline_code(root_error),
        inline_code(causal_chain),
    );
    crate::privacy_guard::sanitize_markdown_fragment(&raw)
}

fn extract_body_field(body: &str, labels: &[&str]) -> Option<String> {
    for raw in body.lines() {
        let trimmed = raw
            .trim()
            .trim_start_matches(['-', '*'])
            .trim()
            .replace("**", "");
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        if labels.iter().any(|l| *l == k.trim().to_ascii_lowercase()) {
            let val = v.trim().trim_matches('`').trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

/// Extracts an integer exit code from patterns such as `(exit 101)` or `exit_code=101`.
pub(crate) fn extract_exit_code(text: &str) -> Option<i32> {
    let lower = text.to_ascii_lowercase();
    for marker in [
        "exit_code=",
        "exit_code:",
        "exit code:",
        "exit code ",
        "exit status ",
        "exited with ",
        "exit=",
        "exit ",
    ] {
        if let Some(pos) = lower.find(marker) {
            let cleaned = text[pos + marker.len()..].trim_start_matches([' ', '`', ':', '=']);
            let num: String = cleaned
                .chars()
                .enumerate()
                .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && c == '-'))
                .map(|(_, c)| c)
                .collect();
            if let Ok(code) = num.parse::<i32>() {
                return Some(code);
            }
        }
    }
    None
}

/// Extracts a `<path>:<line>[:<col>]` location token from text or evidence pointers.
pub(crate) fn extract_source_location(text: &str) -> Option<String> {
    for raw in text.split_whitespace() {
        let tok = raw.trim_matches(|c: char| {
            matches!(c, '`' | '(' | ')' | '[' | ']' | ',' | ';' | '\'' | '"')
        });
        let cand = tok
            .split_once(':')
            .filter(|(p, r)| !p.contains('/') && !p.contains('.') && is_file_line_loc(r))
            .map_or(tok, |(_, r)| r);
        if is_file_line_loc(cand) {
            return Some(cand.to_string());
        }
    }
    None
}

fn is_file_line_loc(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return false;
    }
    let col_ok = parts
        .get(2)
        .is_none_or(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()));
    let path_ok = !parts[0].is_empty()
        && (parts[0].contains('/') || parts[0].contains('.'))
        && !parts[0].starts_with("http");
    let line_ok = !parts[1].is_empty()
        && parts[1].bytes().all(|b| b.is_ascii_digit())
        && parts[1].parse::<u64>().is_ok_and(|n| n >= 1);
    path_ok && line_ok && col_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_note(cap: Option<FailureCapsule>, body: &str) -> Note {
        Note {
            id: "arena-deadlock".into(),
            kind: "dead-end".into(),
            status: "resolved".into(),
            summary: "Lock inversion caused TSan deadlock".into(),
            agent: "main".into(),
            created: "2026-12-25T10:00:00Z".into(),
            evidence: vec!["chisel:src/memory/arena.rs:142".into()],
            tags: Vec::new(),
            promoted: None,
            seq: Some(1),
            superseded: false,
            lane: None,
            renewed: None,
            expired: None,
            capsule: cap,
            body: body.into(),
            stamp: None,
            drifted: false,
            extra: Vec::new(),
        }
    }

    #[test]
    fn distills_capsule_and_refuses_non_capsule() {
        let cap = FailureCapsule {
            attempt: "gen-1".into(),
            failure_class: "deterministic_regression".into(),
            next_role: "builder".into(),
            brief_attribution_checked: true,
            failing_command: Some("cargo test --test arena_race".into()),
            error_signature: Some("TSan deadlock at src/memory/arena.rs:142 (exit 101)".into()),
            causal_fact: Some(
                "Defect (lock order A->B) -> Trigger (concurrent packet free) -> Symptom (TSan deadlock)"
                    .into(),
            ),
            forbidden_dead_end: Some("Do not introduce a third trylock loop.".into()),
            guardrail: Some("Acquire arena_mu strictly before lease_table_mu.".into()),
            target_scope: vec!["src/memory/arena.rs".into()],
            exit_code: None,
            source_location: None,
            root_error: None,
            defect_trigger_symptom: None,
            one_guardrail: None,
        };
        let block = InoculationBlock::from_note(&sample_note(Some(cap), "")).unwrap();
        assert_eq!(block.exit_code, Some(101));
        assert_eq!(
            block.source_location.as_deref(),
            Some("src/memory/arena.rs:142")
        );
        assert!(block
            .markdown
            .starts_with("## Failure Inoculation (Gen 1 Rolled Back)\n"));
        assert!(block
            .markdown
            .contains("`cargo test --test arena_race` (exit `101`)"));
        let err = InoculationBlock::from_note(&sample_note(None, "")).unwrap_err();
        assert!(err.contains("not a FailureCapsule"), "{err}");
    }
}
