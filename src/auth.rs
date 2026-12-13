use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};

use crate::api::ApiError;
use std::sync::Arc;

/// Constant-time token comparison to prevent timing attacks.
///
/// An empty `expected` never matches: a blank configured secret must not
/// turn `Authorization: Bearer ` (empty credential) into a valid login.
pub fn validate_token(token: &str, expected: &str) -> bool {
    if expected.is_empty() || token.len() != expected.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in token.as_bytes().iter().zip(expected.as_bytes().iter()) {
        diff |= core::hint::black_box(a ^ b);
    }
    core::hint::black_box(diff) == 0
}

/// A scoped credential for non-interactive callers (monitors, cron sweeps,
/// wake shims). Machine tokens can reach exactly two endpoints — the REST
/// ingestion path and the pending poll — never `/mcp` or the rest of `/api`.
// Unknown keys abort startup: a misspelled field must never silently default.
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineToken {
    /// The bearer secret. Distinct from the main auth token by construction
    /// (validated at parse time).
    pub token: String,
    /// The `from_agent` stamped on every handoff this token files. Callers
    /// cannot override it — the binding IS the identity.
    pub from_agent: String,
    /// Informational client scope, recorded in logs for audit. Routing
    /// enforcement is `agents` (handoffs carry no client column).
    #[serde(default)]
    pub client: Option<String>,
    /// Agents this token may file handoffs to (`POST /api/handoff` to_agent)
    /// and poll pending queues for (`GET /api/pending` agent). Matched
    /// case-insensitively. Must be non-empty — there is no wildcard.
    #[serde(default)]
    pub agents: Vec<String>,
    /// Granted scopes: "create" (POST /api/handoff), "read" (GET /api/pending).
    #[serde(default)]
    pub scopes: Vec<String>,
}

/// Redacts the bearer secret. These structs land in request extensions (and,
/// for agent tokens, in rmcp's tool-call `Parts`), so a stray `?token`/`?ext`
/// debug log must never spill the credential.
impl std::fmt::Debug for MachineToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MachineToken")
            .field("token", &"<redacted>")
            .field("from_agent", &self.from_agent)
            .field("client", &self.client)
            .field("agents", &self.agents)
            .field("scopes", &self.scopes)
            .finish()
    }
}

impl MachineToken {
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }

    /// Case-insensitive membership check against the token's agent allowlist.
    pub fn allows_agent(&self, agent: &str) -> bool {
        self.agents.iter().any(|a| a.eq_ignore_ascii_case(agent))
    }
}

pub const MACHINE_SCOPES: &[&str] = &["create", "read"];

/// Minimum minted-token length. These are generated secrets, not passwords —
/// anything short enough to brute-force is a config error.
pub(crate) const MIN_TOKEN_LEN: usize = 32;

fn validate_bearer_secret(secret: &str, label: &str) -> Result<(), String> {
    if secret.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!(
            "{label} cannot contain whitespace or control characters"
        ));
    }
    if secret.len() < MIN_TOKEN_LEN {
        return Err(format!(
            "{label} is too short ({} chars, min {MIN_TOKEN_LEN})",
            secret.len()
        ));
    }
    Ok(())
}

/// Validate `OPS_BRAIN_AUTH_TOKEN`. Blank and missing both return `Ok(None)`
/// so the caller decides between aborting and `--dev-no-auth`. Any non-blank
/// value must meet `MIN_TOKEN_LEN`, matching agent, machine and reader tokens.
pub fn validate_main_token(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(trimmed) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    validate_bearer_secret(trimmed, "OPS_BRAIN_AUTH_TOKEN")?;
    Ok(Some(trimmed.to_string()))
}

/// Parse and validate the `OPS_BRAIN_MACHINE_TOKENS` JSON config.
///
/// Fails fast (startup abort) on any invalid entry: a half-valid token list
/// silently dropping entries would read as "monitor wired up" while its
/// filings 401.
pub fn parse_machine_tokens(
    raw: Option<&str>,
    main_token: Option<&str>,
) -> Result<Vec<MachineToken>, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };

    let mut tokens: Vec<MachineToken> = serde_json::from_str(raw)
        .map_err(|e| format!("OPS_BRAIN_MACHINE_TOKENS is not a valid JSON array: {e}"))?;

    for (i, t) in tokens.iter_mut().enumerate() {
        validate_bearer_secret(&t.token, &format!("machine token [{i}]"))?;
        if let Some(main) = main_token {
            if t.token == main {
                return Err(format!(
                    "machine token [{i}] equals OPS_BRAIN_AUTH_TOKEN — machine tokens must be \
                     distinct secrets with a smaller blast radius"
                ));
            }
        }
        // Store normalized (trimmed) slugs so padded config entries cannot
        // silently fail allowlist checks or stamp whitespace into handoffs.
        t.from_agent = crate::validation::validate_agent_name(&t.from_agent)
            .map_err(|e| format!("machine token [{i}] from_agent: {e}"))?
            .to_string();
        if t.agents.is_empty() {
            return Err(format!(
                "machine token [{i}] ('{}') has an empty agents allowlist — list the agents it \
                 may file to / poll for explicitly; there is no wildcard",
                t.from_agent
            ));
        }
        for a in &mut t.agents {
            *a = crate::validation::validate_agent_name(a)
                .map_err(|e| format!("machine token [{i}] agents: {e}"))?
                .to_string();
        }
        if t.scopes.is_empty() {
            return Err(format!(
                "machine token [{i}] ('{}') has no scopes — grant \"create\" and/or \"read\"",
                t.from_agent
            ));
        }
        for s in &t.scopes {
            if !MACHINE_SCOPES.contains(&s.as_str()) {
                return Err(format!(
                    "machine token [{i}] has unknown scope '{s}' (valid: {})",
                    MACHINE_SCOPES.join(", ")
                ));
            }
        }
    }

    // Duplicate secrets would make the first-match lookup ambiguous.
    for i in 0..tokens.len() {
        for j in (i + 1)..tokens.len() {
            if tokens[i].token == tokens[j].token {
                return Err(format!(
                    "machine tokens [{i}] and [{j}] share the same secret — mint one per machine"
                ));
            }
        }
    }

    Ok(tokens)
}

