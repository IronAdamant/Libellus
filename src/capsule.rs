//! Validated `FailureCapsule` frontmatter for `kind: dead-end` notes.
//!
//! Legacy `dead-end` notes without capsule fields stay valid and unchanged.
//! When any capsule field is present on a `dead-end` note, all 4 required
//! routing/attribution fields (`attempt`, `failure_class`, `next_role`,
//! `brief_attribution_checked: true`) are strictly validated and optional
//! diagnostic fields are length- and line-checked. Each of the 10 fields
//! renders on a single line (at most 12 lines including `---` delimiters).

use crate::fsx;
use crate::json::Value;

/// 5-way failure taxonomy.
pub const FAILURE_CLASSES: &[&str] = &[
    "deterministic_regression",
    "intermittent_flake",
    "mutation_survivor",
    "slo_regression",
    "harness_or_fixture_defect",
];

/// 5-role routing enum.
pub const NEXT_ROLES: &[&str] = &["builder", "runner", "debugger", "coordinator", "human"];

pub const MAX_COMMAND_CHARS: usize = 240;
pub const MAX_ERROR_CHARS: usize = 200;
pub const MAX_FACT_CHARS: usize = 240;
/// Maximum serialized capsule lines (up to 15 single-line fields + 2 `---` delimiters;
/// existing 10-field capsules remain strictly <= 12 lines).
pub const MAX_CAPSULE_LINES: usize = 17;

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
    "exit_code",
    "source_location",
    "root_error",
    "defect_trigger_symptom",
    "one_guardrail",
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
    pub exit_code: Option<i32>,
    pub source_location: Option<String>,
    pub root_error: Option<String>,
    pub defect_trigger_symptom: Option<String>,
    pub one_guardrail: Option<String>,
}

impl FailureCapsule {
    /// Strictly validate every field.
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
                "brief_attribution_checked must be true before recording a failure capsule".into(),
            );
        }
        for (label, val, cap) in [
            ("failing_command", &self.failing_command, MAX_COMMAND_CHARS),
            ("error_signature", &self.error_signature, MAX_ERROR_CHARS),
            ("causal_fact", &self.causal_fact, MAX_FACT_CHARS),
            (
                "forbidden_dead_end",
                &self.forbidden_dead_end,
                MAX_FACT_CHARS,
            ),
            ("guardrail", &self.guardrail, MAX_FACT_CHARS),
            ("source_location", &self.source_location, MAX_COMMAND_CHARS),
            ("root_error", &self.root_error, MAX_ERROR_CHARS),
            (
                "defect_trigger_symptom",
                &self.defect_trigger_symptom,
                MAX_FACT_CHARS,
            ),
            ("one_guardrail", &self.one_guardrail, MAX_FACT_CHARS),
        ] {
            if let Some(s) = val {
                validate_single_line(label, s, cap)?;
            }
        }
        for path in &self.target_scope {
            validate_scope_path(path)?;
        }
        debug_assert!(self.frontmatter_lines().len() + 2 <= MAX_CAPSULE_LINES);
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
        for (k, val) in [
            ("failing_command", &self.failing_command),
            ("error_signature", &self.error_signature),
            ("causal_fact", &self.causal_fact),
            ("forbidden_dead_end", &self.forbidden_dead_end),
            ("guardrail", &self.guardrail),
        ] {
            if let Some(v) = val {
                fm.push((k, format!("{k}: {v}\n")));
            }
        }
        if !self.target_scope.is_empty() {
            fm.push((
                "target_scope",
                format!("target_scope: [{}]\n", self.target_scope.join(", ")),
            ));
        }
        if let Some(code) = self.exit_code {
            fm.push(("exit_code", format!("exit_code: {code}\n")));
        }
        for (k, val) in [
            ("source_location", &self.source_location),
            ("root_error", &self.root_error),
            ("defect_trigger_symptom", &self.defect_trigger_symptom),
            ("one_guardrail", &self.one_guardrail),
        ] {
            if let Some(v) = val {
                fm.push((k, format!("{k}: {v}\n")));
            }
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
        let exit_code = match opt("exit_code") {
            None => None,
            Some(raw) => Some(raw.parse::<i32>().map_err(|_| {
                format!(
                    "exit_code \"{}\" must be a 32-bit integer",
                    fsx::clip(&raw, 40)
                )
            })?),
        };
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
            exit_code,
            source_location: opt("source_location"),
            root_error: opt("root_error"),
            defect_trigger_symptom: opt("defect_trigger_symptom"),
            one_guardrail: opt("one_guardrail"),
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
        let exit_code = match v.get("exit_code") {
            None | Some(Value::Null) => None,
            Some(x) => {
                let n = x.as_i64().ok_or_else(|| {
                    format!(
                        "capsule.exit_code must be an integer, got {}",
                        x.type_name()
                    )
                })?;
                let code = i32::try_from(n)
                    .map_err(|_| format!("capsule.exit_code {n} is out of 32-bit range"))?;
                Some(code)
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
            exit_code,
            source_location: opt_str("source_location")?,
            root_error: opt_str("root_error")?,
            defect_trigger_symptom: opt_str("defect_trigger_symptom")?,
            one_guardrail: opt_str("one_guardrail")?,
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
        for (k, val) in [
            ("failing_command", &self.failing_command),
            ("error_signature", &self.error_signature),
            ("causal_fact", &self.causal_fact),
            ("forbidden_dead_end", &self.forbidden_dead_end),
            ("guardrail", &self.guardrail),
        ] {
            if let Some(v) = val {
                p.push((k, Value::str(v)));
            }
        }
        if !self.target_scope.is_empty() {
            p.push((
                "target_scope",
                Value::Array(self.target_scope.iter().map(Value::str).collect()),
            ));
        }
        if let Some(code) = self.exit_code {
            p.push(("exit_code", Value::int(i64::from(code))));
        }
        for (k, val) in [
            ("source_location", &self.source_location),
            ("root_error", &self.root_error),
            ("defect_trigger_symptom", &self.defect_trigger_symptom),
            ("one_guardrail", &self.one_guardrail),
        ] {
            if let Some(v) = val {
                p.push((k, Value::str(v)));
            }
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
            exit_code: None,
            source_location: None,
            root_error: None,
            defect_trigger_symptom: None,
            one_guardrail: None,
        }
    }

    #[test]
    fn valid_capsule_fits_line_cap_and_round_trips_json() {
        let c = valid_capsule();
        c.validate().unwrap();
        assert_eq!(c.frontmatter_lines().len() + 2, 12);
        let parsed = FailureCapsule::from_json(&c.to_value()).unwrap();
        assert_eq!(parsed, c);
    }

    #[test]
    fn rejects_invalid_capsule_fields() {
        let mut c = valid_capsule();
        c.brief_attribution_checked = false;
        let err = c.validate().unwrap_err();
        assert!(err.contains("brief_attribution_checked"), "{err}");
        assert!(!err.contains("PA-04"), "{err}");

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
