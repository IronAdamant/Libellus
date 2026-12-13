//! Validated `FailureCapsule` frontmatter for `kind: dead-end` notes
//! (Section 2 Contract 4, `IDEA-08` & `PA-04`).
//!
//! Legacy `dead-end` notes without capsule fields stay valid and unchanged.
//! When any capsule field is present on a `dead-end` note, all 4 required
//! routing/attribution fields (`attempt`, `failure_class`, `next_role`,
//! `brief_attribution_checked: true`) are strictly validated, optional
//! diagnostic fields are length- and line-checked, and the serialized block
//! is guaranteed to fit within the 12-line capsule cap.

use crate::fsx;
use crate::json::Value;

/// Exact 5-way failure taxonomy (`PA-04`).
pub const FAILURE_CLASSES: &[&str] = &[
    "deterministic_regression",
    "intermittent_flake",
    "mutation_survivor",
    "slo_regression",
    "harness_or_fixture_defect",
];

/// Exact 5-role deterministic routing enum (`PA-04`).
pub const NEXT_ROLES: &[&str] = &["builder", "runner", "debugger", "coordinator", "human"];

pub const MAX_COMMAND_CHARS: usize = 240;
pub const MAX_ERROR_CHARS: usize = 200;
pub const MAX_FACT_CHARS: usize = 240;
/// Hard cap on serialized capsule lines including opening/closing `---` delimiters.
pub const MAX_CAPSULE_LINES: usize = 12;

/// All frontmatter keys belonging to a `FailureCapsule`, in canonical output order.
pub const FRONTMATTER_KEYS: &[&str] = &[
    "attempt",
    "failure_class",
    "next_role",
    "brief_attribution_checked",
    "failing_command",
    "error_signature",
    "causal_fact",
    "forbidden_dead_end",
    "guardrail",
    "target_scope",
];

/// Structured failure handoff attached to a `kind: dead-end` note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureCapsule {
    pub attempt: String,
    pub failure_class: String,
    pub next_role: String,
    pub brief_attribution_checked: bool,
    pub failing_command: Option<String>,
    pub error_signature: Option<String>,
    pub causal_fact: Option<String>,
    pub forbidden_dead_end: Option<String>,
    pub guardrail: Option<String>,
    pub target_scope: Vec<String>,
}

