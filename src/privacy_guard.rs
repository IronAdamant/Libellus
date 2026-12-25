//! Privacy redaction and prompt-injection fencing built on verbatim `crate::velum`.
//!
//! First-principles contract:
//! - Every user-supplied text field written to Libellus notes, capsules, outcomes,
//!   board tasks, or ledger notes is scanned via `velum::privacy::redact` before
//!   hitting disk (default `PrivacyMode::Redact`; optional `LIBELLUS_PRIVACY_MODE`
//!   accepts `strict`, `redact`, or `off`).
//! - Every stored-data read returned over MCP or injected via `hook-run` (AGY /
//!   Claude) is wrapped in `<stored-data>` with both `</stored-data>` breakouts
//!   and `<system>` / `<instructions>` / `<untrusted_source>` sentinels neutralized
//!   using `velum::fence` verbatim.

use crate::capsule::FailureCapsule;
use crate::velum::crypto::sha256_hex;
use crate::velum::fence::{defang_stored_data, fence_stored_data, fence_untrusted_source};
use crate::velum::privacy::{redact, PrivacyMode};

/// Resolve the active privacy mode from `LIBELLUS_PRIVACY_MODE` (default: `Redact`).
pub fn privacy_mode() -> PrivacyMode {
    match std::env::var("LIBELLUS_PRIVACY_MODE")
        .ok()
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("strict") => PrivacyMode::Strict,
        Some("off") => PrivacyMode::Off,
        _ => PrivacyMode::Redact,
    }
}

/// Redact secrets in `input` according to [`privacy_mode`], failing closed on
/// `PrivacyMode::Strict` findings or scanner safety-budget errors.
pub fn redact_text(input: &str, field: &str) -> Result<String, String> {
    let mode = privacy_mode();
    if mode == PrivacyMode::Off || input.is_empty() {
        return Ok(input.to_string());
    }
    let res = redact(input, mode).map_err(|e| format!("privacy scan failed for {field}: {e}"))?;
    if res.rejected {
        return Err(format!(
            "privacy_strict_rejected: secrets detected in {field}"
        ));
    }
    Ok(res.text)
}

/// Redact secrets in an evidence pointer (`tool:reference`), turning any
/// bracketed `[REDACTED:rule]` marker into pointer-safe `redacted:rule` syntax
/// (valid for `note::valid_pointer` with no brackets or spaces).
pub fn redact_evidence_pointer(ptr: &str) -> Result<String, String> {
    let cleaned = redact_text(ptr, "evidence")?;
    if cleaned.contains("[REDACTED:") {
        Ok(cleaned.replace("[REDACTED:", "redacted:").replace(']', ""))
    } else {
        Ok(cleaned)
    }
}

/// Redact secrets in an identifier/path field that forbids `[` / `]` / `:`
/// (such as `capsule.target_scope` or `outcome.task_id`), turning any
/// `[REDACTED:rule]` marker into `redacted_rule`.
pub fn redact_slug_safe(input: &str, field: &str) -> Result<String, String> {
    let cleaned = redact_text(input, field)?;
    if cleaned.contains("[REDACTED:") {
        Ok(cleaned.replace("[REDACTED:", "redacted_").replace(']', ""))
    } else {
        Ok(cleaned)
    }
}

/// Redact secrets in every free-text diagnostic and scope field of a
/// [`FailureCapsule`].
pub fn redact_capsule(cap: &mut FailureCapsule) -> Result<(), String> {
    let fields: [(&str, &mut Option<String>); 9] = [
        ("capsule.failing_command", &mut cap.failing_command),
        ("capsule.error_signature", &mut cap.error_signature),
        ("capsule.causal_fact", &mut cap.causal_fact),
        ("capsule.forbidden_dead_end", &mut cap.forbidden_dead_end),
        ("capsule.guardrail", &mut cap.guardrail),
        ("capsule.source_location", &mut cap.source_location),
        ("capsule.root_error", &mut cap.root_error),
        (
            "capsule.defect_trigger_symptom",
            &mut cap.defect_trigger_symptom,
        ),
        ("capsule.one_guardrail", &mut cap.one_guardrail),
    ];
    for (label, slot) in fields {
        if let Some(val) = slot.as_ref() {
            *slot = Some(redact_text(val, label)?);
        }
    }
    let mut redacted_scope = Vec::with_capacity(cap.target_scope.len());
    for path in &cap.target_scope {
        let safe = redact_slug_safe(path, "capsule.target_scope")?;
        if !redacted_scope.contains(&safe) {
            redacted_scope.push(safe);
        }
    }
    cap.target_scope = redacted_scope;
    Ok(())
}

/// Defang embedded `<system>`, `</system>`, `<instructions>`, `</instructions>`,
/// `<untrusted_source>`, and `</untrusted_source>` prompt sentinels using
/// `velum::fence::fence_untrusted_source` verbatim while keeping valid JSON/Markdown.
pub fn defang_prompt_tags(input: &str) -> String {
    if !input.contains('<') {
        return input.to_string();
    }
    const OPEN: &str = "<untrusted_source path=\"d\" sha256=\"0\">\n";
    const CLOSE: &str = "\n</untrusted_source>";
    let wrapped = fence_untrusted_source("d", "0", input);
    wrapped
        .strip_prefix(OPEN)
        .and_then(|rest| rest.strip_suffix(CLOSE))
        .unwrap_or(&wrapped)
        .to_string()
}

/// Neutralize `<stored-data>` breakouts AND `<system>`/`<instructions>` sentinels
/// for MCP JSON tool outputs containing stored user data.
pub fn fence_mcp_output(raw_json: &str) -> String {
    let defanged = defang_prompt_tags(raw_json);
    fence_stored_data(&defanged)
}

/// Wrap a rendered brief injected into AGY (`systemMessage`) or Claude
/// (`additionalContext`) hooks with nested `<stored-data>` + `<untrusted_source>`
/// fencing so stored notes can never inject raw `<system>`, `<instructions>`,
/// `<untrusted_source>`, or `</stored-data>` control tags into the host prompt.
pub fn fence_hook_brief(brief: &str) -> String {
    let digest = sha256_hex(brief.as_bytes());
    let no_sd = defang_stored_data(brief);
    let untrusted = fence_untrusted_source("libellus:brief", &digest, &no_sd);
    format!("<stored-data>\n{untrusted}\n</stored-data>")
}

/// Neutralize prompt sentinels inside a rendered Markdown fragment (e.g. CLI
/// `capsule-inoculation` output) without changing its outer heading format.
pub fn sanitize_markdown_fragment(md: &str) -> String {
    let defanged = defang_prompt_tags(md);
    let fenced = fence_stored_data(&defanged);
    fenced
        .strip_prefix("<stored-data>\n")
        .and_then(|s| s.strip_suffix("\n</stored-data>"))
        .unwrap_or(&defanged)
        .to_string()
}
