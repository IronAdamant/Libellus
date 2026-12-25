//! Compact-by-default output shaping built on the embedded `crate::velum::compact`.
//!
//! Keeps large MCP and CLI responses inside inline host context budgets
//! (`<= 2-4 KiB` by default) while guaranteeing UTF-8-safe truncation,
//! explicit `truncated_count` + `verbose_hint` metadata, and zero-overhead
//! pass-through whenever `verbose: true` or the payload already fits.

use crate::json::Value;
use crate::velum::compact::{self, CompactConfig, CompactText, DEFAULT_MAX_BYTES};
use crate::velum::json::JsonValue;

/// Default compact ceiling for Failure Inoculation Blocks (<= 2 KiB including `<stored-data>` fence).
pub const INOCULATION_MAX_BYTES: usize = DEFAULT_MAX_BYTES - 32;
/// Default compact ceiling for list and board outputs (<= 3 KiB including `<stored-data>` fence).
pub const LIST_MAX_BYTES: usize = 3072 - 32;
/// Default compact ceiling for board trees (<= 3 KiB including `<stored-data>` fence).
pub const BOARD_MAX_BYTES: usize = 3072 - 32;
/// Default compact ceiling for brief and ledger/doctor reports (<= 3.5 KiB including `<stored-data>` fence).
pub const REPORT_MAX_BYTES: usize = 3584 - 32;

/// Hint telling callers how to retrieve unclipped output.
pub const VERBOSE_HINT: &str = "Pass verbose: true (or --verbose) for full output.";

/// Per-call compact shaping flags parsed from CLI or MCP arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactOpts {
    pub verbose: bool,
    pub max_bytes: Option<usize>,
}

impl CompactOpts {
    /// Builds a `velum::compact::CompactConfig` using `default_max` when
    /// `max_bytes` was not explicitly specified.
    pub fn config(self, default_max: usize) -> CompactConfig {
        if self.verbose {
            CompactConfig::verbose().with_hint(VERBOSE_HINT)
        } else {
            CompactConfig::compact(self.max_bytes.unwrap_or(default_max)).with_hint(VERBOSE_HINT)
        }
    }

    /// Effective byte cap in compact mode (`None` when `verbose == true`).
    pub fn effective_max(self, default_max: usize) -> Option<usize> {
        (!self.verbose).then(|| self.max_bytes.unwrap_or(default_max))
    }
}

/// Shapes plain text or Markdown output with `velum::compact::shape_text`.
pub fn shape_text(input: &str, opts: CompactOpts, default_max: usize) -> CompactText {
    compact::shape_text(input, &opts.config(default_max))
}

/// Shapes an arbitrary `crate::json::Value` so its compact JSON stays strictly
/// `<= max_bytes` unless `opts.verbose` is `true`.
///
/// Fast-paths untouched when `opts.verbose` is set or the value already fits,
/// preserving exact numeric formatting (such as `1.0000` in KPI reports).
pub fn shape_value(value: Value, opts: CompactOpts, default_max: usize) -> Value {
    let Some(cap) = opts.effective_max(default_max) else {
        return value;
    };
    if value.to_json().len() <= cap {
        return value;
    }
    let cfg = opts.config(default_max);
    let shaped = compact::shape_json_object(to_velum(&value), &cfg);
    from_velum(shaped.value)
}

