//! REST API endpoints for ops-brain.
//!
//! These provide simple HTTP access to ops-brain data without requiring
//! MCP protocol negotiation. Protected by the same bearer auth middleware.

use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Query, State,
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Deserialize;
use sqlx::PgPool;
use std::sync::Arc;

use crate::auth::CallerClass;
use crate::tools::briefings;
use crate::validation::{
    validate_agent_name, validate_bounded_text, validate_context, validate_option,
    HANDOFF_CATEGORIES, HANDOFF_PRIORITIES, MAX_BODY_BYTES, MAX_TITLE_BYTES,
};

/// Shared state for REST API handlers.
#[derive(Clone)]
pub struct ApiState {
    pub pool: PgPool,
}

/// GET /ready — dependency readiness without exposing database details.
/// Liveness remains `/health`; this endpoint turns 503 whenever PostgreSQL is
/// unavailable so monitors can distinguish a process from a usable bus.
pub async fn ready(State(state): State<Arc<ApiState>>) -> StatusCode {
    match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.pool)
        .await
    {
        Ok(1) => StatusCode::OK,
        Ok(_) | Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

// ===== Machine ingestion: POST /api/handoff =====

/// Top-level keys of the machine-context convention v1. Unknown keys are
/// warned about, never rejected — the contract is documented in
/// `docs/machine-callers.md` and versioned by the `v` field.
const CONTEXT_V1_KEYS: &[&str] = &[
    "v",
    "source",
    "check",
    "verdict",
    "observed_at",
    "evidence_ref",
    "metrics",
];
const CONTEXT_VERDICTS: &[&str] = &["PASS", "WARN", "FAIL", "UNKNOWN"];

const MAX_DEDUPE_KEY_CHARS: usize = 200;

#[derive(Debug, Deserialize)]
pub struct CreateHandoffRequest {
    /// Required for main-bearer callers. Machine callers get theirs from the
    /// token binding — supplying a *different* value is a 400.
    pub from_agent: Option<String>,
    /// Required on the REST ingestion path (machine callers are also checked
    /// against the token's agent allowlist).
    pub to_agent: Option<String>,
    pub priority: Option<String>,
    pub category: Option<String>,
    pub title: String,
    pub body: String,
    pub context: Option<serde_json::Value>,
    /// Idempotency key for recurring producers. While a handoff with this
    /// key is open, repeat POSTs no-op into a repeat_count bump.
    pub dedupe_key: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct CreateHandoffResponse {
    pub id: String,
    pub status: String,
    /// True when the POST was suppressed into an existing open handoff
    /// holding the same dedupe_key.
    pub deduplicated: bool,
    /// Suppressed-duplicate count on the returned row (0 = filed once).
    pub repeat_count: i32,
    /// Lenient-validation notes (unknown context keys etc.). Never fatal.
    pub warnings: Vec<String>,
}

/// JSON body of a REST error.
///
/// `field` is set whenever the rejection is attributable to one input field,
/// so a producer can branch on it without parsing prose.
#[derive(Debug, serde::Serialize)]
pub struct ApiErrorBody {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// Error type for the REST surface, rendered as JSON.
///
/// Rejections used to render as bare `text/plain` while success rendered as
/// JSON. A producer that parses every response as JSON drops that text body on
/// the floor, so a 400 that *did* name its field and its limit arrived looking
/// like a bodyless one — that is how a one-line client bug went 5 days as a
/// dark backup dead-man on a client host (handoff `01a0206b`, measured against
/// production 2026-08-20). Errors now match the content-type of success.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: ApiErrorBody,
}

impl ApiError {
    pub fn new(status: StatusCode, error: impl Into<String>) -> Self {
        Self {
            status,
            body: ApiErrorBody {
                error: error.into(),
                field: None,
            },
        }
    }

    /// Attribute this rejection to a named input field.
    pub fn field(mut self, field: impl Into<String>) -> Self {
        self.body.field = Some(field.into());
        self
    }

    pub fn bad_request(error: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, error)
    }

    pub fn forbidden(error: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, error)
    }

    pub fn internal(error: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

fn bad_request(msg: impl Into<String>) -> ApiError {
    ApiError::bad_request(msg)
}

fn validate_dedupe_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_DEDUPE_KEY_CHARS {
        return Err(format!(
            "dedupe_key must be 1–{MAX_DEDUPE_KEY_CHARS} chars, got {}",
            key.len()
        ));
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
    {
        return Err(format!(
            "dedupe_key '{key}' contains invalid characters (allowed: a-zA-Z0-9 . - _ /)"
        ));
    }
    Ok(())
}

/// Lenient context-convention check: reject only structural problems
/// (non-object), warn on everything else. The producer sees the warnings in
/// the response; nothing is dropped.
fn check_context(context: &serde_json::Value) -> Result<Vec<String>, String> {
    validate_context(context)?;
    let Some(obj) = context.as_object() else {
        return Err("context must be a JSON object when present".to_string());
    };
    let mut warnings = Vec::new();
    for key in obj.keys() {
        if !CONTEXT_V1_KEYS.contains(&key.as_str()) {
            warnings.push(format!(
                "context key '{key}' is not part of convention v1 (kept as-is; \
                 see docs/machine-callers.md)"
            ));
        }
    }
    if let Some(v) = obj.get("verdict").and_then(|v| v.as_str()) {
        if !CONTEXT_VERDICTS.contains(&v) {
            warnings.push(format!(
                "context.verdict '{v}' is not one of {}",
                CONTEXT_VERDICTS.join("|")
            ));
        }
    }
    Ok(warnings)
}

/// POST /api/handoff — file a handoff from a non-interactive caller.
///
/// `origin` is stamped `machine` unconditionally: this is the machine
/// ingestion path regardless of which credential reached it. Interactive
/// agents file through the MCP `create_handoff` tool (`origin = agent`).
pub async fn create_handoff(
    State(state): State<Arc<ApiState>>,
    Extension(caller): Extension<CallerClass>,
    payload: Result<Json<CreateHandoffRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CreateHandoffResponse>), ApiError> {
    // A malformed or incomplete body is rejected by the extractor before any
    // handler code runs; surface it in the same envelope as everything else so
    // a missing required field is as diagnosable as an oversized one.
    let Json(req) = payload.map_err(|e| ApiError::bad_request(e.body_text()))?;

    // Resolve identity from the caller class.
    let from_agent = match &caller {
        CallerClass::Machine(token) => {
            if let Some(claimed) = req.from_agent.as_deref() {
                if !claimed.trim().eq_ignore_ascii_case(&token.from_agent) {
                    return Err(bad_request(format!(
                        "from_agent '{claimed}' does not match this token's binding — omit the \
                         field; the token IS the identity"
                    ))
                    .field("from_agent"));
                }
            }
            token.from_agent.clone()
        }
        CallerClass::Full => {
            let claimed = req
                .from_agent
                .as_deref()
                .ok_or_else(|| bad_request("from_agent is required").field("from_agent"))?;
            validate_agent_name(claimed)
                .map_err(|e| bad_request(e).field("from_agent"))?
                .to_string()
        }
        // Agent tokens are 403'd at the middleware before reaching any /api
        // route; this arm is defense-in-depth if that ever regresses. Interactive
        // agents file through the MCP create_handoff tool, not REST ingestion.
        CallerClass::Agent(_) => {
            return Err(ApiError::forbidden(
                "per-agent tokens use the MCP create_handoff tool, not the REST ingestion path",
            ));
        }
    };

    // Routing scope.
    let to_agent = match (&caller, req.to_agent.as_deref()) {
        (CallerClass::Machine(_), None) => {
            return Err(bad_request(
                "to_agent is required for machine-filed handoffs (no open filings)",
            )
            .field("to_agent"));
        }
        (CallerClass::Machine(token), Some(to)) => {
            let to = validate_agent_name(to).map_err(|e| bad_request(e).field("to_agent"))?;
            if !token.allows_agent(to) {
                return Err(ApiError::forbidden(format!(
                    "this token may not file handoffs to '{to}'"
                ))
                .field("to_agent"));
            }
            to.to_string()
        }
        (CallerClass::Full, Some(to)) => validate_agent_name(to)
            .map_err(|e| bad_request(e).field("to_agent"))?
            .to_string(),
        (CallerClass::Full, None) => {
            return Err(
                bad_request("to_agent is required on the REST ingestion path").field("to_agent"),
            );
        }
        // An Agent caller already returned Err in the from_agent match above
        // (and is 403'd at the middleware before that), so this is unreachable
        // today — but return a graceful 403 rather than panic if a future
        // refactor ever lets an agent caller through.
        (CallerClass::Agent(_), _) => {
            return Err(ApiError::forbidden(
                "per-agent tokens use the MCP surface, not the REST ingestion path",
            ));
        }
    };

    validate_option(req.priority.as_deref(), "priority", HANDOFF_PRIORITIES)
        .map_err(|e| bad_request(e).field("priority"))?;
    validate_option(req.category.as_deref(), "category", HANDOFF_CATEGORIES)
        .map_err(|e| bad_request(e).field("category"))?;
    let priority = req.priority.as_deref().unwrap_or("normal").to_lowercase();
    let category = req.category.as_deref().unwrap_or("action").to_lowercase();

    validate_bounded_text(&req.title, "title", MAX_TITLE_BYTES)
        .map_err(|e| bad_request(e).field("title"))?;
    validate_bounded_text(&req.body, "body", MAX_BODY_BYTES)
        .map_err(|e| bad_request(e).field("body"))?;
    if let Some(key) = req.dedupe_key.as_deref() {
        validate_dedupe_key(key).map_err(|e| bad_request(e).field("dedupe_key"))?;
        if category != "action" {
            return Err(bad_request(
                "dedupe_key is only supported for category 'action' \
                 (notify handoffs are never completed and cannot release a key)",
            )
            .field("dedupe_key"));
        }
    }

    let warnings = match req.context.as_ref() {
        Some(ctx) => check_context(ctx).map_err(|e| bad_request(e).field("context"))?,
        None => Vec::new(),
    };

    let handoff = crate::repo::handoff_repo::create_machine_handoff(
        &state.pool,
        &from_agent,
        &to_agent,
        &priority,
        &category,
        &req.title,
        &req.body,
        req.context.as_ref(),
        req.dedupe_key.as_deref(),
    )
    .await
    .map_err(|e| ApiError::internal(format!("DB error: {e}")))?;

    // The upsert returns the pre-existing row on dedupe suppression; a fresh
    // insert always carries repeat_count 0 and the id we just minted — so a
    // bumped repeat_count is the reliable dedupe signal.
    let deduplicated = handoff.repeat_count > 0;
    tracing::info!(
        from_agent = %from_agent,
        to_agent = %to_agent,
        id = %handoff.id,
        deduplicated,
        repeat_count = handoff.repeat_count,
        "machine-filed handoff"
    );

    let status = if deduplicated {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        Json(CreateHandoffResponse {
            id: handoff.id.to_string(),
            status: handoff.status,
            deduplicated,
            repeat_count: handoff.repeat_count,
            warnings,
        }),
    ))
}

// ===== Wake poll: GET /api/pending =====

#[derive(Debug, Deserialize)]
pub struct PendingQuery {
    /// Agent whose open action queue to poll.
    pub agent: String,
    /// Optional ISO-8601 cursor: only items with `updated_at` after this
    /// instant (dedupe bumps re-surface a still-firing monitor).
    pub since: Option<String>,
    pub limit: Option<i64>,
}

/// Trimmed item shape for the poll — deliberately body-free so a 5-minute
/// cadence stays a few hundred bytes. Agents fetch full bodies over MCP
/// once awake.
#[derive(Debug, serde::Serialize)]
pub struct PendingItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub priority: String,
    pub category: String,
    pub origin: String,
    pub from_agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dedupe_key: Option<String>,
    pub repeat_count: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, serde::Serialize)]
