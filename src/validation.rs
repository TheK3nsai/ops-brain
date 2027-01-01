//! Input validation and serde helpers for tool parameters.
//!
//! Validates free-form string fields against known values and returns
//! helpful error messages listing valid options.

use serde::Deserialize;

pub const MAX_TITLE_BYTES: usize = 200;
pub const MAX_BODY_BYTES: usize = 100_000;
pub const MAX_CONTEXT_BYTES: usize = 8_192;
pub const MAX_COMMIT_HASH_BYTES: usize = 128;
pub const MAX_SEARCH_QUERY_BYTES: usize = 1_024;

/// Validate an optional commit ref (typically a short or full git SHA).
/// Blank values become `None` so callers never store empty strings. Rejects
/// whitespace/control characters and bounds length so a pasted commit message
/// cannot exceed the B-tree index limit on `handoffs.commit_hash`.
pub fn validate_commit_hash(input: Option<&str>) -> Result<Option<&str>, String> {
    let Some(trimmed) = input.map(str::trim).filter(|c| !c.is_empty()) else {
        return Ok(None);
    };
    if trimmed.len() > MAX_COMMIT_HASH_BYTES {
        return Err(format!(
            "commit_hash too large ({} bytes, max {MAX_COMMIT_HASH_BYTES})",
            trimmed.len()
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(
            "commit_hash must be a single token with no whitespace or control characters"
                .to_string(),
        );
    }
    Ok(Some(trimmed))
}

/// Validate a required free-form text field without silently rewriting it.
/// Limits are byte-based so the bound matches what is stored and sent over
/// the wire, including multi-byte UTF-8 content.
pub fn validate_bounded_text(
    value: &str,
    field_name: &str,
    max_bytes: usize,
) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field_name} cannot be empty"));
    }
    if value.contains('\0') {
        return Err(format!("{field_name} cannot contain NUL bytes"));
    }
    if value.len() > max_bytes {
        return Err(format!(
            "{field_name} too large ({} bytes, max {max_bytes})",
            value.len()
        ));
    }
    Ok(())
}

fn json_contains_nul(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(s) => s.contains('\0'),
        serde_json::Value::Array(items) => items.iter().any(json_contains_nul),
        serde_json::Value::Object(map) => map
            .iter()
            .any(|(k, v)| k.contains('\0') || json_contains_nul(v)),
        _ => false,
    }
}

/// Validate a non-empty full-text search query before passing it to PostgreSQL
/// `websearch_to_tsquery`.
pub fn validate_search_query(query: &str) -> Result<(), String> {
    if query.contains('\0') {
        return Err("query cannot contain NUL bytes".to_string());
    }
    if query.len() > MAX_SEARCH_QUERY_BYTES {
        return Err(format!(
            "query too large ({} bytes, max {MAX_SEARCH_QUERY_BYTES})",
            query.len()
        ));
    }
    Ok(())
}

/// Validate the common handoff context envelope. The machine REST endpoint
/// layers convention warnings on top; interactive MCP context remains
/// intentionally free-form, but it must still be a small JSON object.
pub fn validate_context(context: &serde_json::Value) -> Result<(), String> {
    if !context.is_object() {
        return Err("context must be a JSON object when present".to_string());
    }
    if json_contains_nul(context) {
        return Err("context cannot contain NUL bytes".to_string());
    }
    let serialized_len = context.to_string().len();
    if serialized_len > MAX_CONTEXT_BYTES {
        return Err(format!(
            "context too large ({serialized_len} bytes serialized, max {MAX_CONTEXT_BYTES}) — \
             point at evidence instead of inlining it"
        ));
    }
    Ok(())
}

/// Deserialize an `Option<i64>` that accepts both `50` (number) and `"50"` (string).
///
/// Some MCP clients serialize integers as JSON strings. This deserializer
/// handles both forms gracefully so tools never reject valid limit values.
pub fn deserialize_flexible_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum FlexibleI64 {
        Int(i64),
        Str(String),
    }

    let opt: Option<FlexibleI64> = Option::deserialize(deserializer)?;
    match opt {
        None => Ok(None),
        Some(FlexibleI64::Int(n)) => Ok(Some(n)),
        Some(FlexibleI64::Str(s)) => s
            .parse::<i64>()
            .map(Some)
            .map_err(|_| D::Error::custom(format!("invalid integer string: \"{s}\""))),
    }
}