/// A per-agent credential for interactive sessions. Where a machine token is
/// REST-only and never reaches `/mcp`, an agent token reaches only MCP — with
/// its identity bound server-side. Write
/// tools (`create_handoff`, `accept_handoff`) reject a mismatching claimed
/// identity, so the bus gains a sender guarantee the single shared main bearer
/// never had: a slug cannot appear on the bus without a token the operator
/// minted for it, and one exposure rotates one host, not the fleet.
// Unknown keys abort startup: a misspelled `exclude_client_data` would
// otherwise default to false and leave the agent unrestricted with no sign.
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentToken {
    /// The bearer secret. Distinct from the main token and every machine token
    /// by construction (validated at parse time).
    pub token: String,
    /// The agent identity this token is locked to. Every MCP write filed on
    /// this token must claim this slug (case-insensitive); reads that query a
    /// different slug are served but warn-logged as an anomaly. Normalized
    /// (trimmed) at parse time so it matches the trimmed claimed identity.
    pub from_agent: String,
    /// Informational client scope, recorded in logs for audit. Not enforced
    /// on MCP calls.
    #[serde(default)]
    pub client: Option<String>,
    /// Keep this agent out of the rest of the fleet's traffic. The token then
    /// reads and acts on only the handoffs it sent or received. Enforced in
    /// the queries themselves, so nothing outside the boundary reaches the
    /// response. For agents whose vendor is not cleared to hold client data.
    #[serde(default)]
    pub exclude_client_data: bool,
}

/// Redacts the bearer secret — this struct flows into rmcp's tool-call `Parts`.
impl std::fmt::Debug for AgentToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentToken")
            .field("token", &"<redacted>")
            .field("from_agent", &self.from_agent)
            .field("client", &self.client)
            .field("exclude_client_data", &self.exclude_client_data)
            .finish()
    }
}

impl AgentToken {
    /// One startup-log line per token (never the secret). It names the
    /// exclusion flag, because the log is how the operator confirms the flag
    /// took effect.
    pub fn binding_summary(&self) -> String {
        format!(
            "{} (client={}, exclude_client_data={})",
            self.from_agent,
            self.client.as_deref().unwrap_or("-"),
            self.exclude_client_data
        )
    }
}

/// Parse and validate the `OPS_BRAIN_AGENT_TOKENS` JSON config.
///
/// Fails fast (startup abort) on any invalid entry — a silently dropped agent
/// token would read as "identity enforced" while that agent still files
/// unbound. Every secret is cross-checked against the main token and all
/// machine tokens: a secret shared across classes would make the bearer_auth
/// first-match scan ambiguous and blur the blast-radius boundary the classes
/// exist to draw.
pub fn parse_agent_tokens(
    raw: Option<&str>,
    main_token: Option<&str>,
    machine_tokens: &[MachineToken],
) -> Result<Vec<AgentToken>, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };

    let mut tokens: Vec<AgentToken> = serde_json::from_str(raw)
        .map_err(|e| format!("OPS_BRAIN_AGENT_TOKENS is not a valid JSON array: {e}"))?;

    for (i, t) in tokens.iter_mut().enumerate() {
        validate_bearer_secret(&t.token, &format!("agent token [{i}]"))?;
        if let Some(main) = main_token {
            if t.token == main {
                return Err(format!(
                    "agent token [{i}] equals OPS_BRAIN_AUTH_TOKEN — tokens must be distinct \
                     secrets so one exposure rotates one host, not the fleet"
                ));
            }
        }
        for (j, m) in machine_tokens.iter().enumerate() {
            if t.token == m.token {
                return Err(format!(
                    "agent token [{i}] shares a secret with machine token [{j}] ('{}') — each \
                     credential class must be a distinct secret",
                    m.from_agent
                ));
            }
        }
        // Store the normalized (trimmed) slug: identity enforcement compares it
        // against the trimmed claimed value with no further trimming, so a
        // padded config value would otherwise lock the agent out of filing as
        // itself.
        // A trailing `-*` binds a slug family: `Grok-Bot-*` lets one token
        // write as `Grok-Bot` or any `Grok-Bot-<name>`. The base is validated
        // like any slug; `*` is legal only as that suffix.
        let raw = t.from_agent.trim();
        let (base, family) = match raw.strip_suffix("-*") {
            Some(b) => (b, true),
            None => (raw, false),
        };
        let base = crate::validation::validate_agent_name(base)
            .map_err(|e| format!("agent token [{i}] from_agent: {e}"))?;
        t.from_agent = if family {
            format!("{base}-*")
        } else {
            base.to_string()
        };
    }

    // Duplicate secrets would make the first-match lookup ambiguous.
    for i in 0..tokens.len() {
        for j in (i + 1)..tokens.len() {
            if tokens[i].token == tokens[j].token {
                return Err(format!(
                    "agent tokens [{i}] and [{j}] share the same secret — mint one per agent"
                ));
            }
        }
    }

    Ok(tokens)
}