pub struct PendingResponse {
    pub count: usize,
    /// Effective page size after enforcing the supported 1..=200 range.
    pub limit: i64,
    /// True when the caller's requested limit was outside 1..=200.
    pub limit_clamped: bool,
    /// True when at least one matching row exists beyond this page.
    pub has_more: bool,
    pub items: Vec<PendingItem>,
}

/// GET /api/pending?agent=X&since=ISO — open action handoffs for an agent,
/// cheap enough for dumb local schedulers to poll on a short interval.
pub async fn list_pending(
    State(state): State<Arc<ApiState>>,
    Extension(caller): Extension<CallerClass>,
    query: Result<Query<PendingQuery>, QueryRejection>,
) -> Result<Json<PendingResponse>, ApiError> {
    if let CallerClass::Agent(_) = &caller {
        return Err(ApiError::forbidden(
            "per-agent tokens use the MCP surface, not the REST ingestion path",
        ));
    }

    // Surface malformed or incomplete query strings in the same JSON error
    // envelope as every other REST rejection (never Axum's bare text/plain).
    let Query(q) = query.map_err(|e| ApiError::bad_request(e.body_text()))?;

    let agent = validate_agent_name(&q.agent).map_err(|e| bad_request(e).field("agent"))?;

    if let CallerClass::Machine(token) = &caller {
        if !token.allows_agent(agent) {
            return Err(ApiError::forbidden(format!(
                "this token may not poll the queue of '{agent}'"
            ))
            .field("agent"));
        }
    }

    let since = match q.since.as_deref() {
        Some(raw) => Some(
            chrono::DateTime::parse_from_rfc3339(raw)
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .map_err(|e| {
                    bad_request(format!("invalid since timestamp '{raw}': {e}")).field("since")
                })?,
        ),
        None => None,
    };
    let page = crate::pagination::PageRequest::new(q.limit, 50);

    let mut handoffs = crate::repo::handoff_repo::list_pending_for_agent(
        &state.pool,
        agent,
        since,
        page.fetch_limit(),
    )
    .await
    .map_err(|e| ApiError::internal(format!("DB error: {e}")))?;
    let has_more = page.trim(&mut handoffs);

    let items: Vec<PendingItem> = handoffs
        .into_iter()
        .map(|h| PendingItem {
            id: h.id.to_string(),
            title: h.title,
            status: h.status,
            priority: h.priority,
            category: h.category,
            origin: h.origin,
            from_agent: h.from_agent,
            in_reply_to: h.in_reply_to.map(|id| id.to_string()),
            dedupe_key: h.dedupe_key,
            repeat_count: h.repeat_count,
            created_at: h.created_at,
            updated_at: h.updated_at,
        })
        .collect();

    Ok(Json(PendingResponse {
        count: items.len(),
        limit: page.limit,
        limit_clamped: page.limit_clamped,
        has_more,
        items,
    }))
}