pub const HANDOFF_STATUSES: &[&str] = &["pending", "accepted", "completed", "merged"];
pub const LIST_HANDOFF_STATUSES: &[&str] = &["open", "pending", "accepted", "completed", "merged"];
pub const HANDOFF_PRIORITIES: &[&str] = &["low", "normal", "high", "critical"];
pub const HANDOFF_CATEGORIES: &[&str] = &["action", "notify"];
pub const BRIEFING_TYPES: &[&str] = &["daily", "weekly"];

/// Validate a value against a list of allowed values.
/// Returns Ok(()) if valid or None, Err(message) if invalid.
pub fn validate_option(
    value: Option<&str>,
    field_name: &str,
    allowed: &[&str],
) -> Result<(), String> {
    if let Some(v) = value {
        let lower = v.to_lowercase();
        if !allowed.contains(&lower.as_str()) {
            return Err(format!(
                "Invalid {field_name}: '{}'. Valid values: {}",
                v,
                allowed.join(", ")
            ));
        }
    }
    Ok(())
}

/// Validate a required value against a list of allowed values.
pub fn validate_required(value: &str, field_name: &str, allowed: &[&str]) -> Result<(), String> {
    let lower = value.to_lowercase();
    if !allowed.contains(&lower.as_str()) {
        return Err(format!(
            "Invalid {field_name}: '{}'. Valid values: {}",
            value,
            allowed.join(", ")
        ));
    }
    Ok(())
}

