//! Optional OAuth resource server. The external IdP owns authorization-code,
//! PKCE, client registration and token issuance; ops-brain only verifies access
//! tokens and maps an explicitly allowed principal to an existing agent seat.
//!
//! Tokens must follow RFC 9068 (`typ: at+jwt`, `client_id`, resource audience).
//! ID tokens, opaque tokens and HMAC JWTs are deliberately unsupported.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::State,
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::{
    api::ApiError,
    auth::{self, AgentToken, AuthState, CallerClass},
};

const MAX_TOKEN_BYTES: usize = 16 * 1024;
const MAX_JWKS_BYTES: usize = 256 * 1024;
const MAX_JWKS_KEYS: usize = 64;
const CACHE_TTL: Duration = Duration::from_secs(300);
const REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
/// Modest clock-skew tolerance between an external IdP and this host so a
/// freshly minted access token does not 401 when clocks drift by a few seconds.
const CLOCK_SKEW_SECS: u64 = 30;
/// The same unmapped principal is logged at most once per window; connectors
/// retry rejected requests every few seconds.
const UNMAPPED_LOG_WINDOW: Duration = Duration::from_secs(60);
/// Principal identifiers are bounded in the log so a verified token cannot
/// make a single warning line arbitrarily large.
const UNMAPPED_LOG_FIELD_CHARS: usize = 256;
/// Distinct unmapped principals remembered for deduplication.
const UNMAPPED_LOG_CAPACITY: usize = 32;