/// Whether `slug` falls under a token binding. A plain binding matches its
/// slug case-insensitively; a `<base>-*` family binding matches `<base>` and
/// any `<base>-<suffix>`. Mirrors `repo::party_clause` in SQL.
pub fn slug_matches(binding: &str, slug: &str) -> bool {
    match binding.strip_suffix("-*") {
        None => binding.eq_ignore_ascii_case(slug),
        Some(base) => {
            if slug.eq_ignore_ascii_case(base) {
                return true;
            }
            let (b, s) = (base.to_ascii_lowercase(), slug.to_ascii_lowercase());
            s.len() > b.len() + 1 && s.starts_with(&b) && s.as_bytes()[b.len()] == b'-'
        }
    }
}

/// Enforce a write tool's claimed identity against the caller's server-bound
/// agent, if any.
///
/// - `bound = None` (main bearer, or stdio/dev where no HTTP auth ran) → always
///   `Ok`; unbound callers keep the pre-tokens behavior. On the public HTTP
///   listener every authenticated request carries a class, so `None` here only
///   arises in trusted-local contexts.
/// - `bound = Some(id)` and the claim matches (case-insensitive, or a member of a `-*` family) → `Ok`.
/// - `bound = Some(id)` and the claim differs → rejected: a per-agent token may
///   only write as the slug it was minted for.
pub fn check_bound_identity(bound: Option<&str>, claimed: &str) -> Result<(), String> {
    check_bound_identity_with_hint(bound, claimed, false)
}

/// Like [`check_bound_identity`], but lets callers where omitting the identity
/// field is legal (such as `accept_handoff` on a fixed token) include the
/// `(or omit it)` hint without misleading callers where the field is required
/// or where a family token (`<base>-*`) requires a concrete member slug.
pub fn check_bound_identity_with_hint(
    bound: Option<&str>,
    claimed: &str,
    allow_omit: bool,
) -> Result<(), String> {
    match bound {
        None => Ok(()),
        Some(id) if slug_matches(id, claimed) => Ok(()),
        Some(id) => {
            if let Some(base) = id.strip_suffix("-*") {
                Err(format!(
                    "identity '{claimed}' does not match your token-bound family '{id}'. A \
                     family token may only write as '{base}' or '{base}-<Name>'."
                ))
            } else if allow_omit {
                Err(format!(
                    "identity '{claimed}' does not match your token-bound agent '{id}'. A \
                     per-agent token may only write as itself — set the field to '{id}' (or omit \
                     it)."
                ))
            } else {
                Err(format!(
                    "identity '{claimed}' does not match your token-bound agent '{id}'. A \
                     per-agent token may only write as itself — set the field to '{id}'."
                ))
            }
        }
    }
}

/// Warn-log when a bound caller queries a read tool for a *different* agent's
/// data. Reads are never blocked — cross-agent reads are legitimate during
/// triage — but "token bound to X is reading Y's queue" is an anomaly worth
/// surfacing in logs. No-op for unbound callers and for self-queries.
pub fn warn_identity_mismatch(bound: Option<&str>, queried: &str, tool: &str) {
    if let Some(id) = bound {
        if !slug_matches(id, queried) {
            tracing::warn!(
                bound = %id,
                queried = %queried,
                tool = %tool,
                "agent token queried another agent's data"
            );
        }
    }
}

/// Who is calling, resolved by the auth middleware and stored in request
/// extensions for handlers that differentiate (the machine endpoints and the
/// identity-bound interactive tools).
#[derive(Debug, Clone)]
pub enum CallerClass {
    /// Main bearer (or auth disabled in dev) — durable surfaces, unbound identity.
    Full,
    /// A machine token — scoped to the machine endpoints it was granted.
    Machine(Arc<MachineToken>),
    /// A per-agent token — reaches `/mcp` only, with a bound identity.
    Agent(Arc<AgentToken>),
}

