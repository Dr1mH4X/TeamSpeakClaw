use std::net::IpAddr;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use http::header::{HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use http::StatusCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use tokio::sync::Mutex;
use url::{form_urlencoded, Host, Url};

use crate::config::mcp::{is_public_ip, validate_explicit_mcp_http_url};
use crate::mcp::http_transport::build_mcp_http_client;
use crate::mcp::redact::SecretRedactor;

const OAUTH_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_OAUTH_RESPONSE_BYTES: usize = 64 * 1024;
const DEFAULT_TOKEN_EXPIRES_IN_SECS: u64 = 300;
const MAX_TOKEN_EXPIRES_IN_SECS: u64 = 365 * 24 * 60 * 60;
const TOKEN_REFRESH_MARGIN: Duration = Duration::from_secs(30);
const ERROR_PREVIEW_MAX_CHARS: usize = 256;

/// 从 `WWW-Authenticate` Bearer 挑战中解析出的 OAuth 挑战参数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OAuthChallenge {
    pub resource_metadata: Option<String>,
    pub scope: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenAuthMethod {
    ClientSecretBasic,
    ClientSecretPost,
}

#[derive(Debug, Clone)]
struct DiscoveredOAuthConfig {
    resource_metadata_url: Option<String>,
    token_endpoint: Url,
    auth_method: TokenAuthMethod,
}

#[derive(Debug, Clone)]
struct CachedAccessToken {
    access_token: String,
    expires_at: Instant,
}

#[derive(Default)]
struct OAuthState {
    discovered: Option<DiscoveredOAuthConfig>,
    cached_token: Option<CachedAccessToken>,
    learned_scope: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProtectedResourceMetadata {
    #[serde(default)]
    authorization_servers: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct AuthorizationServerMetadata {
    token_endpoint: String,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// 无头 OAuth 2.0 `client_credentials` 令牌提供器：
/// - 复用与 MCP 传输一致的 `McpDnsResolver`（fail-closed IP 策略）、禁代理与禁重定向策略；
/// - 按 RFC 9728 Protected Resource Metadata -> RFC 8414 Authorization Server Metadata（回退路径式与后缀式 OIDC）自动发现 `token_endpoint`；
/// - 缓存访问令牌、持久化 401 学到的 `scope` 并提前 30s 刷新；静态凭据永久注册、动态 `access_token` 按 FIFO 注册到共享 `SecretRedactor`。
pub(crate) struct OAuthTokenProvider {
    mcp_url: Url,
    require_public_oauth: bool,
    client_id: String,
    client_secret: String,
    basic_auth_encoded: String,
    client: reqwest::Client,
    redactor: SecretRedactor,
    state: Mutex<OAuthState>,
}

impl OAuthTokenProvider {
    pub(crate) fn new(
        mcp_url: Url,
        client_id: String,
        client_secret: String,
        redactor: SecretRedactor,
    ) -> Result<Self> {
        let client_id = client_id.trim().to_string();
        if client_id.is_empty() || client_secret.trim().is_empty() {
            anyhow::bail!("OAuth client_id and client_secret must both be non-empty");
        }

        let encoded_secret = rfc6749_form_encode(&client_secret);
        let basic_auth_encoded = encode_basic_client_credentials(&client_id, &client_secret);
        let raw_basic = STANDARD.encode(format!("{client_id}:{client_secret}"));

        // 静态凭据写入不可淘汰集合，确保长期令牌轮转永远不会把 client_secret / Basic 串挤出脱敏器
        redactor.add_static_secret(&client_secret);
        redactor.add_static_secret(&encoded_secret);
        redactor.add_static_secret(&basic_auth_encoded);
        redactor.add_static_secret(&format!("Basic {basic_auth_encoded}"));
        redactor.add_static_secret(&raw_basic);
        redactor.add_static_secret(&format!("Basic {raw_basic}"));

        let require_public_oauth = mcp_url_requires_public_oauth(&mcp_url);
        let client = build_mcp_http_client(Some(OAUTH_REQUEST_TIMEOUT), require_public_oauth)
            .context("failed to build MCP OAuth HTTP client")?;

        Ok(Self {
            mcp_url,
            require_public_oauth,
            client_id,
            client_secret,
            basic_auth_encoded,
            client,
            redactor,
            state: Mutex::new(OAuthState::default()),
        })
    }

    /// 获取有效 Bearer 访问令牌（命中缓存且未进入 30s 刷新窗口时直接复用；过期刷新时保留已学到的 `scope`）。
    pub(crate) async fn get_access_token(&self) -> Result<String> {
        let mut guard = self.state.lock().await;
        if let Some(ref cached) = guard.cached_token {
            if Instant::now() + TOKEN_REFRESH_MARGIN < cached.expires_at {
                return Ok(cached.access_token.clone());
            }
        }

        let discovered = match guard.discovered.clone() {
            Some(existing) => existing,
            None => self.discover(None).await?,
        };
        let scope = guard.learned_scope.clone();

        let (token, ttl) = self.fetch_token(&discovered, scope.as_deref()).await?;
        let expires_at = Instant::now() + ttl;
        guard.discovered = Some(discovered);
        guard.cached_token = Some(CachedAccessToken {
            access_token: token.clone(),
            expires_at,
        });
        Ok(token)
    }

    /// 收到 401 挑战后处理刷新：
    /// - 若并发请求已用不同新令牌刷新成功且无新的 `resource_metadata` / `scope`，直接复用新缓存令牌避免重复撞击 `/token`；
    /// - 否则在局部变量上完成发现与换票，仅在两步均成功后提交 `discovered`、`learned_scope` 与 `cached_token`，防止失败或取消污染状态。
    pub(crate) async fn force_refresh(
        &self,
        failed_token: Option<&str>,
        challenge: Option<&OAuthChallenge>,
    ) -> Result<String> {
        let mut guard = self.state.lock().await;

        let challenge_rm = challenge
            .and_then(|c| c.resource_metadata.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let challenge_scope = challenge
            .and_then(|c| c.scope.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let rm_changed = challenge_rm.is_some_and(|rm| {
            guard
                .discovered
                .as_ref()
                .and_then(|d| d.resource_metadata_url.as_deref())
                != Some(rm)
        });
        let scope_changed =
            challenge_scope.is_some_and(|scope| guard.learned_scope.as_deref() != Some(scope));

        if !rm_changed && !scope_changed {
            if let (Some(failed), Some(ref cached)) = (failed_token, &guard.cached_token) {
                if cached.access_token != failed
                    && Instant::now() + TOKEN_REFRESH_MARGIN < cached.expires_at
                {
                    return Ok(cached.access_token.clone());
                }
            }
        }

        if let Some(failed) = failed_token {
            if guard
                .cached_token
                .as_ref()
                .is_some_and(|cached| cached.access_token == failed)
            {
                guard.cached_token = None;
            }
        }

        let target_scope = challenge_scope
            .map(str::to_string)
            .or_else(|| guard.learned_scope.clone());
        let discovered = match (&guard.discovered, rm_changed) {
            (Some(existing), false) => existing.clone(),
            _ => self.discover(challenge_rm).await?,
        };

        let (token, ttl) = self
            .fetch_token(&discovered, target_scope.as_deref())
            .await?;
        let expires_at = Instant::now() + ttl;
        guard.discovered = Some(discovered);
        guard.learned_scope = target_scope;
        guard.cached_token = Some(CachedAccessToken {
            access_token: token.clone(),
            expires_at,
        });
        Ok(token)
    }

    async fn discover(
        &self,
        challenge_resource_metadata: Option<&str>,
    ) -> Result<DiscoveredOAuthConfig> {
        let require_https = self.mcp_url.scheme() == "https";
        let issuer_url = self
            .discover_issuer(challenge_resource_metadata, require_https)
            .await?;

        let issuer_origin = issuer_url.origin().ascii_serialization();
        let issuer_path = issuer_url.path().trim_end_matches('/');
        let mut as_candidates = Vec::new();
        if issuer_path.is_empty() {
            as_candidates.push(format!(
                "{issuer_origin}/.well-known/oauth-authorization-server"
            ));
            as_candidates.push(format!("{issuer_origin}/.well-known/openid-configuration"));
        } else {
            as_candidates.push(format!(
                "{issuer_origin}/.well-known/oauth-authorization-server{issuer_path}"
            ));
            as_candidates.push(format!(
                "{issuer_origin}/.well-known/openid-configuration{issuer_path}"
            ));
            as_candidates.push(format!(
                "{issuer_origin}{issuer_path}/.well-known/openid-configuration"
            ));
        }

        let mut as_metadata: Option<AuthorizationServerMetadata> = None;
        for candidate in as_candidates {
            let validated =
                validate_discovered_url(&candidate, require_https, self.require_public_oauth)
                    .with_context(|| format!("invalid OAuth metadata URL '{candidate}'"))?;
            if let Some(meta) = self
                .fetch_optional_json_metadata::<AuthorizationServerMetadata>(&validated)
                .await?
            {
                as_metadata = Some(meta);
                break;
            }
        }

        let as_metadata = as_metadata.ok_or_else(|| {
            anyhow::anyhow!(
                "OAuth authorization server metadata not found for issuer '{issuer_url}'"
            )
        })?;

        let token_endpoint = validate_discovered_url(
            &as_metadata.token_endpoint,
            require_https,
            self.require_public_oauth,
        )
        .context("discovered OAuth token_endpoint failed security validation")?;

        let auth_method = match as_metadata.token_endpoint_auth_methods_supported.as_deref() {
            Some(methods)
                if !methods.iter().any(|m| m == "client_secret_basic")
                    && methods.iter().any(|m| m == "client_secret_post") =>
            {
                TokenAuthMethod::ClientSecretPost
            }
            _ => TokenAuthMethod::ClientSecretBasic,
        };

        Ok(DiscoveredOAuthConfig {
            resource_metadata_url: challenge_resource_metadata.map(str::to_string),
            token_endpoint,
            auth_method,
        })
    }

    async fn discover_issuer(
        &self,
        challenge_resource_metadata: Option<&str>,
        require_https: bool,
    ) -> Result<Url> {
        let origin = self.mcp_url.origin().ascii_serialization();
        let mut prm_candidates = Vec::new();
        if let Some(raw_rm) = challenge_resource_metadata {
            prm_candidates.push(
                validate_discovered_url(raw_rm, require_https, self.require_public_oauth)
                    .context("401 WWW-Authenticate resource_metadata URL failed validation")?,
            );
        } else {
            let mcp_path = self.mcp_url.path().trim_end_matches('/');
            if !mcp_path.is_empty() {
                prm_candidates.push(validate_discovered_url(
                    &format!("{origin}/.well-known/oauth-protected-resource{mcp_path}"),
                    require_https,
                    self.require_public_oauth,
                )?);
            }
            prm_candidates.push(validate_discovered_url(
                &format!("{origin}/.well-known/oauth-protected-resource"),
                require_https,
                self.require_public_oauth,
            )?);
        }

        for prm_url in prm_candidates {
            if let Some(prm) = self
                .fetch_optional_json_metadata::<ProtectedResourceMetadata>(&prm_url)
                .await?
            {
                if let Some(first_server) = prm
                    .authorization_servers
                    .iter()
                    .map(String::as_str)
                    .map(str::trim)
                    .find(|s| !s.is_empty())
                {
                    return validate_discovered_url(
                        first_server,
                        require_https,
                        self.require_public_oauth,
                    )
                    .context("discovered OAuth authorization_servers URL failed validation");
                }
                break;
            }
        }

        validate_discovered_url(&origin, require_https, self.require_public_oauth)
    }

    async fn fetch_optional_json_metadata<T: DeserializeOwned>(
        &self,
        url: &Url,
    ) -> Result<Option<T>> {
        let response = self
            .client
            .get(url.as_str())
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "OAuth metadata request to '{}' failed: {}",
                    url,
                    self.redactor.redact(&err.to_string())
                )
            })?;

        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }

        let body = read_bounded_oauth_body(response, &self.redactor).await?;
        if !status.is_success() {
            let preview = self
                .redactor
                .redact_and_bound(&String::from_utf8_lossy(&body), ERROR_PREVIEW_MAX_CHARS);
            anyhow::bail!("OAuth metadata endpoint '{url}' returned HTTP {status}: {preview}");
        }

        let parsed: T = serde_json::from_slice(&body).map_err(|err| {
            anyhow::anyhow!(
                "failed to parse OAuth metadata JSON from '{}': {}",
                url,
                self.redactor.redact(&err.to_string())
            )
        })?;
        Ok(Some(parsed))
    }

    async fn fetch_token(
        &self,
        discovered: &DiscoveredOAuthConfig,
        scope: Option<&str>,
    ) -> Result<(String, Duration)> {
        let require_https = self.mcp_url.scheme() == "https";
        validate_discovered_url(
            discovered.token_endpoint.as_str(),
            require_https,
            self.require_public_oauth,
        )?;

        let form_body = {
            let mut serializer = form_urlencoded::Serializer::new(String::new());
            serializer.append_pair("grant_type", "client_credentials");
            if let Some(scope) = scope.map(str::trim).filter(|s| !s.is_empty()) {
                serializer.append_pair("scope", scope);
            }
            if discovered.auth_method == TokenAuthMethod::ClientSecretPost {
                serializer.append_pair("client_id", &self.client_id);
                serializer.append_pair("client_secret", &self.client_secret);
            }
            serializer.finish()
        };

        let mut request = self
            .client
            .post(discovered.token_endpoint.as_str())
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(ACCEPT, "application/json")
            .body(form_body);

        if discovered.auth_method == TokenAuthMethod::ClientSecretBasic {
            request = request.header(AUTHORIZATION, format!("Basic {}", self.basic_auth_encoded));
        }

        let response = request.send().await.map_err(|err| {
            anyhow::anyhow!(
                "OAuth token request failed: {}",
                self.redactor.redact(&err.to_string())
            )
        })?;

        let status = response.status();
        let body = read_bounded_oauth_body(response, &self.redactor).await?;
        if !status.is_success() {
            let preview = self
                .redactor
                .redact_and_bound(&String::from_utf8_lossy(&body), ERROR_PREVIEW_MAX_CHARS);
            anyhow::bail!("OAuth token endpoint returned HTTP {status}: {preview}");
        }

        let parsed: TokenResponse = serde_json::from_slice(&body).map_err(|err| {
            anyhow::anyhow!(
                "failed to parse OAuth token response: {}",
                self.redactor.redact(&err.to_string())
            )
        })?;
        if let Some(ref token_type) = parsed.token_type {
            if !token_type.trim().eq_ignore_ascii_case("bearer") {
                anyhow::bail!(
                    "OAuth token response returned unsupported token_type '{token_type}'"
                );
            }
        }
        if parsed.access_token.is_empty()
            || parsed.access_token.chars().any(char::is_whitespace)
            || HeaderValue::from_str(&format!("Bearer {}", parsed.access_token)).is_err()
        {
            anyhow::bail!("OAuth token response contained an invalid access_token header value");
        }

        self.redactor.add_runtime_secret(&parsed.access_token);
        let expires_in_secs = parsed
            .expires_in
            .unwrap_or(DEFAULT_TOKEN_EXPIRES_IN_SECS)
            .min(MAX_TOKEN_EXPIRES_IN_SECS);
        Ok((parsed.access_token, Duration::from_secs(expires_in_secs)))
    }
}

fn rfc6749_form_encode(value: &str) -> String {
    form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn encode_basic_client_credentials(client_id: &str, client_secret: &str) -> String {
    let encoded_id = rfc6749_form_encode(client_id);
    let encoded_secret = rfc6749_form_encode(client_secret);
    STANDARD.encode(format!("{encoded_id}:{encoded_secret}"))
}

fn mcp_url_requires_public_oauth(mcp_url: &Url) -> bool {
    match mcp_url.host() {
        Some(Host::Ipv4(ip)) => is_public_ip(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => is_public_ip(IpAddr::V6(ip)),
        Some(Host::Domain(domain)) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            lower != "localhost" && !lower.ends_with(".localhost")
        }
        None => true,
    }
}

fn validate_discovered_url(raw: &str, require_https: bool, require_public: bool) -> Result<Url> {
    let url = validate_explicit_mcp_http_url(raw)?;
    if require_https && url.scheme() != "https" {
        anyhow::bail!("OAuth URL must use https when MCP endpoint uses https");
    }
    if require_public {
        match url.host() {
            Some(Host::Ipv4(ip)) if !is_public_ip(IpAddr::V4(ip)) => {
                anyhow::bail!(
                    "OAuth URL cannot target private or loopback IP '{ip}' for a public MCP server"
                );
            }
            Some(Host::Ipv6(ip)) if !is_public_ip(IpAddr::V6(ip)) => {
                anyhow::bail!(
                    "OAuth URL cannot target private or loopback IP '{ip}' for a public MCP server"
                );
            }
            Some(Host::Domain(domain)) => {
                let lower = domain.trim_end_matches('.').to_ascii_lowercase();
                if lower == "localhost" || lower.ends_with(".localhost") {
                    anyhow::bail!("OAuth URL cannot target localhost for a public MCP server");
                }
            }
            _ => {}
        }
    }
    Ok(url)
}

async fn read_bounded_oauth_body(
    mut response: reqwest::Response,
    redactor: &SecretRedactor,
) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_OAUTH_RESPONSE_BYTES as u64)
    {
        anyhow::bail!(
            "OAuth response body exceeded maximum allowed size of {MAX_OAUTH_RESPONSE_BYTES} bytes"
        );
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        anyhow::anyhow!(
            "failed to read OAuth response body: {}",
            redactor.redact(&err.to_string())
        )
    })? {
        if chunk.len() > MAX_OAUTH_RESPONSE_BYTES.saturating_sub(body.len()) {
            anyhow::bail!(
                "OAuth response body exceeded maximum allowed size of {MAX_OAUTH_RESPONSE_BYTES} bytes"
            );
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// 跨多条 `WWW-Authenticate` 响应头解析并合并 `Bearer` 方案的 `resource_metadata` 与 `scope` 参数。
pub(crate) fn parse_www_authenticate_headers<'a>(
    headers: impl IntoIterator<Item = &'a str>,
) -> OAuthChallenge {
    let mut merged = OAuthChallenge::default();
    for header in headers {
        let parsed = parse_www_authenticate_challenge(header);
        if parsed.resource_metadata.is_some() {
            merged.resource_metadata = parsed.resource_metadata;
        }
        if parsed.scope.is_some() {
            merged.scope = parsed.scope;
        }
    }
    merged
}

/// 解析单条 HTTP `WWW-Authenticate` 挑战头中的 `Bearer` 参数，隔离 `Basic` 等其他认证方案防止覆盖。
pub(crate) fn parse_www_authenticate_challenge(header: &str) -> OAuthChallenge {
    let mut challenge = OAuthChallenge::default();
    let mut current_scheme: Option<String> = None;
    let mut chars = header.chars().peekable();

    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() || ch == ',' || ch == ';' {
            chars.next();
            continue;
        }

        let mut token = String::new();
        while let Some(&next) = chars.peek() {
            if next.is_ascii_alphanumeric() || matches!(next, '_' | '-' | '.') {
                token.push(next);
                chars.next();
            } else {
                break;
            }
        }
        if token.is_empty() {
            chars.next();
            continue;
        }

        while let Some(&next) = chars.peek() {
            if next.is_whitespace() {
                chars.next();
            } else {
                break;
            }
        }

        if chars.peek() != Some(&'=') {
            current_scheme = Some(token.to_ascii_lowercase());
            continue;
        }
        chars.next();

        while let Some(&next) = chars.peek() {
            if next.is_whitespace() {
                chars.next();
            } else {
                break;
            }
        }

        let value = if chars.peek() == Some(&'"') {
            chars.next();
            let mut val = String::new();
            while let Some(next) = chars.next() {
                match next {
                    '"' => break,
                    '\\' => {
                        if let Some(escaped) = chars.next() {
                            val.push(escaped);
                        }
                    }
                    other => val.push(other),
                }
            }
            val
        } else {
            let mut val = String::new();
            while let Some(&next) = chars.peek() {
                if next == ',' || next == ';' || next.is_whitespace() {
                    break;
                }
                val.push(next);
                chars.next();
            }
            val
        };

        if value.is_empty() || current_scheme.as_deref() != Some("bearer") {
            continue;
        }
        match token.to_ascii_lowercase().as_str() {
            "resource_metadata" => challenge.resource_metadata = Some(value),
            "scope" => challenge.scope = Some(value),
            _ => {}
        }
    }

    challenge
}