/// Enable OAuth only when both public settings and operator authentication
/// are present. Blank Compose interpolation has the same meaning as unset.
pub fn configured_state(
    raw: Option<&str>,
    resource: Option<&str>,
    authenticated: bool,
) -> Result<Option<Arc<OAuthState>>, String> {
    let present = |value: &str| !value.trim().is_empty();
    match (raw.filter(|v| present(v)), resource.filter(|v| present(v))) {
        (None, None) => Ok(None),
        (Some(raw), Some(resource)) if authenticated => {
            let state = OAuthState::from_json(raw, resource)?;
            tracing::info!(
                binding_count = state.config.bindings.len(),
                "external OAuth configured"
            );
            Ok(Some(Arc::new(state)))
        }
        (Some(_), Some(_)) => {
            Err("OAuth requires authenticated HTTP mode; configure OPS_BRAIN_AUTH_TOKEN".into())
        }
        _ => Err("set both OPS_BRAIN_OAUTH_CONFIG and OPS_BRAIN_OAUTH_RESOURCE_URL".into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OAuthConfig {
    issuer: String,
    jwks_uri: String,
    /// Optional private CA certificate (PEM). Adds trust for the configured
    /// JWKS endpoint without disabling hostname or certificate validation.
    #[serde(default)]
    jwks_ca_pem: Option<String>,
    /// Defaults to the public resource URL. This must identify this resource,
    /// never an OAuth application's client ID or another API.
    audience: Option<String>,
    #[serde(default)]
    required_scopes: Vec<String>,
    bindings: Vec<OAuthBinding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OAuthBinding {
    subject: String,
    #[serde(default)]
    oauth_client_id: Option<String>,
    from_agent: String,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    exclude_client_data: bool,
}

struct VerificationKey {
    kid: String,
    algorithm: Algorithm,
    key: DecodingKey,
}

#[derive(Default)]
struct JwksCache {
    keys: Vec<VerificationKey>,
    fetched_at: Option<Instant>,
    last_attempt: Option<Instant>,
}

/// Share one instance across the HTTP listener so concurrent unknown-key
/// requests coalesce into a bounded refresh rather than a JWKS fetch storm,
/// without blocking valid cached-key verifications during a slow refresh.
pub struct OAuthState {
    config: OAuthConfig,
    resource_url: String,
    metadata_path: String,
    metadata_url: String,
    http: reqwest::Client,
    cache: Arc<std::sync::RwLock<JwksCache>>,
    refresh_lock: Arc<Mutex<()>>,
    recent_unmapped: std::sync::Mutex<HashMap<Principal, Instant>>,
}

/// Identifiers of a verified token whose principal matched no binding. These
/// are the only token-derived values ever logged.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Principal {
    sub: String,
    client_id: String,
    azp: Option<String>,
}

/// Existing static authentication state remains unchanged for current callers
/// and integrations. Configuring OAuth must never enable the open dev mode.
#[derive(Clone)]
pub struct OAuthAuthState {
    pub auth: AuthState,
    pub oauth: Option<Arc<OAuthState>>,
}

#[derive(Debug, PartialEq, Eq)]
enum OAuthError {
    InvalidToken,
    UnmappedPrincipal,
    InsufficientScope,
}

#[derive(Deserialize)]
struct Claims {
    #[serde(rename = "iss")]
    _issuer: String,
    sub: String,
    exp: u64,
    iat: u64,
    jti: String,
    #[serde(default, rename = "nbf")]
    _nbf: Option<u64>,
    client_id: String,
    #[serde(default)]
    scope: String,
}

fn https_url(value: &str, label: &str) -> Result<reqwest::Url, String> {
    let url =
        reqwest::Url::parse(value).map_err(|_| format!("{label} must be an absolute HTTPS URL"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || value
            .bytes()
            .any(|b| b <= 0x20 || b == b'"' || b == b'\\' || b == 0x7f)
    {
        return Err(format!(
            "{label} must be an HTTPS URL without credentials, query or fragment"
        ));
    }
    Ok(url)
}

fn valid_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope
            .bytes()
            .all(|b| b == 0x21 || (0x23..=0x5b).contains(&b) || (0x5d..=0x7e).contains(&b))
}

impl OAuthState {
    /// The agent slugs OAuth principals are bound to.
    pub fn bound_agents(&self) -> Vec<String> {
        self.config
            .bindings
            .iter()
            .map(|b| b.from_agent.clone())
            .collect()
    }

    /// Parse public OAuth configuration; errors intentionally omit raw config
    /// and principal values. No network access or credentials are needed here.
    pub fn from_json(raw: &str, resource_url: &str) -> Result<Self, String> {
        let mut config: OAuthConfig = serde_json::from_str(raw).map_err(|e| {
            format!(
                "OAuth config is invalid JSON (line {}, column {})",
                e.line(),
                e.column()
            )
        })?;
        let resource = https_url(resource_url, "OAuth public resource")?;
        https_url(&config.issuer, "OAuth issuer")?;
        https_url(&config.jwks_uri, "OAuth JWKS URI")?;
        if config
            .audience
            .as_ref()
            .is_some_and(|a| a.trim().is_empty())
        {
            return Err("OAuth audience must not be blank".into());
        }
        if config.bindings.is_empty() {
            return Err("OAuth requires at least one explicit principal binding".into());
        }
        for binding in &mut config.bindings {
            if binding.subject.trim().is_empty()
                || binding
                    .oauth_client_id
                    .as_ref()
                    .is_some_and(|s| s.trim().is_empty())
            {
                return Err(
                    "OAuth binding subject and optional OAuth client ID must not be blank".into(),
                );
            }
            binding.from_agent = crate::validation::validate_agent_name(&binding.from_agent)
                .map_err(|_| "OAuth binding has an invalid from_agent".to_string())?
                .to_string();
        }
        for (i, left) in config.bindings.iter().enumerate() {
            for right in &config.bindings[i + 1..] {
                if left.subject == right.subject
                    && (left.oauth_client_id.is_none()
                        || right.oauth_client_id.is_none()
                        || left.oauth_client_id == right.oauth_client_id)
                {
                    return Err("OAuth principal bindings overlap; use distinct subjects or explicit OAuth client IDs".into());
                }
            }
        }
        if config.required_scopes.iter().any(|s| !valid_scope(s)) {
            return Err("OAuth required_scopes contains an invalid OAuth scope token".into());
        }
        let metadata_path = format!(
            "/.well-known/oauth-protected-resource{}",
            resource.path().trim_end_matches('/')
        );
        let mut metadata = resource;
        metadata.set_path(&metadata_path);
        let mut http = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5));
        if let Some(pem) = &config.jwks_ca_pem {
            let certificates = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
                .map_err(|_| "OAuth JWKS CA must be a PEM certificate".to_string())?;
            if certificates.is_empty() {
                return Err("OAuth JWKS CA must be a PEM certificate".into());
            }
            http = http.tls_certs_merge(certificates);
        }
        let http = http
            .build()
            .map_err(|_| "unable to build OAuth JWKS HTTP client".to_string())?;
        Ok(Self {
            config,
            resource_url: resource_url.to_string(),
            metadata_path,
            metadata_url: metadata.to_string(),
            http,
            cache: Arc::new(std::sync::RwLock::new(JwksCache::default())),
            refresh_lock: Arc::new(Mutex::new(())),
            recent_unmapped: std::sync::Mutex::new(HashMap::new()),
        })
    }

    pub fn metadata(&self) -> serde_json::Value {
        serde_json::json!({
            "resource": self.resource_url,
            "authorization_servers": [self.config.issuer],
            "scopes_supported": self.config.required_scopes,
            "bearer_methods_supported": ["header"]
        })
    }

    pub fn metadata_paths(&self) -> [&str; 2] {
        ["/.well-known/oauth-protected-resource", &self.metadata_path]
    }

    fn binding(&self, subject: &str, client_id: &str) -> Option<&OAuthBinding> {
        self.config.bindings.iter().find(|b| {
            b.subject == subject && b.oauth_client_id.as_deref().is_none_or(|c| c == client_id)
        })
    }

    fn challenge(&self, error: Option<&str>) -> HeaderValue {
        // All interpolated values are validated public config or constants.
        let mut challenge = format!("Bearer resource_metadata=\"{}\"", self.metadata_url);
        if !self.config.required_scopes.is_empty() {
            challenge.push_str(&format!(
                ", scope=\"{}\"",
                self.config.required_scopes.join(" ")
            ));
        }
        if let Some(error) = error {
            challenge.push_str(&format!(", error=\"{error}\""));
        }
        HeaderValue::from_str(&challenge).expect("OAuth challenge uses validated public values")
    }

    fn rejection(&self, error: OAuthError) -> Response {
        // Consent cannot create a server-side allowlist binding. Do not send
        // an insufficient_scope challenge that would start a login loop.
        if error == OAuthError::UnmappedPrincipal {
            return ApiError::forbidden("OAuth principal has no configured agent binding")
                .into_response();
        }
        let (status, code, message) = match error {
            OAuthError::InvalidToken => (
                StatusCode::UNAUTHORIZED,
                "invalid_token",
                "OAuth access token is invalid or expired",
            ),
            OAuthError::UnmappedPrincipal => unreachable!("handled above"),
            OAuthError::InsufficientScope => (
                StatusCode::FORBIDDEN,
                "insufficient_scope",
                "OAuth access token lacks required scopes",
            ),
        };
        let mut response = ApiError::new(status, message).into_response();
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, self.challenge(Some(code)));
        response
    }

    async fn validate(&self, token: &str) -> Result<AgentToken, OAuthError> {
        if token.len() > MAX_TOKEN_BYTES {
            return Err(OAuthError::InvalidToken);
        }
        let header = decode_header(token).map_err(|_| OAuthError::InvalidToken)?;
        // Defense in depth alongside jsonwebtoken's header checks: we implement
        // no critical extensions (including detached/unencoded payloads), so
        // their presence must fail rather than silently changing semantics.
        let raw_header = token.split('.').next().ok_or(OAuthError::InvalidToken)?;
        let raw_header = URL_SAFE_NO_PAD
            .decode(raw_header)
            .map_err(|_| OAuthError::InvalidToken)?;
        let raw_header: serde_json::Value =
            serde_json::from_slice(&raw_header).map_err(|_| OAuthError::InvalidToken)?;
        if raw_header.get("crit").is_some() || raw_header.get("b64").is_some() {
            return Err(OAuthError::InvalidToken);
        }
        if !supported_algorithm(header.alg)
            || !header.typ.as_deref().is_some_and(|typ| {
                typ.eq_ignore_ascii_case("at+jwt") || typ.eq_ignore_ascii_case("application/at+jwt")
            })
        {
            return Err(OAuthError::InvalidToken);
        }
        // Ignore jku/x5u/jwk or any other header-provided key locations. Only
        // this operator-configured HTTPS JWKS URI may supply public keys.
        let kid = header
            .kid
            .as_deref()
            .filter(|k| !k.is_empty() && k.len() <= 256)
            .ok_or(OAuthError::InvalidToken)?;
        let key = self.key(kid, header.alg).await?;
        let mut validation = Validation::new(header.alg);
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_audience(&[self
            .config
            .audience
            .as_deref()
            .unwrap_or(&self.resource_url)]);
        validation.set_required_spec_claims(&["iss", "sub", "aud", "exp"]);
        validation.leeway = CLOCK_SKEW_SECS;
        validation.validate_nbf = true;
        let claims = decode::<Claims>(token, &key, &validation)
            .map_err(|_| OAuthError::InvalidToken)?
            .claims;
        let now = jsonwebtoken::get_current_timestamp();
        if claims.exp.saturating_add(CLOCK_SKEW_SECS) <= now
            || claims.iat > now.saturating_add(CLOCK_SKEW_SECS)
            || claims.exp <= claims.iat
            || claims.jti.trim().is_empty()
            || claims.sub.trim().is_empty()
            || claims.client_id.trim().is_empty()
        {
            return Err(OAuthError::InvalidToken);
        }
        let Some(binding) = self.binding(&claims.sub, &claims.client_id) else {
            self.log_unmapped(Principal {
                sub: claims.sub,
                client_id: claims.client_id,
                azp: verified_azp(token),
            });
            return Err(OAuthError::UnmappedPrincipal);
        };
        let scopes: HashSet<_> = claims.scope.split_ascii_whitespace().collect();
        if !self
            .config
            .required_scopes
            .iter()
            .all(|s| scopes.contains(s.as_str()))
        {
            return Err(OAuthError::InsufficientScope);
        }
        Ok(agent_from_binding(binding))
    }

    /// Operators fix a binding from this line, so it names the principal the
    /// IdP actually issued. It carries no token, claims set or headers.
    fn log_unmapped(&self, principal: Principal) {
        let now = Instant::now();
        {
            let mut recent = self
                .recent_unmapped
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            recent.retain(|_, at| now.duration_since(*at) < UNMAPPED_LOG_WINDOW);
            if recent.contains_key(&principal) {
                return;
            }
            if recent.len() >= UNMAPPED_LOG_CAPACITY {
                if let Some(oldest) = recent
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(p, _)| p.clone())
                {
                    recent.remove(&oldest);
                }
            }
            recent.insert(principal.clone(), now);
        }
        // Emit outside the lock: a blocked stderr must not stall other requests.
        tracing::warn!(
            sub = ?bounded_log_field(&principal.sub),
            client_id = ?bounded_log_field(&principal.client_id),
            azp = ?principal.azp.as_deref().map(bounded_log_field),
            "OAuth principal has no configured agent binding"
        );
    }

    async fn key(&self, kid: &str, algorithm: Algorithm) -> Result<DecodingKey, OAuthError> {
        let http = self.http.clone();
        let jwks_uri = self.config.jwks_uri.clone();
        self.key_with_fetch(kid, algorithm, move || fetch_keys(http, jwks_uri))
            .await
    }

    fn lookup_cached_key(
        &self,
        kid: &str,
        algorithm: Algorithm,
        now: Instant,
    ) -> Option<DecodingKey> {
        let cache = self
            .cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let fresh = cache
            .fetched_at
            .is_some_and(|at| now.duration_since(at) < CACHE_TTL);
        if !fresh {
            return None;
        }
        cache
            .keys
            .iter()
            .find(|k| k.kid == kid && k.algorithm == algorithm)
            .map(|k| k.key.clone())
    }

    async fn key_with_fetch<F, Fut>(
        &self,
        kid: &str,
        algorithm: Algorithm,
        fetch: F,
    ) -> Result<DecodingKey, OAuthError>
    where
        F: FnOnce() -> Fut,
        Fut:
            std::future::Future<Output = Result<Vec<VerificationKey>, OAuthError>> + Send + 'static,
    {
        // Fast path: cached fresh keys verify without blocking on any in-flight
        // refresh triggered by an unknown kid.
        if let Some(key) = self.lookup_cached_key(kid, algorithm, Instant::now()) {
            return Ok(key);
        }

        // Coalesce concurrent refreshes behind a dedicated lock while keeping
        // the cache readable for already-cached keys during network I/O.
        let refresh_guard = self.refresh_lock.clone().lock_owned().await;
        let now = Instant::now();
        if let Some(key) = self.lookup_cached_key(kid, algorithm, now) {
            return Ok(key);
        }
        {
            let mut cache = self
                .cache
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if cache
                .last_attempt
                .is_some_and(|at| now.duration_since(at) < REFRESH_COOLDOWN)
            {
                return Err(OAuthError::InvalidToken);
            }
            cache.last_attempt = Some(now);
        }

        // Complete the refresh in a detached task so a client disconnecting
        // mid-fetch cannot abort the cache update after `last_attempt` was
        // recorded — otherwise aborted bogus-kid probes could pin every OAuth
        // caller inside `REFRESH_COOLDOWN` indefinitely.
        let cache = self.cache.clone();
        let fut = fetch();
        let handle = tokio::spawn(async move {
            let _refresh = refresh_guard;
            let keys = fut.await?;
            let mut cache = cache
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            cache.keys = keys;
            cache.fetched_at = Some(Instant::now());
            Ok::<(), OAuthError>(())
        });
        handle.await.map_err(|_| OAuthError::InvalidToken)??;
        self.lookup_cached_key(kid, algorithm, Instant::now())
            .ok_or(OAuthError::InvalidToken)
    }
}