impl CallerClass {
    /// The server-bound agent identity this caller is locked to, if any. Only
    /// a per-agent token binds an MCP identity; `Full` (main bearer / dev) and
    /// `Machine` (REST-only, never reaches `/mcp`) return `None`,
    /// meaning "no interactive identity enforcement".
    pub fn bound_agent(&self) -> Option<&str> {
        match self {
            CallerClass::Agent(t) => Some(&t.from_agent),
            CallerClass::Full | CallerClass::Machine(_) => None,
        }
    }

    /// The bound agent, if this caller's token sets `exclude_client_data`.
    /// `None` for every unrestricted caller.
    pub fn restricted_agent(&self) -> Option<&str> {
        match self {
            CallerClass::Agent(t) if t.exclude_client_data => Some(&t.from_agent),
            _ => None,
        }
    }
}

/// The data boundary a tool call reads and writes inside.
///
/// `Full` is every caller except an `exclude_client_data` agent token: all
/// handoffs. `Restricted` carries that token's bound slug and narrows the call
/// to handoffs the agent sent or received. Broadcasts are outside the boundary
/// because anyone may have written them for anyone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Visibility<'a> {
    #[default]
    Full,
    Restricted(&'a str),
}

impl<'a> Visibility<'a> {
    pub fn from_restricted(agent: Option<&'a str>) -> Self {
        agent.map_or(Visibility::Full, Visibility::Restricted)
    }

    /// The slug a handoff must name as sender or recipient, if restricted.
    pub fn party(&self) -> Option<&'a str> {
        match self {
            Visibility::Full => None,
            Visibility::Restricted(agent) => Some(agent),
        }
    }

    pub fn can_see_handoff(&self, from_agent: &str, to_agent: Option<&str>) -> bool {
        match self {
            Visibility::Full => true,
            Visibility::Restricted(agent) => {
                slug_matches(agent, from_agent)
                    || to_agent.is_some_and(|to| slug_matches(agent, to))
            }
        }
    }

    /// Restricted callers may only query their own queue: another agent's
    /// queue is exactly the fleet traffic the restriction exists to withhold.
    /// Unrestricted callers keep the warn-and-serve behavior.
    pub fn check_own_queue(&self, queried: &str) -> Result<(), String> {
        match self {
            Visibility::Restricted(agent) if !slug_matches(agent, queried) => Err(format!(
                "this token is excluded from client data and may only query its own agent \
                 '{agent}', not '{queried}'"
            )),
            _ => Ok(()),
        }
    }
}

#[derive(Clone)]
pub struct AuthState {
    pub main_token: Option<String>,
    pub machine_tokens: Arc<Vec<MachineToken>>,
    pub agent_tokens: Arc<Vec<AgentToken>>,
}

/// The (method, path) pairs a machine token may reach, and the scope each
/// requires. Everything else is 403 for machine callers.
fn required_machine_scope(method: &axum::http::Method, path: &str) -> Option<&'static str> {
    match (method.as_str(), path) {
        ("POST", "/api/handoff") => Some("create"),
        ("GET", "/api/pending") => Some("read"),
        _ => None,
    }
}

/// Extract a single `Authorization: Bearer <token>` value. Rejects duplicate
/// Authorization headers so conflicting credentials cannot blur auth decisions.
pub(crate) fn extract_bearer(headers: &HeaderMap) -> Result<Option<&str>, &'static str> {
    let mut all = headers.get_all(header::AUTHORIZATION).iter();
    let Some(first) = all.next() else {
        return Ok(None);
    };
    if all.next().is_some() {
        return Err("multiple Authorization headers are not allowed");
    }
    Ok(first.to_str().ok().and_then(|h| h.strip_prefix("Bearer ")))
}

/// Match `presented` against the configured static token classes. Constant-time
/// per comparison; secrets are unique across classes (enforced at parse time),
/// so match order is immaterial.
pub(crate) fn classify_static_token(
    state: &AuthState,
    expected_main: &str,
    presented: &str,
) -> Option<CallerClass> {
    if validate_token(presented, expected_main) {
        return Some(CallerClass::Full);
    }
    if let Some(token) = state
        .machine_tokens
        .iter()
        .find(|t| validate_token(presented, &t.token))
    {
        return Some(CallerClass::Machine(Arc::new(token.clone())));
    }
    if let Some(token) = state
        .agent_tokens
        .iter()
        .find(|t| validate_token(presented, &t.token))
    {
        return Some(CallerClass::Agent(Arc::new(token.clone())));
    }
    None
}