impl FailureCapsule {
    /// Deterministic default next role for each failure class (`PA-04`).
    pub fn default_next_role(failure_class: &str) -> Option<&'static str> {
        match failure_class {
            "deterministic_regression" => Some("builder"),
            "intermittent_flake" => Some("runner"),
            "mutation_survivor" => Some("builder"),
            "slo_regression" => Some("debugger"),
            "harness_or_fixture_defect" => Some("coordinator"),
            _ => None,
        }
    }

    /// Strictly validate every field and the serialized 12-line cap.
    pub fn validate(&self) -> Result<(), String> {
        validate_attempt(&self.attempt)?;
        if !FAILURE_CLASSES.contains(&self.failure_class.as_str()) {
            return Err(format!(
                "failure_class \"{}\" is not one of: {}",
                fsx::clip(&self.failure_class, 60),
                FAILURE_CLASSES.join(", ")
            ));
        }
        if !NEXT_ROLES.contains(&self.next_role.as_str()) {
            return Err(format!(
                "next_role \"{}\" is not one of: {}",
                fsx::clip(&self.next_role, 60),
                NEXT_ROLES.join(", ")
            ));
        }
        if !self.brief_attribution_checked {
            return Err(
                "brief_attribution_checked must be true before recording a failure capsule (PA-04)"
                    .into(),
            );
        }
        if let Some(cmd) = &self.failing_command {
            validate_single_line("failing_command", cmd, MAX_COMMAND_CHARS)?;
        }
        if let Some(sig) = &self.error_signature {
            validate_single_line("error_signature", sig, MAX_ERROR_CHARS)?;
        }
        if let Some(fact) = &self.causal_fact {
            validate_single_line("causal_fact", fact, MAX_FACT_CHARS)?;
        }
        if let Some(dead) = &self.forbidden_dead_end {
            validate_single_line("forbidden_dead_end", dead, MAX_FACT_CHARS)?;
        }
        if let Some(guard) = &self.guardrail {
            validate_single_line("guardrail", guard, MAX_FACT_CHARS)?;
        }
        for path in &self.target_scope {
            validate_scope_path(path)?;
        }
        let lines = self.frontmatter_lines();
        if lines.len() + 2 > MAX_CAPSULE_LINES {
            return Err(format!(
                "failure capsule exceeds the {MAX_CAPSULE_LINES}-line cap ({} lines)",
                lines.len() + 2
            ));
        }
        Ok(())
    }

    /// Render the capsule fields as flat frontmatter `(key, line)` pairs.
    pub fn frontmatter_lines(&self) -> Vec<(&'static str, String)> {
        let mut fm = vec![
            ("attempt", format!("attempt: {}\n", self.attempt)),
            (
                "failure_class",
                format!("failure_class: {}\n", self.failure_class),
            ),
            ("next_role", format!("next_role: {}\n", self.next_role)),
            (
                "brief_attribution_checked",
                format!(
                    "brief_attribution_checked: {}\n",
                    self.brief_attribution_checked
                ),
            ),
        ];
        if let Some(v) = &self.failing_command {
            fm.push(("failing_command", format!("failing_command: {v}\n")));
        }
        if let Some(v) = &self.error_signature {
            fm.push(("error_signature", format!("error_signature: {v}\n")));
        }
        if let Some(v) = &self.causal_fact {
            fm.push(("causal_fact", format!("causal_fact: {v}\n")));
        }
        if let Some(v) = &self.forbidden_dead_end {
            fm.push(("forbidden_dead_end", format!("forbidden_dead_end: {v}\n")));
        }
        if let Some(v) = &self.guardrail {
            fm.push(("guardrail", format!("guardrail: {v}\n")));
        }
        if !self.target_scope.is_empty() {
            fm.push((
                "target_scope",
                format!("target_scope: [{}]\n", self.target_scope.join(", ")),
            ));
        }
        fm
    }

    /// Parse a capsule from parsed note frontmatter getters. Returns `Ok(None)`
    /// when no capsule key is present so legacy `dead-end` notes stay unchanged.
    pub fn parse_from_frontmatter(
        kind: &str,
        get: impl Fn(&str) -> Option<String>,
        list: impl Fn(&str) -> Result<Vec<String>, String>,
    ) -> Result<Option<FailureCapsule>, String> {
        let present: Vec<&str> = FRONTMATTER_KEYS
            .iter()
            .copied()
            .filter(|k| get(k).is_some())
            .collect();
        if present.is_empty() {
            return Ok(None);
        }
        if kind != "dead-end" {
            return Err(format!(
                "failure capsule field(s) {} are only valid on kind: dead-end notes",
                present.join(", ")
            ));
        }
        let need = |k: &str| {
            get(k)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("failure capsule missing required field \"{k}\""))
        };
        let attempt = need("attempt")?;
        let failure_class = need("failure_class")?;
        let next_role = need("next_role")?;
        let brief_raw = need("brief_attribution_checked")?;
        let brief_attribution_checked = match brief_raw.as_str() {
            "true" => true,
            "false" => false,
            _ => {
                return Err(format!(
                    "brief_attribution_checked \"{}\" must be true or false",
                    fsx::clip(&brief_raw, 40)
                ));
            }
        };
        let opt = |k: &str| get(k).filter(|v| !v.is_empty());
        let target_scope = dedupe_scope(list("target_scope")?)?;
        let capsule = FailureCapsule {
            attempt,
            failure_class,
            next_role,
            brief_attribution_checked,
            failing_command: opt("failing_command"),
            error_signature: opt("error_signature"),
            causal_fact: opt("causal_fact"),
            forbidden_dead_end: opt("forbidden_dead_end"),
            guardrail: opt("guardrail"),
            target_scope,
        };
        capsule.validate()?;
        Ok(Some(capsule))
    }

    /// Parse and validate a `FailureCapsule` from a JSON object argument.
    pub fn from_json(v: &Value) -> Result<FailureCapsule, String> {
        let Value::Object(pairs) = v else {
            return Err(format!("capsule must be an object, got {}", v.type_name()));
        };
        if let Some((k, _)) = pairs
            .iter()
            .find(|(k, _)| !FRONTMATTER_KEYS.contains(&k.as_str()))
        {
            return Err(format!(
                "capsule: unknown key \"{}\". Valid: {}",
                fsx::clip(k, 40),
                FRONTMATTER_KEYS.join(", ")
            ));
        }
        let req_str = |k: &str| -> Result<String, String> {
            match v.get(k) {
                Some(Value::String(s)) => Ok(s.clone()),
                Some(other) => Err(format!(
                    "capsule.{k} must be a string, got {}",
                    other.type_name()
                )),
                None => Err(format!("capsule missing required field \"{k}\"")),
            }
        };
        let opt_str = |k: &str| -> Result<Option<String>, String> {
            match v.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(other) => Err(format!(
                    "capsule.{k} must be a string, got {}",
                    other.type_name()
                )),
            }
        };
        let brief_attribution_checked = match v.get("brief_attribution_checked") {
            Some(Value::Bool(b)) => *b,
            Some(other) => {
                return Err(format!(
                    "capsule.brief_attribution_checked must be a boolean, got {}",
                    other.type_name()
                ));
            }
            None => {
                return Err("capsule missing required field \"brief_attribution_checked\"".into());
            }
        };
        let target_scope = match v.get("target_scope") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => {
                let mut raw = Vec::with_capacity(items.len());
                for item in items {
                    let Some(s) = item.as_str() else {
                        return Err("capsule.target_scope must be an array of strings".into());
                    };
                    raw.push(s.to_string());
                }
                dedupe_scope(raw)?
            }
            Some(other) => {
                return Err(format!(
                    "capsule.target_scope must be an array of strings, got {}",
                    other.type_name()
                ));
            }
        };
        let capsule = FailureCapsule {
            attempt: req_str("attempt")?,
            failure_class: req_str("failure_class")?,
            next_role: req_str("next_role")?,
            brief_attribution_checked,
            failing_command: opt_str("failing_command")?,
            error_signature: opt_str("error_signature")?,
            causal_fact: opt_str("causal_fact")?,
            forbidden_dead_end: opt_str("forbidden_dead_end")?,
            guardrail: opt_str("guardrail")?,
            target_scope,
        };
        capsule.validate()?;
        Ok(capsule)
    }

    /// Serialize into a JSON object for `libellus_get` and `libellus_ls`.
    pub fn to_value(&self) -> Value {
        let mut p = vec![
            ("attempt", Value::str(&self.attempt)),
            ("failure_class", Value::str(&self.failure_class)),
            ("next_role", Value::str(&self.next_role)),
            (
                "brief_attribution_checked",
                Value::Bool(self.brief_attribution_checked),
            ),
        ];
        if let Some(v) = &self.failing_command {
            p.push(("failing_command", Value::str(v)));
        }
        if let Some(v) = &self.error_signature {
            p.push(("error_signature", Value::str(v)));
        }
        if let Some(v) = &self.causal_fact {
            p.push(("causal_fact", Value::str(v)));
        }
        if let Some(v) = &self.forbidden_dead_end {
            p.push(("forbidden_dead_end", Value::str(v)));
        }
        if let Some(v) = &self.guardrail {
            p.push(("guardrail", Value::str(v)));
        }
        if !self.target_scope.is_empty() {
            p.push((
                "target_scope",
                Value::Array(self.target_scope.iter().map(Value::str).collect()),
            ));
        }
        Value::obj(p)
    }
}