async fn fetch_keys(
    http: reqwest::Client,
    jwks_uri: String,
) -> Result<Vec<VerificationKey>, OAuthError> {
    let mut response = match http.get(&jwks_uri).send().await {
        Ok(resp) => resp,
        Err(error) => {
            tracing::warn!(error = ?error, "OAuth JWKS fetch failed");
            return Err(OAuthError::InvalidToken);
        }
    };
    if response.error_for_status_ref().is_err() {
        tracing::warn!(
            status = %response.status(),
            "OAuth JWKS endpoint returned HTTP error"
        );
        return Err(OAuthError::InvalidToken);
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_JWKS_BYTES as u64)
    {
        tracing::warn!(
            max_bytes = MAX_JWKS_BYTES,
            "OAuth JWKS response exceeded size limit"
        );
        return Err(OAuthError::InvalidToken);
    }
    let mut body = Vec::new();
    while let Some(chunk) = match response.chunk().await {
        Ok(chunk) => chunk,
        Err(error) => {
            tracing::warn!(error = ?error, "OAuth JWKS body read failed");
            return Err(OAuthError::InvalidToken);
        }
    } {
        if body.len() + chunk.len() > MAX_JWKS_BYTES {
            tracing::warn!(
                max_bytes = MAX_JWKS_BYTES,
                "OAuth JWKS streamed response exceeded size limit"
            );
            return Err(OAuthError::InvalidToken);
        }
        body.extend_from_slice(&chunk);
    }
    parse_keys(&body).inspect_err(|_| {
        tracing::warn!("OAuth JWKS document failed validation");
    })
}

/// Read `azp` from an already verified token for diagnostics only. It is not
/// part of `Claims`, so an unusual `azp` (non-string, duplicated) can never
/// change whether a token validates.
fn verified_azp(token: &str) -> Option<String> {
    let payload = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    let payload: serde_json::Value = serde_json::from_slice(&payload).ok()?;
    payload.get("azp")?.as_str().map(str::to_string)
}

/// Truncated values end in `…` so an operator never copies a cut identifier
/// into a binding that silently fails to match.
fn bounded_log_field(value: &str) -> String {
    let mut chars = value.chars();
    let mut bounded: String = chars.by_ref().take(UNMAPPED_LOG_FIELD_CHARS).collect();
    if chars.next().is_some() {
        bounded.push('…');
    }
    bounded
}

fn agent_from_binding(binding: &OAuthBinding) -> AgentToken {
    AgentToken {
        token: String::new(),
        from_agent: binding.from_agent.clone(),
        client: binding.client.clone(),
        exclude_client_data: binding.exclude_client_data,
    }
}

fn supported_algorithm(alg: Algorithm) -> bool {
    matches!(
        alg,
        Algorithm::RS256
            | Algorithm::RS384
            | Algorithm::RS512
            | Algorithm::PS256
            | Algorithm::PS384
            | Algorithm::PS512
            | Algorithm::ES256
            | Algorithm::ES384
    )
}

fn parse_keys(body: &[u8]) -> Result<Vec<VerificationKey>, OAuthError> {
    if body.len() > MAX_JWKS_BYTES {
        return Err(OAuthError::InvalidToken);
    }
    let jwks: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| OAuthError::InvalidToken)?;
    let keys = jwks
        .get("keys")
        .and_then(|v| v.as_array())
        .ok_or(OAuthError::InvalidToken)?;
    if keys.is_empty() || keys.len() > MAX_JWKS_KEYS {
        return Err(OAuthError::InvalidToken);
    }
    let mut parsed = Vec::new();
    let mut ids = HashSet::new();
    for key in keys {
        // Encryption keys, HMAC keys and unsupported algorithms are never
        // candidates. An omitted JWK alg defaults to the curve's algorithm for
        // EC and RS256 for RSA; an explicit alg must match kty/curve.
        if key.get("use").is_some_and(|v| v.as_str() != Some("sig")) {
            continue;
        }
        if key.get("key_ops").is_some_and(|v| {
            !v.as_array()
                .is_some_and(|ops| ops.iter().any(|op| op.as_str() == Some("verify")))
        }) {
            continue;
        }
        let kty = key.get("kty").and_then(|v| v.as_str());
        let crv = key.get("crv").map(|v| v.as_str().ok_or(()));
        let alg = key.get("alg").map(|v| v.as_str().ok_or(()));
        let algorithm = match (kty, crv, alg) {
            (Some("RSA"), None, None | Some(Ok("RS256"))) => Algorithm::RS256,
            (Some("RSA"), None, Some(Ok("RS384"))) => Algorithm::RS384,
            (Some("RSA"), None, Some(Ok("RS512"))) => Algorithm::RS512,
            (Some("RSA"), None, Some(Ok("PS256"))) => Algorithm::PS256,
            (Some("RSA"), None, Some(Ok("PS384"))) => Algorithm::PS384,
            (Some("RSA"), None, Some(Ok("PS512"))) => Algorithm::PS512,
            (Some("EC"), Some(Ok("P-256")), None | Some(Ok("ES256"))) => Algorithm::ES256,
            (Some("EC"), Some(Ok("P-384")), None | Some(Ok("ES384"))) => Algorithm::ES384,
            _ => continue,
        };
        let kid = key
            .get("kid")
            .and_then(|v| v.as_str())
            .filter(|k| !k.is_empty() && k.len() <= 256)
            .ok_or(OAuthError::InvalidToken)?;
        if !ids.insert(kid.to_string()) {
            return Err(OAuthError::InvalidToken);
        }
        let jwk: jsonwebtoken::jwk::Jwk =
            serde_json::from_value(key.clone()).map_err(|_| OAuthError::InvalidToken)?;
        let decoding_key = DecodingKey::from_jwk(&jwk).map_err(|_| OAuthError::InvalidToken)?;
        parsed.push(VerificationKey {
            kid: kid.to_string(),
            algorithm,
            key: decoding_key,
        });
    }
    if parsed.is_empty() {
        return Err(OAuthError::InvalidToken);
    }
    Ok(parsed)
}