/// Enforce endpoint/scope rules for an already-classified static credential.
pub(crate) fn authorize_static_caller(
    caller: CallerClass,
    request: &axum::extract::Request,
) -> Result<CallerClass, ApiError> {
    match &caller {
        CallerClass::Full => Ok(caller),
        CallerClass::Machine(token) => {
            let method = request.method();
            let path = request.uri().path();
            let Some(needed) = required_machine_scope(method, path) else {
                tracing::warn!(
                    from_agent = %token.from_agent,
                    %path,
                    "machine token attempted a non-machine endpoint"
                );
                return Err(ApiError::forbidden(
                    "machine tokens may only call the REST ingestion endpoints",
                ));
            };
            if !token.has_scope(needed) {
                tracing::warn!(
                    from_agent = %token.from_agent,
                    %path,
                    scope = needed,
                    "machine token lacks required scope"
                );
                return Err(ApiError::forbidden(format!(
                    "this machine token lacks the '{needed}' scope required by this endpoint"
                )));
            }
            Ok(caller)
        }
        CallerClass::Agent(token) => {
            let path = request.uri().path();
            if path == "/mcp" || path.starts_with("/mcp/") {
                return Ok(caller);
            }
            tracing::warn!(
                from_agent = %token.from_agent,
                %path,
                "agent token attempted a non-interactive endpoint"
            );
            Err(ApiError::forbidden(
                "per-agent tokens may only call the MCP endpoint",
            ))
        }
    }
}