/// `attempt` must match `gen-<n>` where `n >= 1` with no leading zeros.
pub fn validate_attempt(s: &str) -> Result<(), String> {
    let Some(rest) = s.strip_prefix("gen-") else {
        return Err(format!(
            "attempt \"{}\" must match gen-<n> with n >= 1 (for example gen-1)",
            fsx::clip(s, 40)
        ));
    };
    if rest.is_empty()
        || !rest.bytes().all(|b| b.is_ascii_digit())
        || rest.starts_with('0')
        || rest.parse::<u64>().ok().is_none_or(|n| n < 1)
    {
        return Err(format!(
            "attempt \"{}\" must match gen-<n> with n >= 1 (for example gen-1)",
            fsx::clip(s, 40)
        ));
    }
    Ok(())
}

fn validate_single_line(label: &str, s: &str, max_chars: usize) -> Result<(), String> {
    if s.trim().is_empty() {
        return Err(format!("{label} is empty"));
    }
    if s.contains('\n') || s.contains('\r') {
        return Err(format!("{label} must be one line"));
    }
    if s.chars().any(char::is_control) {
        return Err(format!("{label} contains a control character"));
    }
    if s != s.trim() {
        return Err(format!("{label} has leading or trailing spaces"));
    }
    let count = s.chars().count();
    if count > max_chars {
        return Err(format!(
            "{label} is longer than {max_chars} characters ({count})"
        ));
    }
    Ok(())
}