#[derive(Debug, Deserialize)]
pub struct GenerateBriefingRequest {
    /// "daily" or "weekly"
    #[serde(rename = "type")]
    pub briefing_type: String,
    /// Slug whose open queue fills the briefing's "waiting on you" section.
    /// Optional: existing callers send only `type` and get
    /// `briefings::DEFAULT_OPERATOR`.
    #[serde(default)]
    pub operator: Option<String>,
}

/// POST /api/briefing — generate and return an operational briefing. Thin HTTP
/// wrapper over `tools::briefings::generate_briefing_inner`; briefings are
/// fleet-wide (client scoping was removed).
pub async fn generate_briefing(
    State(state): State<Arc<ApiState>>,
    payload: Result<Json<GenerateBriefingRequest>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(req) = payload.map_err(|e| ApiError::bad_request(e.body_text()))?;

    let briefing_type = req.briefing_type.to_lowercase();
    if !crate::validation::BRIEFING_TYPES.contains(&briefing_type.as_str()) {
        return Err(bad_request(format!(
            "Invalid type: '{}'. Use 'daily' or 'weekly'.",
            req.briefing_type
        ))
        .field("type"));
    }

    // A malformed operator slug is the caller's mistake, not a server fault:
    // reject it at the edge rather than letting it fall through to a query
    // that quietly matches nothing and reports an empty queue as good news.
    let operator = match req.operator.as_deref() {
        Some(raw) => validate_agent_name(raw).map_err(|e| bad_request(e).field("operator"))?,
        None => briefings::DEFAULT_OPERATOR,
    };

    match briefings::generate_briefing_inner(&state.pool, &briefing_type, operator).await {
        Ok(data) => Ok(Json(data)),
        Err(e) => Err(ApiError::internal(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn render(err: ApiError) -> (StatusCode, serde_json::Value) {
        let resp = err.into_response();
        let status = resp.status();
        let ct = resp
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        assert!(
            ct.starts_with("application/json"),
            "errors must match the content-type of success, got {ct:?}"
        );
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn error_renders_as_json_naming_the_field() {
        let (status, body) =
            render(ApiError::bad_request("title too large (204 bytes, max 200)").field("title"))
                .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "title too large (204 bytes, max 200)");
        assert_eq!(body["field"], "title");
    }

    #[tokio::test]
    async fn error_omits_field_when_unattributable() {
        let (status, body) = render(ApiError::forbidden("nope")).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "nope");
        assert!(
            body.get("field").is_none(),
            "field must be omitted, not null, when the rejection is not attributable"
        );
    }

    #[tokio::test]
    async fn error_preserves_status() {
        let (status, _) = render(ApiError::internal("DB error: boom")).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }
}