/// Wrap the existing auth middleware. Static tokens keep their exact classes
/// and endpoint restrictions; only unmatched MCP credentials enter OAuth.
/// Metadata is public at the RFC 9728 resource path and root fallback path.
pub async fn oauth_bearer_auth(
    State(state): State<OAuthAuthState>,
    mut request: axum::extract::Request,
    next: Next,
) -> Response {
    let Some(oauth) = &state.oauth else {
        return auth::bearer_auth(State(state.auth), request, next)
            .await
            .into_response();
    };
    let path = request.uri().path();
    if oauth.metadata_paths().contains(&path)
        && matches!(*request.method(), Method::GET | Method::HEAD)
    {
        let mut response = Json(oauth.metadata()).into_response();
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=300"),
        );
        if request.method() == Method::HEAD {
            *response.body_mut() = axum::body::Body::empty();
        }
        return response;
    }
    if matches!(path, "/health" | "/ready") {
        return next.run(request).await;
    }
    // Defense in depth: even an embedding application constructing this
    // state incorrectly must not let OAuth + dev-no-auth grant Full access.
    let Some(expected_main) = state.auth.main_token.as_deref().filter(|t| !t.is_empty()) else {
        return ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "OAuth requires static operator authentication to be configured",
        )
        .into_response();
    };
    let is_mcp = path == "/mcp" || path.starts_with("/mcp/");
    let token = match auth::extract_bearer(request.headers()) {
        Ok(token) => token,
        Err(msg) => {
            return if is_mcp {
                oauth.rejection(OAuthError::InvalidToken)
            } else {
                ApiError::new(StatusCode::UNAUTHORIZED, msg).into_response()
            };
        }
    };
    if let Some(token) = token {
        if let Some(caller) = auth::classify_static_token(&state.auth, expected_main, token) {
            return match auth::authorize_static_caller(caller, &request) {
                Ok(caller) => {
                    request.extensions_mut().insert(caller);
                    next.run(request).await
                }
                Err(err) => err.into_response(),
            };
        }
        if is_mcp {
            return match oauth.validate(token).await {
                Ok(agent) => {
                    request
                        .extensions_mut()
                        .insert(CallerClass::Agent(Arc::new(agent)));
                    next.run(request).await
                }
                Err(error) => oauth.rejection(error),
            };
        }
        return ApiError::new(StatusCode::UNAUTHORIZED, "unrecognized bearer token")
            .into_response();
    }
    // OAuth tokens never enter REST authentication, even if otherwise valid.
    // Add discovery only on MCP responses, not the machine/operator surfaces.
    let mut response = ApiError::new(
        StatusCode::UNAUTHORIZED,
        "missing or malformed Authorization header — expected 'Authorization: Bearer <token>'",
    )
    .into_response();
    if is_mcp {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, oauth.challenge(None));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        extract::Extension,
        http::Request,
        routing::post,
        Router,
    };
    use jsonwebtoken::{encode, EncodingKey, Header};
    use serde_json::{json, Value};
    use tower::ServiceExt;

    struct FixtureKeys {
        encoding: EncodingKey,
        jwks: String,
    }

    // Fresh keys per test process: no private fixture material in the repo.
    static FIXTURE: std::sync::LazyLock<FixtureKeys> = std::sync::LazyLock::new(|| {
        use aws_lc_rs::{
            rand::SystemRandom,
            signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
        };
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref()).unwrap();
        let public = pair.public_key().as_ref();
        FixtureKeys {
            encoding: EncodingKey::from_ec_der(pkcs8.as_ref()),
            jwks: json!({"keys":[{"kty":"EC","crv":"P-256","kid":"test-key","use":"sig","alg":"ES256",
                "x":URL_SAFE_NO_PAD.encode(&public[1..33]),"y":URL_SAFE_NO_PAD.encode(&public[33..65])}]}).to_string(),
        }
    });
    const MAIN_TOKEN: &str = "operator-fixture-aaaaaaaaaaaaaaaaaaaaaaaa";
    const AGENT_TOKEN: &str = "agent-fixture-aaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const MACHINE_TOKEN: &str = "machine-fixture-aaaaaaaaaaaaaaaaaaaaaaaaa";
    const RESOURCE: &str = "https://bus.example.com/mcp";

    fn config() -> Value {
        json!({
            "issuer":"https://id.example.com/tenant",
            "jwks_uri":"https://id.example.com/tenant/keys",
            "required_scopes":["mcp"],
            "bindings":[{"subject":"opaque-user-id","oauth_client_id":"approved-client","from_agent":"Test-Bot","exclude_client_data":true}]
        })
    }

    fn state() -> OAuthState {
        let state = OAuthState::from_json(&config().to_string(), RESOURCE).unwrap();
        let now = Instant::now();
        *state.cache.write().unwrap() = JwksCache {
            keys: parse_keys(FIXTURE.jwks.as_bytes()).unwrap(),
            fetched_at: Some(now),
            last_attempt: Some(now),
        };
        state
    }

    fn claims() -> Value {
        json!({"iss":"https://id.example.com/tenant","sub":"opaque-user-id","aud":RESOURCE,"exp":jsonwebtoken::get_current_timestamp()+3600,"iat":jsonwebtoken::get_current_timestamp(),"jti":"fixture-token-id","client_id":"approved-client","scope":"mcp other"})
    }

    fn signed_with_header(claims: &Value, header: Header) -> String {
        encode(&header, claims, &FIXTURE.encoding).unwrap()
    }

    fn access_header() -> Header {
        let mut header = Header::new(Algorithm::ES256);
        header.typ = Some("at+jwt".into());
        header.kid = Some("test-key".into());
        header
    }

    fn signed(claims: &Value) -> String {
        signed_with_header(claims, access_header())
    }

    async fn assert_invalid(state: &OAuthState, claims: &Value) {
        assert!(matches!(
            state.validate(&signed(claims)).await,
            Err(OAuthError::InvalidToken)
        ));
    }

    #[test]
    fn config_requires_explicit_unambiguous_bindings() {
        let mut value = config();
        value["bindings"] = json!([]);
        assert!(OAuthState::from_json(&value.to_string(), RESOURCE).is_err());
        value = config();
        let duplicate = value["bindings"][0].clone();
        value["bindings"].as_array_mut().unwrap().push(duplicate);
        assert!(OAuthState::from_json(&value.to_string(), RESOURCE).is_err());
        value["bindings"][1]["oauth_client_id"] = json!("different-client");
        assert!(OAuthState::from_json(&value.to_string(), RESOURCE).is_ok());
        value["bindings"][1]
            .as_object_mut()
            .unwrap()
            .remove("oauth_client_id");
        assert!(OAuthState::from_json(&value.to_string(), RESOURCE).is_err());
    }

    #[test]
    fn startup_requires_complete_authenticated_oauth_configuration() {
        let raw = config().to_string();
        assert!(configured_state(None, None, false).unwrap().is_none());
        assert!(configured_state(Some(" "), Some(""), true)
            .unwrap()
            .is_none());
        assert!(configured_state(Some(&raw), None, true).is_err());
        assert!(configured_state(None, Some(RESOURCE), true).is_err());
        assert!(configured_state(Some(&raw), Some(RESOURCE), false).is_err());
        assert!(configured_state(Some(&raw), Some(RESOURCE), true)
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn one_subject_can_hold_distinct_client_bound_seats() {
        let mut value = config();
        let mut second = value["bindings"][0].clone();
        second["oauth_client_id"] = json!("other-client");
        second["from_agent"] = json!("Other-Bot");
        second["exclude_client_data"] = json!(false);
        value["bindings"].as_array_mut().unwrap().push(second);
        let state = OAuthState::from_json(&value.to_string(), RESOURCE).unwrap();
        let now = Instant::now();
        *state.cache.write().unwrap() = JwksCache {
            keys: parse_keys(FIXTURE.jwks.as_bytes()).unwrap(),
            fetched_at: Some(now),
            last_attempt: Some(now),
        };
        let first = state.validate(&signed(&claims())).await.unwrap();
        let mut other = claims();
        other["client_id"] = json!("other-client");
        let second = state.validate(&signed(&other)).await.unwrap();
        assert_eq!(first.from_agent, "Test-Bot");
        assert!(first.exclude_client_data);
        assert_eq!(second.from_agent, "Other-Bot");
        assert!(!second.exclude_client_data);
    }

    #[test]
    fn config_rejects_typos_and_unsafe_discovery_urls() {
        for field in ["issuer", "jwks_uri"] {
            for url in [
                "http://id.example.com/keys",
                "https://user:secret@id.example.com",
                "https://id.example.com?query=1",
                "https://id.example.com#fragment",
            ] {
                let mut value = config();
                value[field] = json!(url);
                assert!(OAuthState::from_json(&value.to_string(), RESOURCE).is_err());
            }
        }
        for resource in [
            "http://bus.example.com/mcp",
            "https://bus.example.com/mcp?query=1",
            "https://bus.example.com/mcp#frag",
            "https://bus.example.com/\"bad",
        ] {
            assert!(OAuthState::from_json(&config().to_string(), resource).is_err());
        }
        let mut value = config();
        value["bindings"][0]["excludeClientData"] = json!(true);
        assert!(OAuthState::from_json(&value.to_string(), RESOURCE).is_err());
        value = config();
        value["required_scopes"] = json!(["mcp\"\r\nunsafe"]);
        assert!(OAuthState::from_json(&value.to_string(), RESOURCE).is_err());
        for bad_ca in [
            "",
            "not a pem certificate",
            "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
            "-----BEGIN CERTIFICATE-----\n!!!not-base64!!!\n-----END CERTIFICATE-----\n",
        ] {
            value = config();
            value["jwks_ca_pem"] = json!(bad_ca);
            assert!(
                OAuthState::from_json(&value.to_string(), RESOURCE).is_err(),
                "expected rejection for jwks_ca_pem={bad_ca:?}"
            );
        }
    }

    #[tokio::test]
    async fn verified_access_token_maps_to_existing_restricted_agent() {
        let state = state();
        let agent = state.validate(&signed(&claims())).await.unwrap();
        assert_eq!(agent.from_agent, "Test-Bot");
        assert!(agent.exclude_client_data);
        assert!(
            agent.token.is_empty(),
            "the bearer is never retained in extensions"
        );
        let caller = CallerClass::Agent(Arc::new(agent));
        assert_eq!(caller.bound_agent(), Some("Test-Bot"));
        assert_eq!(caller.restricted_agent(), Some("Test-Bot"));
    }

    #[tokio::test]
    async fn validates_signature_issuer_audience_expiry_and_not_before() {
        let state = state();
        let now = jsonwebtoken::get_current_timestamp();
        for (field, value) in [
            ("iss", json!("https://other.example.com")),
            ("aud", json!("other-api")),
            ("exp", json!(now - CLOCK_SKEW_SECS - 1)),
            ("nbf", json!(now + 3600)),
            ("nbf", json!("invalid-timestamp")),
            ("iat", json!(now + 3600)),
            ("jti", json!("")),
            ("client_id", json!("")),
            ("sub", json!("")),
        ] {
            let mut value_claims = claims();
            value_claims[field] = value;
            assert_invalid(&state, &value_claims).await;
        }
        for field in ["iss", "aud", "exp", "sub", "client_id", "iat", "jti"] {
            let mut value = claims();
            value.as_object_mut().unwrap().remove(field);
            assert_invalid(&state, &value).await;
        }
        let token = signed(&claims());
        let (prefix, signature) = token.rsplit_once('.').unwrap();
        let changed = if signature.starts_with('a') { 'b' } else { 'a' };
        let tampered = format!("{prefix}.{changed}{}", &signature[1..]);
        assert!(matches!(
            state.validate(&tampered).await,
            Err(OAuthError::InvalidToken)
        ));
    }

    #[tokio::test]
    async fn rejects_id_tokens_hmac_missing_type_and_missing_or_unknown_keys() {
        let state = state();
        for typ in [None, Some("JWT".to_string()), Some("id+jwt".to_string())] {
            let mut header = access_header();
            header.typ = typ;
            assert!(matches!(
                state.validate(&signed_with_header(&claims(), header)).await,
                Err(OAuthError::InvalidToken)
            ));
        }
        for kid in [None, Some("unknown-key".to_string())] {
            let mut header = access_header();
            header.kid = kid;
            assert!(matches!(
                state.validate(&signed_with_header(&claims(), header)).await,
                Err(OAuthError::InvalidToken)
            ));
        }
        let mut header = Header::new(Algorithm::HS256);
        header.typ = Some("at+jwt".into());
        header.kid = Some("test-key".into());
        let token = encode(
            &header,
            &claims(),
            &EncodingKey::from_secret(b"wrong-key").unwrap(),
        )
        .unwrap();
        assert!(matches!(
            state.validate(&token).await,
            Err(OAuthError::InvalidToken)
        ));
        assert!(matches!(
            state.validate(&"a".repeat(MAX_TOKEN_BYTES + 1)).await,
            Err(OAuthError::InvalidToken)
        ));
        // Extra header fields can be signed by the fixture but are not
        // interpreted by this resource server, so critical ones must fail.
        for extra in [json!({"crit":["unknown"]}), json!({"b64":false})] {
            let mut header = serde_json::to_value(access_header()).unwrap();
            header
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let header = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).unwrap());
            let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims()).unwrap());
            let message = format!("{header}.{payload}");
            let signature =
                jsonwebtoken::crypto::sign(message.as_bytes(), &FIXTURE.encoding, Algorithm::ES256)
                    .unwrap();
            assert!(matches!(
                state.validate(&format!("{message}.{signature}")).await,
                Err(OAuthError::InvalidToken)
            ));
        }
    }

    #[tokio::test]
    async fn exact_subject_client_binding_and_scopes_are_required() {
        let (logs, _guard) = capture_logs();
        let state = state();
        for field in ["sub", "client_id"] {
            let mut value = claims();
            value[field] = json!("not-allowlisted");
            assert!(matches!(
                state.validate(&signed(&value)).await,
                Err(OAuthError::UnmappedPrincipal)
            ));
        }
        assert_eq!(logs.lines().len(), 2, "each distinct principal is logged");
        let mut value = claims();
        value["scope"] = json!("other");
        assert!(matches!(
            state.validate(&signed(&value)).await,
            Err(OAuthError::InsufficientScope)
        ));
        value["scope"] = json!("mcp-extra");
        assert!(matches!(
            state.validate(&signed(&value)).await,
            Err(OAuthError::InsufficientScope)
        ));
    }

    #[derive(Clone, Default)]
    struct LogBuffer(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
        type Writer = Self;
        fn make_writer(&'a self) -> Self {
            self.clone()
        }
    }

    /// Every test that reaches the unmapped-principal path must capture. A
    /// parallel test hitting that `warn!` with no subscriber can cache the
    /// callsite's global interest as "never" and silently drop captured events.
    fn capture_logs() -> (LogBuffer, tracing::subscriber::DefaultGuard) {
        let buffer = LogBuffer::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(buffer.clone())
            .with_ansi(false)
            .finish();
        (buffer, tracing::subscriber::set_default(subscriber))
    }

    impl LogBuffer {
        fn lines(&self) -> Vec<String> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    #[tokio::test]
    async fn unmapped_principal_logs_only_deduplicated_bounded_identifiers() {
        let (buffer, _guard) = capture_logs();
        let state = state();

        let mut value = claims();
        value["sub"] = json!("issued-user-id");
        value["azp"] = json!("issued-azp");
        let token = signed(&value);
        for _ in 0..3 {
            assert!(matches!(
                state.validate(&token).await,
                Err(OAuthError::UnmappedPrincipal)
            ));
        }
        let lines = buffer.lines();
        assert_eq!(lines.len(), 1, "retries are deduplicated: {lines:?}");
        let line = &lines[0];
        assert!(line.contains("WARN"));
        assert!(line.contains("sub=\"issued-user-id\""));
        assert!(line.contains("client_id=\"approved-client\""));
        assert!(line.contains("azp=Some(\"issued-azp\")"));
        let signature = token.rsplit('.').next().unwrap();
        for forbidden in [
            token.as_str(),
            signature,
            "fixture-token-id",
            "id.example.com",
            RESOURCE,
            "mcp other",
        ] {
            assert!(
                !line.contains(forbidden),
                "log leaked {forbidden:?}: {line}"
            );
        }

        // A different principal logs immediately; control characters stay
        // escaped on one line, oversized identifiers are visibly truncated,
        // and a non-string azp is dropped rather than failing validation.
        let mut other = claims();
        other["client_id"] = json!(format!("forged\nline{}", "x".repeat(1000)));
        other["azp"] = json!(123);
        let other = signed(&other);
        // Alternating principals each log once within the window.
        for token in [&other, &token, &other, &token] {
            assert!(matches!(
                state.validate(token).await,
                Err(OAuthError::UnmappedPrincipal)
            ));
        }
        let lines = buffer.lines();
        assert_eq!(lines.len(), 2, "{lines:?}");
        let kept = UNMAPPED_LOG_FIELD_CHARS - "forged\nline".chars().count();
        assert!(lines[1].contains(&format!("client_id=\"forged\\nline{}…\"", "x".repeat(kept))));
        assert!(lines[1].contains("azp=None"));

        let mut mapped = claims();
        mapped["azp"] = json!(123);
        assert!(state.validate(&signed(&mapped)).await.is_ok());
    }

    #[tokio::test]
    async fn tolerates_modest_clock_skew_and_rejects_beyond_window() {
        let state = state();
        let now = jsonwebtoken::get_current_timestamp();

        // Fresh token from an IdP running slightly ahead of local time.
        let mut ahead = claims();
        ahead["iat"] = json!(now + 15);
        ahead["nbf"] = json!(now + 15);
        ahead["exp"] = json!(now + 315);
        assert!(state.validate(&signed(&ahead)).await.is_ok());

        // Past the skew window is rejected.
        let mut too_ahead = claims();
        too_ahead["iat"] = json!(now + CLOCK_SKEW_SECS + 2);
        too_ahead["exp"] = json!(now + CLOCK_SKEW_SECS + 302);
        assert_invalid(&state, &too_ahead).await;

        let mut too_expired = claims();
        too_expired["iat"] = json!(now - 300);
        too_expired["exp"] = json!(now - CLOCK_SKEW_SECS - 2);
        assert_invalid(&state, &too_expired).await;
    }

    #[tokio::test]
    async fn cached_keys_verify_without_waiting_on_slow_unknown_kid_refresh() {
        let state = Arc::new(state());
        state.cache.write().unwrap().last_attempt = Some(Instant::now() - REFRESH_COOLDOWN);
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());

        let s1 = state.clone();
        let started1 = started.clone();
        let release1 = release.clone();
        let slow_refresh = tokio::spawn(async move {
            s1.key_with_fetch("unknown-kid", Algorithm::ES256, || async move {
                started1.notify_one();
                release1.notified().await;
                Err(OAuthError::InvalidToken)
            })
            .await
        });

        started.notified().await;
        let cached = tokio::time::timeout(
            Duration::from_millis(200),
            state.key("test-key", Algorithm::ES256),
        )
        .await
        .expect("cached key lookup must not block on an in-flight unknown-kid refresh");
        assert!(cached.is_ok());

        release.notify_one();
        assert!(slow_refresh.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn stale_keys_fail_closed_and_unknown_kids_respect_global_refresh_cooldown() {
        let state = state();
        let last_attempt = state.cache.read().unwrap().last_attempt;
        for _ in 0..5 {
            assert!(state.key("missing", Algorithm::ES256).await.is_err());
        }
        assert_eq!(state.cache.read().unwrap().last_attempt, last_attempt);
        state.cache.write().unwrap().fetched_at =
            Some(Instant::now() - CACHE_TTL - Duration::from_secs(1));
        assert_invalid(&state, &claims()).await;
    }

    #[tokio::test]
    async fn rotated_keys_refresh_once_for_concurrent_requests_without_external_io() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let state = state();
        state.cache.write().unwrap().last_attempt = Some(Instant::now() - REFRESH_COOLDOWN);
        let calls = Arc::new(AtomicUsize::new(0));
        let make_refresh = || {
            let calls = calls.clone();
            move || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                parse_keys(FIXTURE.jwks.replace("test-key", "rotated-key").as_bytes())
            }
        };
        let (left, right) = tokio::join!(
            state.key_with_fetch("rotated-key", Algorithm::ES256, make_refresh()),
            state.key_with_fetch("rotated-key", Algorithm::ES256, make_refresh())
        );
        assert!(left.is_ok());
        assert!(right.is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(state.key("test-key", Algorithm::ES256).await.is_err());
    }

    #[tokio::test]
    async fn cancelled_refresh_still_completes_and_populates_cache() {
        let state = Arc::new(state());
        {
            let mut cache = state.cache.write().unwrap();
            cache.fetched_at = Some(Instant::now() - CACHE_TTL - Duration::from_secs(1));
            cache.last_attempt = Some(Instant::now() - REFRESH_COOLDOWN);
        }
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());

        let s1 = state.clone();
        let started1 = started.clone();
        let release1 = release.clone();
        let aborted_probe = tokio::spawn(async move {
            s1.key_with_fetch("bogus-kid", Algorithm::ES256, move || async move {
                started1.notify_one();
                release1.notified().await;
                parse_keys(FIXTURE.jwks.as_bytes())
            })
            .await
        });

        // Wait until the unauthenticated probe has started the refresh, then
        // drop its task as if the client disconnected mid-TLS-fetch.
        started.notified().await;
        aborted_probe.abort();
        assert!(aborted_probe.await.unwrap_err().is_cancelled());

        // A legitimate caller waiting for the expired key must coalesce onto
        // the detached refresh rather than failing inside REFRESH_COOLDOWN.
        let s2 = state.clone();
        let legitimate = tokio::spawn(async move {
            s2.key_with_fetch("test-key", Algorithm::ES256, || async {
                panic!("detached refresh must populate the cache without a second fetch")
            })
            .await
        });
        tokio::task::yield_now().await;
        release.notify_one();

        let key = tokio::time::timeout(Duration::from_secs(2), legitimate)
            .await
            .expect("legitimate caller should not hang")
            .unwrap();
        assert!(key.is_ok());
        assert!(state.validate(&signed(&claims())).await.is_ok());
    }

    #[tokio::test]
    async fn failed_refresh_never_uses_expired_cache_or_retries_inside_cooldown() {
        let state = state();
        {
            let mut cache = state.cache.write().unwrap();
            cache.fetched_at = Some(Instant::now() - CACHE_TTL);
            cache.last_attempt = Some(Instant::now() - REFRESH_COOLDOWN);
        }
        let result = state
            .key_with_fetch("test-key", Algorithm::ES256, || async {
                Err(OAuthError::InvalidToken)
            })
            .await;
        assert!(result.is_err());
        assert_invalid(&state, &claims()).await;
        let result = state
            .key_with_fetch("test-key", Algorithm::ES256, || async {
                panic!("provider must not be retried inside the global cooldown")
            })
            .await;
        assert!(result.is_err());
    }

    #[test]
    fn jwks_rejects_duplicate_or_inappropriate_keys_and_bounds_size() {
        let value: Value = serde_json::from_str(&FIXTURE.jwks).unwrap();
        let key = value["keys"][0].clone();
        for replacement in [
            json!({"keys":[key.clone(),key.clone()]}),
            json!({"keys":[]}),
            json!({"keys":vec![key.clone();MAX_JWKS_KEYS+1]}),
        ] {
            assert!(parse_keys(replacement.to_string().as_bytes()).is_err());
        }
        for (field, value) in [
            ("use", json!("enc")),
            ("key_ops", json!(["sign"])),
            ("alg", json!("HS256")),
            ("alg", json!("ES384")),
            ("alg", json!(123)),
            ("kid", Value::Null),
            ("crv", json!("P-521")),
        ] {
            let mut edited = key.clone();
            edited[field] = value.clone();
            assert!(
                parse_keys(json!({"keys":[edited]}).to_string().as_bytes()).is_err(),
                "expected rejection for {field}={value}"
            );
        }
        assert!(parse_keys(&vec![b' '; MAX_JWKS_BYTES + 1]).is_err());
    }

    #[test]
    fn rustls_default_provider_prefers_x25519mlkem768() {
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        assert_eq!(
            provider.kx_groups.first().map(|g| g.name()),
            Some(rustls::NamedGroup::X25519MLKEM768),
            "outbound TLS (sqlx + reqwest) must prefer X25519MLKEM768 first"
        );
    }

    #[tokio::test]
    async fn verifies_es384_and_rejects_curve_algorithm_mismatch() {
        use aws_lc_rs::{
            rand::SystemRandom,
            signature::{EcdsaKeyPair, KeyPair, ECDSA_P384_SHA384_FIXED_SIGNING},
        };
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P384_SHA384_FIXED_SIGNING, &rng).unwrap();
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P384_SHA384_FIXED_SIGNING, pkcs8.as_ref()).unwrap();
        let public = pair.public_key().as_ref();
        assert_eq!(public.len(), 97);
        let jwk = json!({
            "kty": "EC",
            "crv": "P-384",
            "kid": "p384-key",
            "use": "sig",
            "alg": "ES384",
            "x": URL_SAFE_NO_PAD.encode(&public[1..49]),
            "y": URL_SAFE_NO_PAD.encode(&public[49..97]),
        });
        let jwks = json!({"keys": [jwk.clone()]}).to_string();
        let state = OAuthState::from_json(&config().to_string(), RESOURCE).unwrap();
        let now = Instant::now();
        *state.cache.write().unwrap() = JwksCache {
            keys: parse_keys(jwks.as_bytes()).unwrap(),
            fetched_at: Some(now),
            last_attempt: Some(now),
        };

        let mut header = Header::new(Algorithm::ES384);
        header.typ = Some("at+jwt".into());
        header.kid = Some("p384-key".into());
        let encoding = EncodingKey::from_ec_der(pkcs8.as_ref());
        let token = encode(&header, &claims(), &encoding).unwrap();
        let agent = state.validate(&token).await.unwrap();
        assert_eq!(agent.from_agent, "Test-Bot");

        // Omitted alg on P-384 JWK binds to ES384, and mismatched alg is rejected.
        let mut omitted_alg = jwk.clone();
        omitted_alg.as_object_mut().unwrap().remove("alg");
        let parsed = parse_keys(json!({"keys": [omitted_alg]}).to_string().as_bytes()).unwrap();
        assert_eq!(parsed[0].algorithm, Algorithm::ES384);

        let mut mismatched_alg = jwk;
        mismatched_alg["alg"] = json!("ES256");
        assert!(parse_keys(json!({"keys": [mismatched_alg]}).to_string().as_bytes()).is_err());

        // A P-256 token presenting the P-384 key's kid must fail on algorithm mismatch.
        let mut wrong_alg = Header::new(Algorithm::ES256);
        wrong_alg.typ = Some("at+jwt".into());
        wrong_alg.kid = Some("p384-key".into());
        let wrong_token = encode(&wrong_alg, &claims(), &FIXTURE.encoding).unwrap();
        assert!(matches!(
            state.validate(&wrong_token).await,
            Err(OAuthError::InvalidToken)
        ));
    }

    #[tokio::test]
    async fn verifies_rsa3072_rs_and_ps_algorithms_and_enforces_jwk_alg_binding() {
        use aws_lc_rs::{
            rand::SystemRandom,
            rsa::{KeyPair as RsaKeyPair, KeySize},
            signature::{
                KeyPair, RsaEncoding, RSA_PKCS1_SHA256, RSA_PKCS1_SHA384, RSA_PKCS1_SHA512,
                RSA_PSS_SHA256, RSA_PSS_SHA384, RSA_PSS_SHA512,
            },
        };

        let rsa_pair = RsaKeyPair::generate(KeySize::Rsa3072).unwrap();
        let n = URL_SAFE_NO_PAD.encode(
            rsa_pair
                .public_key()
                .modulus()
                .big_endian_without_leading_zero(),
        );
        let e = URL_SAFE_NO_PAD.encode(
            rsa_pair
                .public_key()
                .exponent()
                .big_endian_without_leading_zero(),
        );
        let rng = SystemRandom::new();

        let sign_rsa = |alg_name: &str, kid: &str, enc: &'static dyn RsaEncoding| -> String {
            let header = URL_SAFE_NO_PAD.encode(
                serde_json::to_vec(&json!({"alg": alg_name, "kid": kid, "typ": "at+jwt"})).unwrap(),
            );
            let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims()).unwrap());
            let message = format!("{header}.{payload}");
            let mut sig = vec![0u8; rsa_pair.public_modulus_len()];
            rsa_pair
                .sign(enc, &rng, message.as_bytes(), &mut sig)
                .unwrap();
            format!("{message}.{}", URL_SAFE_NO_PAD.encode(&sig))
        };

        let cases: [(&str, &str, &'static dyn RsaEncoding, bool); 7] = [
            ("RS256", "rsa-default", &RSA_PKCS1_SHA256, false),
            ("RS256", "rsa-rs256", &RSA_PKCS1_SHA256, true),
            ("RS384", "rsa-rs384", &RSA_PKCS1_SHA384, true),
            ("RS512", "rsa-rs512", &RSA_PKCS1_SHA512, true),
            ("PS256", "rsa-ps256", &RSA_PSS_SHA256, true),
            ("PS384", "rsa-ps384", &RSA_PSS_SHA384, true),
            ("PS512", "rsa-ps512", &RSA_PSS_SHA512, true),
        ];

        let jwk_entries: Vec<Value> = cases
            .iter()
            .map(|(alg_name, kid, _, include_alg)| {
                let mut entry = json!({"kty": "RSA", "kid": kid, "use": "sig", "n": n, "e": e});
                if *include_alg {
                    entry["alg"] = json!(alg_name);
                }
                entry
            })
            .collect();
        let state = OAuthState::from_json(&config().to_string(), RESOURCE).unwrap();
        let now = Instant::now();
        *state.cache.write().unwrap() = JwksCache {
            keys: parse_keys(json!({"keys": jwk_entries}).to_string().as_bytes()).unwrap(),
            fetched_at: Some(now),
            last_attempt: Some(now),
        };

        for (alg_name, kid, enc, _) in cases {
            let token = sign_rsa(alg_name, kid, enc);
            let agent = state
                .validate(&token)
                .await
                .unwrap_or_else(|err| panic!("{alg_name} ({kid}) failed: {err:?}"));
            assert_eq!(agent.from_agent, "Test-Bot");
        }

        // Cross-algorithm confusion on the same RSA key must fail: a token
        // signed with RS256 cannot verify against a key bound to RS384 or PS384.
        for wrong_kid in ["rsa-rs384", "rsa-ps384"] {
            let token = sign_rsa("RS256", wrong_kid, &RSA_PKCS1_SHA256);
            assert!(matches!(
                state.validate(&token).await,
                Err(OAuthError::InvalidToken)
            ));
        }

        // Non-string alg or extraneous crv on an RSA JWK must be rejected.
        for bad in [
            json!({"kty": "RSA", "kid": "bad", "use": "sig", "alg": 384, "n": n, "e": e}),
            json!({"kty": "RSA", "kid": "bad", "use": "sig", "alg": "HS256", "n": n, "e": e}),
            json!({"kty": "RSA", "kid": "bad", "use": "sig", "crv": "P-256", "n": n, "e": e}),
        ] {
            assert!(parse_keys(json!({"keys": [bad]}).to_string().as_bytes()).is_err());
        }
    }

    async fn echo(Extension(caller): Extension<CallerClass>) -> Json<Value> {
        Json(json!({"agent":caller.bound_agent(),"restricted":caller.restricted_agent()}))
    }

    fn app(oauth: Option<OAuthState>, main_token: Option<&str>) -> Router {
        let auth = AuthState {
            main_token: main_token.map(str::to_string),
            agent_tokens: Arc::new(vec![AgentToken {
                token: AGENT_TOKEN.into(),
                from_agent: "Static-Bot".into(),
                client: None,
                exclude_client_data: true,
            }]),
            machine_tokens: Arc::new(vec![auth::MachineToken {
                token: MACHINE_TOKEN.into(),
                from_agent: "Machine-Bot".into(),
                client: None,
                agents: vec!["Static-Bot".into()],
                scopes: vec!["read".into()],
            }]),
        };
        Router::new()
            .route("/mcp", post(echo))
            .route("/api/briefing", post(echo))
            .layer(axum::middleware::from_fn_with_state(
                OAuthAuthState {
                    auth,
                    oauth: oauth.map(Arc::new),
                },
                oauth_bearer_auth,
            ))
    }

    #[tokio::test]
    async fn middleware_metadata_and_discovery_are_public_only_when_enabled() {
        for path in [
            "/.well-known/oauth-protected-resource",
            "/.well-known/oauth-protected-resource/mcp",
        ] {
            let response = app(Some(state()), Some(MAIN_TOKEN))
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(body["resource"], RESOURCE);
            assert_eq!(
                body["authorization_servers"][0],
                "https://id.example.com/tenant"
            );
        }
        let response = app(Some(state()), Some(MAIN_TOKEN))
            .oneshot(Request::post("/mcp").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let challenge = response.headers()[header::WWW_AUTHENTICATE]
            .to_str()
            .unwrap();
        assert!(challenge.contains("resource_metadata=\"https://bus.example.com/.well-known/oauth-protected-resource/mcp\""));
        assert!(challenge.contains("scope=\"mcp\""));
        let response = app(None, Some(MAIN_TOKEN))
            .oneshot(
                Request::get("/.well-known/oauth-protected-resource")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn middleware_preserves_static_classes_and_restricts_oauth_to_mcp() {
        for (token, path, status, expected_agent) in [
            (signed(&claims()), "/mcp", StatusCode::OK, Some("Test-Bot")),
            (
                AGENT_TOKEN.to_string(),
                "/mcp",
                StatusCode::OK,
                Some("Static-Bot"),
            ),
            (
                MAIN_TOKEN.to_string(),
                "/api/briefing",
                StatusCode::OK,
                None,
            ),
            (
                MACHINE_TOKEN.to_string(),
                "/mcp",
                StatusCode::FORBIDDEN,
                None,
            ),
            (
                AGENT_TOKEN.to_string(),
                "/api/briefing",
                StatusCode::FORBIDDEN,
                None,
            ),
            (
                signed(&claims()),
                "/api/briefing",
                StatusCode::UNAUTHORIZED,
                None,
            ),
        ] {
            let response = app(Some(state()), Some(MAIN_TOKEN))
                .oneshot(
                    Request::post(path)
                        .header(header::AUTHORIZATION, format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), status, "path {path}");
            if status == StatusCode::OK {
                let body: Value =
                    serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                        .unwrap();
                assert_eq!(body["agent"], json!(expected_agent));
            }
        }
    }

    #[tokio::test]
    async fn middleware_fails_closed_on_dev_configuration_and_duplicate_authorization() {
        let response = app(Some(state()), None)
            .oneshot(Request::post("/mcp").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let request = Request::post("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {MAIN_TOKEN}"))
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", signed(&claims())),
            )
            .body(Body::empty())
            .unwrap();
        let response = app(Some(state()), Some(MAIN_TOKEN))
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(response.headers().contains_key(header::WWW_AUTHENTICATE));

        // Duplicate Authorization on REST never emits OAuth discovery headers.
        let rest_dup = Request::post("/api/briefing")
            .header(header::AUTHORIZATION, format!("Bearer {MAIN_TOKEN}"))
            .header(header::AUTHORIZATION, format!("Bearer {AGENT_TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let response = app(Some(state()), Some(MAIN_TOKEN))
            .oneshot(rest_dup)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(!response.headers().contains_key(header::WWW_AUTHENTICATE));
    }

    #[tokio::test]
    async fn oauth_identity_and_restrictions_survive_the_real_rmcp_transport() {
        use crate::tools::OpsBrain;
        use rmcp::transport::streamable_http_server::{
            session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
        };

        // Every tested refusal must happen before touching this lazy pool.
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgresql://unused:unused@127.0.0.1:1/unused")
            .unwrap();
        let mcp: StreamableHttpService<OpsBrain, LocalSessionManager> = StreamableHttpService::new(
            move || Ok(OpsBrain::new(pool.clone())),
            Default::default(),
            StreamableHttpServerConfig::default()
                .with_json_response(true)
                .with_sse_keep_alive(None),
        );
        let auth = AuthState {
            main_token: Some(MAIN_TOKEN.into()),
            agent_tokens: Arc::new(vec![]),
            machine_tokens: Arc::new(vec![]),
        };
        let app =
            Router::new()
                .nest_service("/mcp", mcp)
                .layer(axum::middleware::from_fn_with_state(
                    OAuthAuthState {
                        auth,
                        oauth: Some(Arc::new(state())),
                    },
                    oauth_bearer_auth,
                ));
        let token = signed(&claims());
        let request = |body: Value, session: Option<&str>| {
            let mut builder = Request::post("/mcp")
                .header(header::HOST, "localhost")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json, text/event-stream");
            if let Some(session) = session {
                builder = builder
                    .header("mcp-session-id", session)
                    .header("mcp-protocol-version", "2025-11-25");
            }
            builder.body(Body::from(body.to_string())).unwrap()
        };
        let init = app.clone().oneshot(request(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"oauth-fixture","version":"1"}}}), None)).await.unwrap();
        assert_eq!(init.status(), StatusCode::OK);
        let session = init.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .to_string();
        to_bytes(init.into_body(), 64 * 1024).await.unwrap();
        let initialized = app
            .clone()
            .oneshot(request(
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                Some(&session),
            ))
            .await
            .unwrap();
        assert_eq!(initialized.status(), StatusCode::ACCEPTED);
        for (name, arguments, expected) in [
            (
                "create_handoff",
                json!({"from_agent":"Forged-Agent","to_agent":"Other-Bot","title":"must reject","body":"must not reach PostgreSQL"}),
                "does not match your token-bound agent",
            ),
            (
                "check_in",
                json!({"agent_name":"Other-Bot"}),
                "excluded from client data",
            ),
        ] {
            let response = tokio::time::timeout(Duration::from_secs(2), app.clone().oneshot(request(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":arguments}}), Some(&session))))
                .await.expect("guard must reject before any database call").unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            assert!(body.contains(expected), "{name}: {body}");
        }
    }
}