/// Axum middleware: validates Bearer token on all requests except public
/// liveness/readiness probes.
///
/// Main bearer → full access (CallerClass::Full). Machine token → only its
/// granted machine endpoints (CallerClass::Machine). No token configured at
/// all → dev mode, allow as Full.
///
/// Rejections carry a JSON body naming *why*. They used to be a bare
/// `StatusCode` — a genuinely bodyless 401/403, which is undiagnosable from
/// the caller's side and is why a bare 401 has to be paired with a positive
/// control before it means anything. Nothing here reveals more than the
/// presented credential already proves: the caller holds the token, so its
/// class is not a secret from them.
pub async fn bearer_auth(
    State(state): State<AuthState>,
    mut request: axum::extract::Request,
    next: Next,
) -> Result<Response, ApiError> {
    // Probes are always public and reveal only OK vs unavailable.
    if matches!(request.uri().path(), "/health" | "/ready") {
        return Ok(next.run(request).await);
    }

    // If no main token configured, allow all requests (dev mode). Machine
    // tokens without a main token would be scoped credentials on an open
    // server — pointless, so dev mode wins.
    let Some(ref expected) = state.main_token else {
        request.extensions_mut().insert(CallerClass::Full);
        return Ok(next.run(request).await);
    };

    let presented = match extract_bearer(request.headers()) {
        Ok(Some(token)) => token,
        Ok(None) => {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "missing or malformed Authorization header — expected 'Authorization: Bearer <token>'",
            ));
        }
        Err(msg) => return Err(ApiError::new(StatusCode::UNAUTHORIZED, msg)),
    };

    let Some(caller) = classify_static_token(&state, expected, presented) else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unrecognized bearer token",
        ));
    };

    let caller = authorize_static_caller(caller, &request)?;
    request.extensions_mut().insert(caller);
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_token_correct() {
        assert!(validate_token("my-secret-token", "my-secret-token"));
    }

    #[test]
    fn validate_token_wrong() {
        assert!(!validate_token("wrong-token", "my-secret-token"));
    }

    #[test]
    fn validate_token_different_lengths() {
        assert!(!validate_token("short", "my-secret-token"));
        assert!(!validate_token("my-secret-token-longer", "my-secret-token"));
    }

    #[test]
    fn validate_token_empty() {
        assert!(!validate_token("", "my-secret-token"));
        assert!(!validate_token("something", ""));
        // A blank configured secret must never validate anything — not even
        // an equally blank presented credential.
        assert!(!validate_token("", ""));
    }

    #[test]
    fn validate_token_single_char_diff() {
        assert!(!validate_token("aaaa", "aaab"));
        assert!(!validate_token("aaab", "aaaa"));
    }

    // parse_machine_tokens

    const T: &str = "0123456789abcdef0123456789abcdef"; // 32 chars

    fn entry(token: &str) -> String {
        format!(
            r#"{{"token":"{token}","from_agent":"Example-Host1","client":"example",
                "agents":["Claude-Example"],"scopes":["create","read"]}}"#
        )
    }

    #[test]
    fn parse_none_and_empty_are_ok() {
        assert!(parse_machine_tokens(None, None).unwrap().is_empty());
        assert!(parse_machine_tokens(Some(""), None).unwrap().is_empty());
        assert!(parse_machine_tokens(Some("  "), None).unwrap().is_empty());
    }

    #[test]
    fn parse_valid_entry() {
        let raw = format!("[{}]", entry(T));
        let tokens = parse_machine_tokens(Some(&raw), Some("main-token")).unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].from_agent, "Example-Host1");
        assert!(tokens[0].has_scope("create"));
        assert!(tokens[0].has_scope("read"));
        assert!(tokens[0].allows_agent("claude-example")); // case-insensitive
        assert!(!tokens[0].allows_agent("Claude-Other"));
    }

    #[test]
    fn parse_rejects_invalid_json() {
        assert!(parse_machine_tokens(Some("not json"), None).is_err());
        assert!(parse_machine_tokens(Some(r#"{"token":"x"}"#), None).is_err()); // not an array
    }

    #[test]
    fn parse_rejects_short_token() {
        let raw = format!("[{}]", entry("short"));
        let err = parse_machine_tokens(Some(&raw), None).unwrap_err();
        assert!(err.contains("too short"));
    }

    #[test]
    fn parse_rejects_token_equal_to_main() {
        let raw = format!("[{}]", entry(T));
        let err = parse_machine_tokens(Some(&raw), Some(T)).unwrap_err();
        assert!(err.contains("OPS_BRAIN_AUTH_TOKEN"));
    }

    #[test]
    fn parse_rejects_empty_agents() {
        let raw = format!(
            r#"[{{"token":"{T}","from_agent":"Example-Host1","agents":[],"scopes":["create"]}}]"#
        );
        let err = parse_machine_tokens(Some(&raw), None).unwrap_err();
        assert!(err.contains("agents allowlist"));
    }

    #[test]
    fn parse_rejects_empty_and_unknown_scopes() {
        let raw = format!(
            r#"[{{"token":"{T}","from_agent":"Example-Host1","agents":["Claude-Example"],"scopes":[]}}]"#
        );
        assert!(parse_machine_tokens(Some(&raw), None)
            .unwrap_err()
            .contains("no scopes"));

        let raw = format!(
            r#"[{{"token":"{T}","from_agent":"Example-Host1","agents":["Claude-Example"],"scopes":["admin"]}}]"#
        );
        assert!(parse_machine_tokens(Some(&raw), None)
            .unwrap_err()
            .contains("unknown scope"));
    }

    #[test]
    fn parse_rejects_duplicate_secrets() {
        let raw = format!("[{},{}]", entry(T), entry(T));
        let err = parse_machine_tokens(Some(&raw), None).unwrap_err();
        assert!(err.contains("same secret"));
    }

    #[test]
    fn validate_main_token_enforces_minimum_length() {
        assert_eq!(validate_main_token(None).unwrap(), None);
        assert_eq!(validate_main_token(Some("")).unwrap(), None);
        assert_eq!(validate_main_token(Some("   ")).unwrap(), None);
        assert!(validate_main_token(Some("short"))
            .unwrap_err()
            .contains("too short"));
        assert_eq!(
            validate_main_token(Some(&format!("  {T}  "))).unwrap(),
            Some(T.to_string())
        );
        assert!(validate_main_token(Some(&format!("{T} extra")))
            .unwrap_err()
            .contains("whitespace"));
        let spaced_machine = format!("[{}]", entry(&format!("{T} ")));
        assert!(parse_machine_tokens(Some(&spaced_machine), None)
            .unwrap_err()
            .contains("whitespace"));
        let spaced_agent = format!("[{}]", agent_entry(&format!(" {A}")));
        assert!(parse_agent_tokens(Some(&spaced_agent), None, &[])
            .unwrap_err()
            .contains("whitespace"));
        let all_spaces = format!("[{}]", agent_entry(&" ".repeat(32)));
        assert!(parse_agent_tokens(Some(&all_spaces), None, &[])
            .unwrap_err()
            .contains("whitespace"));
    }

    #[test]
    fn parse_machine_normalizes_padded_slugs_and_rejects_unknown_keys() {
        let raw = format!(
            r#"[{{"token":"{T}","from_agent":"  Example-Host1  ","agents":["  Claude-Example  "],"scopes":["create","read"]}}]"#
        );
        let tokens = parse_machine_tokens(Some(&raw), None).unwrap();
        assert_eq!(tokens[0].from_agent, "Example-Host1");
        assert_eq!(tokens[0].agents, vec!["Claude-Example"]);
        assert!(tokens[0].allows_agent("claude-example"));

        let typo = format!(
            r#"[{{"token":"{T}","from_agent":"Example-Host1","agents":["Claude-Example"],"scopes":["read"],"exclude_client_data":true}}]"#
        );
        assert!(parse_machine_tokens(Some(&typo), None)
            .unwrap_err()
            .contains("exclude_client_data"));
    }

    #[test]
    fn parse_rejects_bad_agent_names() {
        let raw = format!(
            r#"[{{"token":"{T}","from_agent":"bad agent","agents":["Claude-Example"],"scopes":["create"]}}]"#
        );
        assert!(parse_machine_tokens(Some(&raw), None).is_err());
    }

    // scope routing table

    #[test]
    fn machine_scope_table() {
        use axum::http::Method;
        assert_eq!(
            required_machine_scope(&Method::POST, "/api/handoff"),
            Some("create")
        );
        assert_eq!(
            required_machine_scope(&Method::GET, "/api/pending"),
            Some("read")
        );
        assert_eq!(required_machine_scope(&Method::GET, "/api/handoff"), None);
        assert_eq!(required_machine_scope(&Method::POST, "/api/pending"), None);
        assert_eq!(required_machine_scope(&Method::POST, "/api/briefing"), None);
        assert_eq!(required_machine_scope(&Method::POST, "/mcp"), None);
    }

    // parse_agent_tokens

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"; // 32 chars, distinct from T

    fn agent_entry(token: &str) -> String {
        format!(r#"{{"token":"{token}","from_agent":"Claude-Example","client":"example"}}"#)
    }

    fn machine_list() -> Vec<MachineToken> {
        parse_machine_tokens(Some(&format!("[{}]", entry(T))), None).unwrap()
    }

    #[test]
    fn parse_agent_none_and_empty_are_ok() {
        assert!(parse_agent_tokens(None, None, &[]).unwrap().is_empty());
        assert!(parse_agent_tokens(Some("  "), None, &[])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn parse_agent_valid_entry() {
        let raw = format!("[{}]", agent_entry(A));
        let tokens = parse_agent_tokens(Some(&raw), Some("main-token"), &[]).unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].from_agent, "Claude-Example");
        assert_eq!(tokens[0].client.as_deref(), Some("example"));
    }

    #[test]
    fn parse_agent_rejects_short_token() {
        let raw = format!("[{}]", agent_entry("short"));
        assert!(parse_agent_tokens(Some(&raw), None, &[])
            .unwrap_err()
            .contains("too short"));
    }

    #[test]
    fn parse_agent_rejects_token_equal_to_main() {
        let raw = format!("[{}]", agent_entry(A));
        assert!(parse_agent_tokens(Some(&raw), Some(A), &[])
            .unwrap_err()
            .contains("OPS_BRAIN_AUTH_TOKEN"));
    }

    #[test]
    fn parse_agent_rejects_secret_shared_with_machine_token() {
        // Agent token reusing a machine token's secret must fail — distinct
        // classes must be distinct secrets.
        let raw = format!("[{}]", agent_entry(T));
        let err = parse_agent_tokens(Some(&raw), None, &machine_list()).unwrap_err();
        assert!(err.contains("machine token"), "got: {err}");
    }

    #[test]
    fn parse_agent_rejects_duplicate_secrets() {
        let raw = format!("[{},{}]", agent_entry(A), agent_entry(A));
        assert!(parse_agent_tokens(Some(&raw), None, &[])
            .unwrap_err()
            .contains("same secret"));
    }

    #[test]
    fn parse_agent_rejects_bad_agent_name() {
        let raw = format!("[{}]", agent_entry_named(A, "bad agent"));
        assert!(parse_agent_tokens(Some(&raw), None, &[]).is_err());
    }

    #[test]
    fn parse_agent_normalizes_padded_from_agent() {
        // A padded config slug must be stored trimmed, or check_bound_identity
        // (which compares against the trimmed claim with no further trim) would
        // lock the agent out of filing as itself.
        let raw = format!("[{}]", agent_entry_named(A, "  Claude-Laptop  "));
        let tokens = parse_agent_tokens(Some(&raw), None, &[]).unwrap();
        assert_eq!(tokens[0].from_agent, "Claude-Laptop");
        assert!(check_bound_identity(Some(&tokens[0].from_agent), "Claude-Laptop").is_ok());
    }

    fn agent_entry_named(token: &str, from_agent: &str) -> String {
        format!(r#"{{"token":"{token}","from_agent":"{from_agent}"}}"#)
    }

    // check_bound_identity

    #[test]
    fn bound_identity_unbound_always_ok() {
        assert!(check_bound_identity(None, "anyone").is_ok());
    }

    #[test]
    fn bound_identity_matches_case_insensitively() {
        assert!(check_bound_identity(Some("Claude-Laptop"), "claude-laptop").is_ok());
        assert!(check_bound_identity(Some("Claude-Laptop"), "Claude-Laptop").is_ok());
    }

    #[test]
    fn bound_identity_rejects_mismatch() {
        let err = check_bound_identity(Some("Claude-Laptop"), "Claude-Cloud").unwrap_err();
        assert!(err.contains("Claude-Laptop"));
        assert!(err.contains("Claude-Cloud"));
        assert!(
            !err.contains("or omit it"),
            "required-field callers must not suggest omitting: {err}"
        );

        let err_opt = check_bound_identity_with_hint(Some("Claude-Laptop"), "Claude-Cloud", true)
            .unwrap_err();
        assert!(err_opt.contains("or omit it"), "got: {err_opt}");

        let err_fam =
            check_bound_identity_with_hint(Some("Grok-Bot-*"), "Claude-Laptop", true).unwrap_err();
        assert!(
            err_fam.contains("'Grok-Bot' or 'Grok-Bot-<Name>'"),
            "got: {err_fam}"
        );
        assert!(
            !err_fam.contains("or omit it"),
            "family tokens must not suggest omitting: {err_fam}"
        );
    }

    // CallerClass::bound_agent

    #[test]
    fn caller_class_bound_agent() {
        let agent = AgentToken {
            token: A.to_string(),
            from_agent: "Claude-Example".to_string(),
            client: None,
            exclude_client_data: false,
        };
        assert_eq!(
            CallerClass::Agent(Arc::new(agent)).bound_agent(),
            Some("Claude-Example")
        );
        assert_eq!(CallerClass::Full.bound_agent(), None);
        let machine = parse_machine_tokens(Some(&format!("[{}]", entry(T))), None).unwrap();
        assert_eq!(
            CallerClass::Machine(Arc::new(machine.into_iter().next().unwrap())).bound_agent(),
            None
        );
    }

    // exclude_client_data / Visibility

    #[test]
    fn parse_agent_exclude_client_data_defaults_off() {
        let raw = format!("[{}]", agent_entry(A));
        let tokens = parse_agent_tokens(Some(&raw), None, &[]).unwrap();
        assert!(!tokens[0].exclude_client_data);
        assert_eq!(
            CallerClass::Agent(Arc::new(tokens[0].clone())).restricted_agent(),
            None
        );
    }

    #[test]
    fn parse_agent_exclude_client_data_restricts_the_caller() {
        let raw =
            format!(r#"[{{"token":"{A}","from_agent":"Test-Bot","exclude_client_data":true}}]"#);
        let tokens = parse_agent_tokens(Some(&raw), None, &[]).unwrap();
        assert!(tokens[0].exclude_client_data);
        let caller = CallerClass::Agent(Arc::new(tokens[0].clone()));
        assert_eq!(caller.restricted_agent(), Some("Test-Bot"));
        // The bound identity is unchanged by the restriction.
        assert_eq!(caller.bound_agent(), Some("Test-Bot"));
        assert!(format!("{:?}", tokens[0]).contains("exclude_client_data: true"));
        assert_eq!(CallerClass::Full.restricted_agent(), None);
    }

    #[test]
    fn visibility_full_sees_everything() {
        let vis = Visibility::from_restricted(None);
        assert_eq!(vis, Visibility::Full);
        assert_eq!(vis.party(), None);
        assert!(vis.can_see_handoff("Claude-A", Some("Claude-B")));
        assert!(vis.can_see_handoff("Claude-A", None));
        assert!(vis.check_own_queue("Claude-B").is_ok());
    }

    #[test]
    fn visibility_restricted_sees_only_its_own_handoffs() {
        let vis = Visibility::from_restricted(Some("Test-Bot"));
        assert_eq!(vis.party(), Some("Test-Bot"));
        assert!(vis.can_see_handoff("test-bot", Some("Claude-A")));
        assert!(vis.can_see_handoff("Claude-A", Some("TEST-BOT")));
        assert!(!vis.can_see_handoff("Claude-A", Some("Claude-B")));
        // A broadcast from someone else is outside the boundary.
        assert!(!vis.can_see_handoff("Claude-A", None));
        assert!(vis.check_own_queue("test-bot").is_ok());
        assert!(vis.check_own_queue("Claude-A").is_err());
    }

    #[test]
    fn parse_agent_rejects_unknown_keys() {
        // A misspelled flag must abort startup, not silently default to false.
        let raw =
            format!(r#"[{{"token":"{A}","from_agent":"Test-Bot","excludeClientData":true}}]"#);
        let err = parse_agent_tokens(Some(&raw), None, &[]).unwrap_err();
        assert!(err.contains("excludeClientData"), "got: {err}");
    }

    #[test]
    fn binding_summary_names_the_flag() {
        let raw =
            format!(r#"[{{"token":"{A}","from_agent":"Test-Bot","exclude_client_data":true}}]"#);
        let tokens = parse_agent_tokens(Some(&raw), None, &[]).unwrap();
        let line = tokens[0].binding_summary();
        assert_eq!(line, "Test-Bot (client=-, exclude_client_data=true)");
        assert!(!line.contains(A), "the secret never reaches the log");
    }

    #[test]
    fn family_binding_matches_base_and_suffixes_only() {
        assert!(slug_matches("Grok-Bot-*", "Grok-Bot"));
        assert!(slug_matches("Grok-Bot-*", "grok-bot-Coder"));
        assert!(!slug_matches("Grok-Bot-*", "Grok-Bot-"));
        assert!(!slug_matches("Grok-Bot-*", "Grok-Botnet"));
        assert!(!slug_matches("Grok-Bot-*", "Claude-Buildbox"));
        assert!(!slug_matches("Grok-Bot", "Grok-Bot-Coder"));
        assert!(check_bound_identity(Some("Grok-Bot-*"), "Grok-Bot-Mail").is_ok());
        assert!(check_bound_identity(Some("Grok-Bot-*"), "Claude-Laptop").is_err());
        let vis = Visibility::Restricted("Grok-Bot-*");
        assert!(vis.can_see_handoff("Grok-Bot-Mail", Some("Grok-Bot-Coder")));
        assert!(!vis.can_see_handoff("Claude-A", Some("Claude-B")));
        assert!(vis.check_own_queue("Grok-Bot-Coder").is_ok());
        assert!(vis.check_own_queue("Claude-Buildbox").is_err());
    }

    #[test]
    fn family_binding_parses_and_rejects_bare_star() {
        let ok = format!(
            r#"[{{"token":"{}","from_agent":"Grok-Bot-*"}}]"#,
            "b".repeat(32)
        );
        assert_eq!(
            parse_agent_tokens(Some(&ok), None, &[]).unwrap()[0].from_agent,
            "Grok-Bot-*"
        );
        let bad = format!(r#"[{{"token":"{}","from_agent":"Grok*"}}]"#, "b".repeat(32));
        assert!(parse_agent_tokens(Some(&bad), None, &[]).is_err());
    }
}