fn validate_scope_path(p: &str) -> Result<(), String> {
    if p.trim().is_empty()
        || p != p.trim()
        || p.chars().count() > MAX_COMMAND_CHARS
        || p.starts_with('/')
        || p.starts_with('\\')
        || p.contains('\\')
        || p.chars()
            .any(|c| c.is_control() || matches!(c, ',' | '[' | ']'))
    {
        return Err(format!(
            "bad target_scope path \"{}\": use a project-relative path",
            fsx::clip(p, 60)
        ));
    }
    if p.split('/').any(|seg| seg.is_empty() || seg == "..") {
        return Err(format!(
            "bad target_scope path \"{}\": must stay inside the project",
            fsx::clip(p, 60)
        ));
    }
    // Reject Windows drive prefixes like C:foo.
    let b = p.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return Err(format!(
            "bad target_scope path \"{}\": must be relative",
            fsx::clip(p, 60)
        ));
    }
    Ok(())
}

fn dedupe_scope(items: Vec<String>) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        validate_scope_path(&item)?;
        if !out.contains(&item) {
            out.push(item);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_capsule() -> FailureCapsule {
        FailureCapsule {
            attempt: "gen-1".into(),
            failure_class: "deterministic_regression".into(),
            next_role: "builder".into(),
            brief_attribution_checked: true,
            failing_command: Some("cargo test --test frame_roundtrip".into()),
            error_signature: Some("panic: slice index 64 out of range".into()),
            causal_fact: Some("Header length counted checksum twice.".into()),
            forbidden_dead_end: Some("Do not clamp payload_len; fix header math.".into()),
            guardrail: Some("Preserve buf.len() >= HEADER_LEN.".into()),
            target_scope: vec!["src/parser/frame.rs".into()],
        }
    }

    #[test]
    fn valid_capsule_fits_line_cap_and_round_trips_json() {
        let c = valid_capsule();
        c.validate().unwrap();
        assert_eq!(c.frontmatter_lines().len() + 2, 12);
        let parsed = FailureCapsule::from_json(&c.to_value()).unwrap();
        assert_eq!(parsed, c);
        assert_eq!(
            FailureCapsule::default_next_role("harness_or_fixture_defect"),
            Some("coordinator")
        );
    }

    #[test]
    fn rejects_invalid_capsule_fields() {
        let mut c = valid_capsule();
        c.brief_attribution_checked = false;
        assert!(c.validate().unwrap_err().contains("PA-04"));

        let mut c = valid_capsule();
        c.attempt = "gen-0".into();
        assert!(c.validate().is_err());

        let mut c = valid_capsule();
        c.attempt = "gen-01".into();
        assert!(c.validate().is_err());

        let mut c = valid_capsule();
        c.failure_class = "unknown".into();
        assert!(c.validate().is_err());

        let mut c = valid_capsule();
        c.next_role = "boss".into();
        assert!(c.validate().is_err());

        let mut c = valid_capsule();
        c.error_signature = Some("a\nb".into());
        assert!(c.validate().is_err());

        let mut c = valid_capsule();
        c.error_signature = Some("x".repeat(201));
        assert!(c.validate().is_err());

        let mut c = valid_capsule();
        c.target_scope = vec!["../escape.rs".into()];
        assert!(c.validate().is_err());
    }
}