/// Shapes a JSON list response (`base_fields` + `items_key: items`) via
/// `velum::compact::shape_json_items`, keeping serialized bytes `<= max_bytes`
/// unless `opts.verbose` is `true`.
///
/// Updates `"returned"` and `"truncated"` fields when present so pagination
/// metadata agrees with the kept prefix.
pub fn shape_items(
    base_fields: Vec<(&str, Value)>,
    items_key: &str,
    items: Vec<Value>,
    opts: CompactOpts,
    default_max: usize,
) -> Value {
    let mut full_pairs: Vec<(String, Value)> = base_fields
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect();
    full_pairs.push((items_key.to_string(), Value::Array(items.clone())));
    let full = Value::Object(full_pairs);

    let Some(cap) = opts.effective_max(default_max) else {
        return full;
    };
    if full.to_json().len() <= cap {
        return full;
    }

    let cfg = opts.config(default_max);
    let total_items = items.len();
    let v_base: Vec<(&str, JsonValue)> =
        base_fields.iter().map(|(k, v)| (*k, to_velum(v))).collect();
    let v_items: Vec<JsonValue> = items.iter().map(to_velum).collect();
    let mut shaped = compact::shape_json_items(v_base.clone(), items_key, v_items, &cfg);

    // Keep pagination fields consistent with the trimmed array length.
    if let Some(kept_len) = shaped
        .value
        .get(items_key)
        .and_then(JsonValue::as_array)
        .map(<[JsonValue]>::len)
    {
        if shaped.value.get("returned").is_some() {
            shaped
                .value
                .set_key("returned", JsonValue::Int(kept_len as i64));
        }
        if shaped.truncated && shaped.value.get("truncated").is_some() {
            shaped.value.set_key("truncated", JsonValue::Bool(true));
        }
        // If adjusting pagination metadata nudged size slightly above `cap`, drop trailing items first.
        while shaped.value.to_json_string().len() > cap {
            let popped = match shaped.value.get_mut(items_key) {
                Some(JsonValue::Array(arr)) if !arr.is_empty() => {
                    arr.pop();
                    Some(arr.len())
                }
                _ => None,
            };
            let Some(new_len) = popped else {
                break;
            };
            if shaped.value.get("returned").is_some() {
                shaped
                    .value
                    .set_key("returned", JsonValue::Int(new_len as i64));
            }
            if shaped.value.get("truncated").is_some() {
                shaped.value.set_key("truncated", JsonValue::Bool(true));
            }
            shaped.value.set_key(
                "truncated_count",
                JsonValue::Int(total_items.saturating_sub(new_len) as i64),
            );
        }
    }

    // Preserve required schema keys (`items_key`, `returned`, `total`) even under tight `max_bytes`
    // instead of letting Phase 3/4 strip them down to `{"truncated_count": N}`.
    let missing_required = shaped.value.get(items_key).is_none()
        || (base_fields.iter().any(|(k, _)| *k == "returned")
            && shaped.value.get("returned").is_none())
        || (base_fields.iter().any(|(k, _)| *k == "total") && shaped.value.get("total").is_none());

    if missing_required || shaped.value.to_json_string().len() > cap {
        if let Some(min_obj) = build_schema_preserving_compact(items_key, &v_base, total_items, cap)
        {
            return from_velum(min_obj);
        }
        let re = compact::shape_json_object(shaped.value, &cfg);
        return from_velum(re.value);
    }
    from_velum(shaped.value)
}

/// Builds a schema-preserving compact empty-page envelope (`items_key: []`, `returned: 0`,
/// `total`, `truncated_count`, plus optional fields that fit within `cap`).
fn build_schema_preserving_compact(
    items_key: &str,
    base: &[(&str, JsonValue)],
    total_items: usize,
    cap: usize,
) -> Option<JsonValue> {
    let mut pairs: Vec<(String, JsonValue)> =
        vec![(items_key.to_string(), JsonValue::Array(vec![]))];
    if base.iter().any(|(k, _)| *k == "returned") {
        pairs.push(("returned".to_string(), JsonValue::Int(0)));
    }
    if let Some((_, total_val)) = base.iter().find(|(k, _)| *k == "total") {
        pairs.push(("total".to_string(), total_val.clone()));
    }
    pairs.push((
        "truncated_count".to_string(),
        JsonValue::Int(total_items as i64),
    ));
    let mut obj = JsonValue::Object(pairs);
    if obj.to_json_string().len() > cap {
        return None;
    }

    // Progressively attach optional pagination & hint fields if they still fit within `cap`.
    let mut optional: Vec<(&str, JsonValue)> = Vec::new();
    if base.iter().any(|(k, _)| *k == "truncated") {
        optional.push(("truncated", JsonValue::Bool(true)));
    }
    if let Some((_, v)) = base.iter().find(|(k, _)| *k == "offset") {
        optional.push(("offset", v.clone()));
    }
    optional.push(("verbose_hint", JsonValue::Str(VERBOSE_HINT.to_string())));
    for (k, v) in base {
        if !matches!(*k, "returned" | "total" | "truncated" | "offset") {
            optional.push((k, v.clone()));
        }
    }
    for (k, v) in optional {
        let mut trial = obj.clone();
        trial.set_key(k, v);
        if trial.to_json_string().len() <= cap {
            obj = trial;
        }
    }
    Some(obj)
}