/// Validate an agent identifier. Free-form slug, 1–80 chars, ASCII alphanumeric
/// plus `-`, `_`, `.`. No allowlist, no normalization, no case folding —
/// whatever the caller says it is, it is. Trims surrounding whitespace.
///
/// v2.0 replacement for the v1.x CC-fleet allowlist (CC_TEAM, normalize_machine_name,
/// is_valid_cc_name). Current values like `Claude-Laptop`, `Codex-Buildbox`, legacy
/// `CC-Laptop` rows, and older lowercase slugs all pass cleanly. Recommended
/// fleet convention is `<Agent>-<Host>` (`Claude-Laptop`, `Codex-Buildbox`) but this
/// is documentation, not enforcement.
pub fn validate_agent_name(input: &str) -> Result<&str, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("agent_name cannot be empty".to_string());
    }
    if trimmed.len() > 80 {
        return Err(format!(
            "agent_name too long ({} chars, max 80)",
            trimmed.len()
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return Err(format!(
            "agent_name '{trimmed}' contains invalid characters \
             (allowed: a-zA-Z0-9 . - _)"
        ));
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_hash_trims_and_bounds_values() {
        assert_eq!(validate_commit_hash(None).unwrap(), None);
        assert_eq!(validate_commit_hash(Some("")).unwrap(), None);
        assert_eq!(validate_commit_hash(Some("   \t\n ")).unwrap(), None);
        assert_eq!(
            validate_commit_hash(Some("  abc1234  ")).unwrap(),
            Some("abc1234")
        );
        assert!(validate_commit_hash(Some("abc 123")).is_err());
        assert!(validate_commit_hash(Some("abc\n123")).is_err());
        let exact = "a".repeat(MAX_COMMIT_HASH_BYTES);
        assert_eq!(
            validate_commit_hash(Some(&exact)).unwrap(),
            Some(exact.as_str())
        );
        let too_long = "a".repeat(MAX_COMMIT_HASH_BYTES + 1);
        assert!(validate_commit_hash(Some(&too_long))
            .unwrap_err()
            .contains("too large"));
    }

    #[test]
    fn bounded_text_rejects_blank_and_oversized_values() {
        assert!(validate_bounded_text("  ", "title", 10).is_err());
        assert!(validate_bounded_text("12345678901", "title", 10).is_err());
        assert!(validate_bounded_text("bad\0text", "title", 10)
            .unwrap_err()
            .contains("NUL"));
        assert!(validate_bounded_text("valid", "title", 10).is_ok());
    }

    /// The cap is bytes, not chars. A producer that truncates to
    /// `MAX_TITLE_BYTES` *characters* ships an oversized title the moment the
    /// title carries any multi-byte codepoint — which is what dark-filed a client host's
    /// nightly sweep for 5 days (handoff `01a0206b`). The rejection must say
    /// so in bytes, or the caller cannot tell why 200 "characters" failed.
    #[test]
    fn bounded_text_counts_bytes_not_chars_and_says_so() {
        // Exactly at the cap in bytes.
        let ascii_max = "A".repeat(MAX_TITLE_BYTES);
        assert!(validate_bounded_text(&ascii_max, "title", MAX_TITLE_BYTES).is_ok());

        // 200 chars, 202 bytes: one em dash (U+2014, 3 bytes) pushes it over.
        let with_em_dash = format!("{}\u{2014}", "A".repeat(MAX_TITLE_BYTES - 1));
        assert_eq!(with_em_dash.chars().count(), MAX_TITLE_BYTES);
        assert_eq!(with_em_dash.len(), MAX_TITLE_BYTES + 2);

        let err = validate_bounded_text(&with_em_dash, "title", MAX_TITLE_BYTES).unwrap_err();
        assert!(err.contains("title"), "must name the field: {err}");
        assert!(err.contains("bytes"), "must name the unit: {err}");
        assert!(err.contains("202"), "must report the actual size: {err}");
        assert!(err.contains("200"), "must report the limit: {err}");
    }

    #[test]
    fn context_requires_a_bounded_object() {
        assert!(validate_context(&serde_json::json!(["not", "object"])).is_err());
        assert!(validate_context(&serde_json::json!({"key": "value"})).is_ok());
        assert!(
            validate_context(&serde_json::json!({"nested": ["ok", "bad\0val"]}))
                .unwrap_err()
                .contains("NUL")
        );
        assert!(validate_context(&serde_json::json!({"bad\0key": "val"}))
            .unwrap_err()
            .contains("NUL"));
        assert!(
            validate_context(&serde_json::json!({"body": "x".repeat(MAX_CONTEXT_BYTES)})).is_err()
        );
    }

    #[test]
    fn search_query_rejects_nul_and_oversized_values() {
        assert!(validate_search_query("backup status").is_ok());
        assert!(validate_search_query("bad\0query")
            .unwrap_err()
            .contains("NUL"));
        let max = "a".repeat(MAX_SEARCH_QUERY_BYTES);
        assert!(validate_search_query(&max).is_ok());
        let too_long = "a".repeat(MAX_SEARCH_QUERY_BYTES + 1);
        assert!(validate_search_query(&too_long)
            .unwrap_err()
            .contains("too large"));
    }

    // validate_option

    #[test]
    fn validate_option_none_is_ok() {
        assert!(validate_option(None, "priority", HANDOFF_PRIORITIES).is_ok());
    }

    #[test]
    fn validate_option_valid_value() {
        assert!(validate_option(Some("high"), "priority", HANDOFF_PRIORITIES).is_ok());
    }

    #[test]
    fn validate_option_case_insensitive() {
        assert!(validate_option(Some("HIGH"), "priority", HANDOFF_PRIORITIES).is_ok());
        assert!(validate_option(Some("Critical"), "priority", HANDOFF_PRIORITIES).is_ok());
    }

    #[test]
    fn validate_option_invalid_value() {
        let result = validate_option(Some("extreme"), "priority", HANDOFF_PRIORITIES);
        assert!(result.is_err());
        let msg = result.unwrap_err();
        assert!(msg.contains("extreme"));
        assert!(msg.contains("priority"));
        assert!(msg.contains("low, normal, high, critical"));
    }

    // validate_required

    #[test]
    fn validate_required_valid() {
        assert!(validate_required("pending", "status", HANDOFF_STATUSES).is_ok());
        assert!(validate_required("completed", "status", HANDOFF_STATUSES).is_ok());
    }

    #[test]
    fn validate_required_case_insensitive() {
        assert!(validate_required("PENDING", "status", HANDOFF_STATUSES).is_ok());
    }

    #[test]
    fn validate_required_invalid() {
        let result = validate_required("archived", "status", HANDOFF_STATUSES);
        assert!(result.is_err());
        let msg = result.unwrap_err();
        assert!(msg.contains("archived"));
    }

    // All enum constants are self-consistent

    #[test]
    fn all_handoff_statuses_valid() {
        for s in HANDOFF_STATUSES {
            assert!(validate_required(s, "status", HANDOFF_STATUSES).is_ok());
        }
        for s in LIST_HANDOFF_STATUSES {
            assert!(validate_option(Some(s), "status", LIST_HANDOFF_STATUSES).is_ok());
        }
    }

    #[test]
    fn all_handoff_priorities_valid() {
        for p in HANDOFF_PRIORITIES {
            assert!(validate_required(p, "priority", HANDOFF_PRIORITIES).is_ok());
        }
    }

    #[test]
    fn all_handoff_categories_valid() {
        for c in HANDOFF_CATEGORIES {
            assert!(validate_required(c, "category", HANDOFF_CATEGORIES).is_ok());
        }
    }

    #[test]
    fn all_briefing_types_valid() {
        for t in BRIEFING_TYPES {
            assert!(validate_required(t, "type", BRIEFING_TYPES).is_ok());
        }
    }

    // deserialize_flexible_i64

    #[derive(Debug, serde::Deserialize)]
    struct TestLimit {
        #[serde(default, deserialize_with = "super::deserialize_flexible_i64")]
        limit: Option<i64>,
    }

    #[test]
    fn flexible_i64_from_number() {
        let v: TestLimit = serde_json::from_str(r#"{"limit": 50}"#).unwrap();
        assert_eq!(v.limit, Some(50));
    }

    #[test]
    fn flexible_i64_from_string() {
        let v: TestLimit = serde_json::from_str(r#"{"limit": "50"}"#).unwrap();
        assert_eq!(v.limit, Some(50));
    }

    #[test]
    fn flexible_i64_null() {
        let v: TestLimit = serde_json::from_str(r#"{"limit": null}"#).unwrap();
        assert_eq!(v.limit, None);
    }

    #[test]
    fn flexible_i64_missing() {
        let v: TestLimit = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(v.limit, None);
    }

    #[test]
    fn flexible_i64_invalid_string() {
        let result: Result<TestLimit, _> = serde_json::from_str(r#"{"limit": "abc"}"#);
        assert!(result.is_err());
    }

    // validate_agent_name

    #[test]
    fn agent_name_accepts_fleet_slugs() {
        assert_eq!(
            validate_agent_name("Claude-Laptop").unwrap(),
            "Claude-Laptop"
        );
        assert_eq!(validate_agent_name("Claude-Cloud").unwrap(), "Claude-Cloud");
        assert_eq!(
            validate_agent_name("Claude-Buildbox").unwrap(),
            "Claude-Buildbox"
        );
        assert_eq!(
            validate_agent_name("Claude-Office").unwrap(),
            "Claude-Office"
        );
    }

    #[test]
    fn agent_name_accepts_legacy_cc_values() {
        assert_eq!(validate_agent_name("CC-Laptop").unwrap(), "CC-Laptop");
        assert_eq!(validate_agent_name("CC-Cloud").unwrap(), "CC-Cloud");
    }

    #[test]
    fn agent_name_accepts_freeform_slugs() {
        assert_eq!(
            validate_agent_name("Codex-Buildbox").unwrap(),
            "Codex-Buildbox"
        );
        assert_eq!(
            validate_agent_name("Gemini-Laptop").unwrap(),
            "Gemini-Laptop"
        );
        assert_eq!(
            validate_agent_name("codex-buildbox").unwrap(),
            "codex-buildbox"
        );
        assert_eq!(
            validate_agent_name("opencode_local").unwrap(),
            "opencode_local"
        );
        assert_eq!(
            validate_agent_name("com.anthropic.claude").unwrap(),
            "com.anthropic.claude"
        );
        assert_eq!(validate_agent_name("agent-123").unwrap(), "agent-123");
    }

    #[test]
    fn agent_name_trims_whitespace() {
        assert_eq!(
            validate_agent_name("  Claude-Laptop\n").unwrap(),
            "Claude-Laptop"
        );
        assert_eq!(
            validate_agent_name("\tCodex-Buildbox ").unwrap(),
            "Codex-Buildbox"
        );
    }

    #[test]
    fn agent_name_rejects_empty() {
        assert!(validate_agent_name("").is_err());
        assert!(validate_agent_name("   ").is_err());
        assert!(validate_agent_name("\t\n").is_err());
    }

    #[test]
    fn agent_name_rejects_oversized() {
        let long = "a".repeat(81);
        let err = validate_agent_name(&long).unwrap_err();
        assert!(err.contains("too long"));
        // 80 is the max — exactly 80 should pass.
        let max = "a".repeat(80);
        assert!(validate_agent_name(&max).is_ok());
    }

    #[test]
    fn agent_name_rejects_invalid_chars() {
        assert!(validate_agent_name("agent name").is_err()); // space
        assert!(validate_agent_name("agent/path").is_err()); // slash
        assert!(validate_agent_name("agent@host").is_err()); // at
        assert!(validate_agent_name("agent\nnewline").is_err());
        assert!(validate_agent_name("agent\u{00e9}").is_err()); // non-ASCII
    }
}