/// Converts Libellus's `crate::json::Value` into `velum::json::JsonValue`.
pub fn to_velum(v: &Value) -> JsonValue {
    match v {
        Value::Null => JsonValue::Null,
        Value::Bool(b) => JsonValue::Bool(*b),
        Value::Number(raw) => {
            if let Ok(i) = raw.parse::<i64>() {
                JsonValue::Int(i)
            } else if let Ok(f) = raw.parse::<f64>() {
                JsonValue::Float(f)
            } else {
                JsonValue::Str(raw.clone())
            }
        }
        Value::String(s) => JsonValue::Str(s.clone()),
        Value::Array(items) => JsonValue::Array(items.iter().map(to_velum).collect()),
        Value::Object(pairs) => JsonValue::Object(
            pairs
                .iter()
                .map(|(k, val)| (k.clone(), to_velum(val)))
                .collect(),
        ),
    }
}

/// Converts `velum::json::JsonValue` back into Libellus's `crate::json::Value`.
pub fn from_velum(v: JsonValue) -> Value {
    match v {
        JsonValue::Null => Value::Null,
        JsonValue::Bool(b) => Value::Bool(b),
        JsonValue::Int(n) => Value::int(n),
        JsonValue::Float(f) => {
            if f.is_finite() {
                let s = format!("{f}");
                if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                    Value::Number(format!("{s}.0"))
                } else {
                    Value::Number(s)
                }
            } else {
                Value::Null
            }
        }
        JsonValue::Str(s) => Value::String(s),
        JsonValue::Array(items) => Value::Array(items.into_iter().map(from_velum).collect()),
        JsonValue::Object(pairs) => Value::Object(
            pairs
                .into_iter()
                .map(|(k, val)| (k, from_velum(val)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_value_bounds_large_payload_and_respects_verbose() {
        let val = Value::obj(vec![
            ("id", Value::str("n1")),
            ("body", Value::String("🦀漢字-payload ".repeat(300))),
        ]);
        let compact = shape_value(val.clone(), CompactOpts::default(), 512);
        let ser = compact.to_json();
        assert!(ser.len() <= 512, "len={}", ser.len());
        assert!(compact.get("truncated_count").is_some());
        assert!(compact.get("verbose_hint").is_some());

        let full = shape_value(
            val.clone(),
            CompactOpts {
                verbose: true,
                max_bytes: None,
            },
            512,
        );
        assert_eq!(full, val);
    }

    #[test]
    fn shape_items_updates_returned_and_preserves_small_exact_numbers() {
        let small = Value::obj(vec![("ratio", Value::Number("1.0000".into()))]);
        let kept = shape_value(small.clone(), CompactOpts::default(), 512);
        assert_eq!(kept.to_json(), r#"{"ratio":1.0000}"#);

        let items: Vec<Value> = (0..40)
            .map(|i| Value::obj(vec![("id", Value::str(format!("note-{i:02}")))]))
            .collect();
        let shaped = shape_items(
            vec![
                ("total", Value::uint(40)),
                ("returned", Value::uint(40)),
                ("truncated", Value::Bool(false)),
            ],
            "notes",
            items,
            CompactOpts {
                verbose: false,
                max_bytes: Some(400),
            },
            LIST_MAX_BYTES,
        );
        let ser = shaped.to_json();
        assert!(ser.len() <= 400, "len={}", ser.len());
        let kept_n = shaped.get("notes").and_then(Value::as_array).unwrap().len() as u64;
        assert_eq!(shaped.get("returned").and_then(Value::as_u64), Some(kept_n));
        assert_eq!(shaped.get("truncated").and_then(Value::as_bool), Some(true));
        assert!(
            shaped
                .get("truncated_count")
                .and_then(Value::as_u64)
                .unwrap()
                > 0
        );
    }
}
