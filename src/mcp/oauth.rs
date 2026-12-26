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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn read_request(sock: &mut tokio::net::TcpStream) -> Option<(String, String, String)> {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        let header_end = loop {
            let n = sock.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let header_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let mut lines = header_str.lines();
        let request_line = lines.next()?.to_string();
        let mut content_length = 0usize;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
        }
        while buf.len() < header_end + content_length {
            let n = sock.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let body =
            String::from_utf8_lossy(&buf[header_end..header_end + content_length]).to_string();
        Some((request_line, header_str, body))
    }

    #[test]
    fn parses_www_authenticate_bearer_params_without_basic_shadowing() {
        let c1 = parse_www_authenticate_challenge(
            r#"Bearer realm="mcp", error_description="ignore scope=fake", resource_metadata="https://mcp.example.com/.well-known/oauth-protected-resource", scope="mcp:read mcp:write""#,
        );
        assert_eq!(
            c1.resource_metadata.as_deref(),
            Some("https://mcp.example.com/.well-known/oauth-protected-resource")
        );
        assert_eq!(c1.scope.as_deref(), Some("mcp:read mcp:write"));

        // Basic before or after Bearer must never shadow or overwrite Bearer parameters
        let c2 = parse_www_authenticate_challenge(
            r#"Basic realm="admin", scope="wrong", Bearer resource_metadata="http://127.0.0.1:9000/prm", scope="tools:call", Basic realm="tail", scope="also-wrong""#,
        );
        assert_eq!(
            c2.resource_metadata.as_deref(),
            Some("http://127.0.0.1:9000/prm")
        );
        assert_eq!(c2.scope.as_deref(), Some("tools:call"));

        // Multiple WWW-Authenticate header lines preserve Bearer even when Basic is last
        let merged = parse_www_authenticate_headers([
            r#"Basic realm="first", scope="bad1""#,
            r#"Bearer resource_metadata="https://mcp.example.com/prm", scope="mcp:tools""#,
            r#"Basic realm="last", scope="bad2""#,
        ]);
        assert_eq!(
            merged.resource_metadata.as_deref(),
            Some("https://mcp.example.com/prm")
        );
        assert_eq!(merged.scope.as_deref(), Some("mcp:tools"));

        // Basic-only header yields empty challenge
        let basic_only = parse_www_authenticate_challenge(
            r#"Basic realm="admin", scope="not-bearer", resource_metadata="https://evil.example""#,
        );
        assert_eq!(basic_only, OAuthChallenge::default());
    }

    #[test]
    fn rfc6749_basic_encoding_handles_colons_and_reserved_chars() {
        let encoded = encode_basic_client_credentials("org:app+1", "sec+ret/with=val%20");
        let decoded = String::from_utf8(STANDARD.decode(&encoded).unwrap()).unwrap();
        assert_eq!(decoded, "org%3Aapp%2B1:sec%2Bret%2Fwith%3Dval%2520");
    }

    #[test]
    fn discovered_url_validation_blocks_https_downgrade_imds_and_public_to_private_ssrf() {
        assert!(validate_discovered_url("http://auth.example.com/token", true, true).is_err());
        assert!(validate_discovered_url("https://auth.example.com/token", true, true).is_ok());
        assert!(
            validate_discovered_url("http://169.254.169.254/latest/meta-data", false, false)
                .is_err()
        );
        assert!(
            validate_discovered_url("https://user:pass@auth.example.com/token", true, true)
                .is_err()
        );
        assert!(validate_discovered_url("http://127.0.0.1:8080/token", false, false).is_ok());
        // Public MCP server must reject discovered private/loopback/localhost OAuth endpoints
        assert!(validate_discovered_url("https://127.0.0.1/token", true, true).is_err());
        assert!(validate_discovered_url("https://10.0.0.1/token", true, true).is_err());
        assert!(validate_discovered_url("https://[::1]/token", true, true).is_err());
        assert!(validate_discovered_url("https://localhost/token", true, true).is_err());
        assert!(validate_discovered_url("https://sub.localhost/token", true, true).is_err());
    }

    #[tokio::test]
    async fn oidc_fallback_and_client_secret_post_with_scope_persistence_and_dedup() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let token_hits = Arc::new(AtomicUsize::new(0));
        let token_hits_srv = token_hits.clone();
        let seen_bodies = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_bodies_srv = seen_bodies.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let token_hits_srv = token_hits_srv.clone();
                let seen_bodies_srv = seen_bodies_srv.clone();
                tokio::spawn(async move {
                    let Some((req_line, headers, body)) = read_request(&mut sock).await else {
                        return;
                    };
                    let path = req_line.split_whitespace().nth(1).unwrap_or("");
                    match path {
                        "/.well-known/oauth-protected-resource/mcp"
                        | "/.well-known/oauth-protected-resource"
                        | "/.well-known/oauth-authorization-server" => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                                .await;
                        }
                        "/.well-known/openid-configuration" => {
                            let payload = serde_json::json!({
                                "token_endpoint": format!("http://{addr}/oauth/token"),
                                "token_endpoint_auth_methods_supported": ["client_secret_post"]
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        "/oauth/token" => {
                            assert!(
                                !headers
                                    .to_ascii_lowercase()
                                    .contains("authorization: basic"),
                                "client_secret_post must not send Basic header"
                            );
                            assert!(body.contains("grant_type=client_credentials"));
                            assert!(body.contains("client_id=cid-post"));
                            assert!(body.contains("client_secret=super%2Bsecret%2Fpost"));
                            seen_bodies_srv.lock().unwrap().push(body);
                            let hit = token_hits_srv.fetch_add(1, Ordering::SeqCst) + 1;
                            // Issue short TTL on hit 2 so subsequent get_access_token refreshes immediately
                            let ttl = if hit == 2 { 1 } else { 600 };
                            let payload = serde_json::json!({
                                "access_token": format!("live-post-token-{hit}"),
                                "expires_in": ttl
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        _ => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                                .await;
                        }
                    }
                });
            }
        });

        let redactor = SecretRedactor::default();
        let mcp_url = Url::parse(&format!("http://{addr}/mcp")).unwrap();
        let provider = OAuthTokenProvider::new(
            mcp_url,
            "cid-post".to_string(),
            "super+secret/post".to_string(),
            redactor.clone(),
        )
        .unwrap();

        let tok1 = provider.get_access_token().await.unwrap();
        let tok2 = provider.get_access_token().await.unwrap();
        assert_eq!(tok1, "live-post-token-1");
        assert_eq!(tok2, "live-post-token-1");
        assert_eq!(token_hits.load(Ordering::SeqCst), 1);

        // SecretRedactor scrubs raw client_secret, form-encoded client_secret, and dynamic access_token
        let redacted = redactor.redact(
            "err with super+secret/post and super%2Bsecret%2Fpost and Bearer live-post-token-1",
        );
        assert!(!redacted.contains("super+secret/post"));
        assert!(!redacted.contains("super%2Bsecret%2Fpost"));
        assert!(!redacted.contains("live-post-token-1"));

        // force_refresh learns scope="mcp:read" (hit 2 returns expires_in=1 -> inside 30s refresh margin)
        let challenge = OAuthChallenge {
            resource_metadata: None,
            scope: Some("mcp:read".to_string()),
        };
        let tok3 = provider
            .force_refresh(Some("live-post-token-1"), Some(&challenge))
            .await
            .unwrap();
        assert_eq!(tok3, "live-post-token-2");
        assert_eq!(token_hits.load(Ordering::SeqCst), 2);

        // Subsequent get_access_token refreshes expired tok3 AND preserves learned scope="mcp:read"
        let tok4 = provider.get_access_token().await.unwrap();
        assert_eq!(tok4, "live-post-token-3");
        assert_eq!(token_hits.load(Ordering::SeqCst), 3);
        let bodies = seen_bodies.lock().unwrap().clone();
        assert!(bodies[1].contains("scope=mcp%3Aread"));
        assert!(bodies[2].contains("scope=mcp%3Aread"));

        // Concurrent 401 on stale token "live-post-token-2" reuses fresh "live-post-token-3" without extra /token hit
        let reused = provider
            .force_refresh(Some("live-post-token-2"), Some(&challenge))
            .await
            .unwrap();
        assert_eq!(reused, "live-post-token-3");
        assert_eq!(token_hits.load(Ordering::SeqCst), 3);

        server.abort();
    }

    #[tokio::test]
    async fn path_inserted_oidc_discovery_and_invalid_access_token_rejection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let path_oidc_hits = Arc::new(AtomicUsize::new(0));
        let path_oidc_hits_s = path_oidc_hits.clone();
        let token_attempt = Arc::new(AtomicUsize::new(0));
        let token_attempt_s = token_attempt.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let path_oidc_hits_s = path_oidc_hits_s.clone();
                let token_attempt_s = token_attempt_s.clone();
                tokio::spawn(async move {
                    let Some((req_line, headers, _body)) = read_request(&mut sock).await else {
                        return;
                    };
                    let path = req_line.split_whitespace().nth(1).unwrap_or("");
                    match path {
                        "/.well-known/oauth-protected-resource/mcp" => {
                            let payload = serde_json::json!({
                                "authorization_servers": [format!("http://{addr}/tenant1")]
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        "/.well-known/oauth-authorization-server/tenant1" => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                                .await;
                        }
                        "/.well-known/openid-configuration/tenant1" => {
                            path_oidc_hits_s.fetch_add(1, Ordering::SeqCst);
                            let payload = serde_json::json!({
                                "token_endpoint": format!("http://{addr}/token")
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        "/token" => {
                            let expected_basic =
                                encode_basic_client_credentials("org:cid", "p+w/s=1");
                            assert!(headers.contains(&format!("Basic {expected_basic}")));
                            let n = token_attempt_s.fetch_add(1, Ordering::SeqCst);
                            let bad_or_good = if n == 0 {
                                "bad\r\nX-Injected: 1"
                            } else {
                                "clean-token-ok"
                            };
                            let payload = serde_json::json!({
                                "access_token": bad_or_good,
                                "expires_in": 300
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        _ => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                                .await;
                        }
                    }
                });
            }
        });

        let provider = OAuthTokenProvider::new(
            Url::parse(&format!("http://{addr}/mcp")).unwrap(),
            "org:cid".to_string(),
            "p+w/s=1".to_string(),
            SecretRedactor::default(),
        )
        .unwrap();

        // First attempt returns CRLF access_token -> must be rejected and NOT cached
        let err = provider.get_access_token().await.unwrap_err();
        assert!(err.to_string().contains("invalid access_token"));
        assert_eq!(path_oidc_hits.load(Ordering::SeqCst), 1);

        // Second attempt gets clean token -> succeeds
        let tok = provider.get_access_token().await.unwrap();
        assert_eq!(tok, "clean-token-ok");

        server.abort();
    }

    #[tokio::test]
    async fn force_refresh_failure_does_not_poison_learned_scope_and_rejects_non_bearer_type() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_bodies = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_bodies_srv = seen_bodies.clone();
        let token_step = Arc::new(AtomicUsize::new(0));
        let token_step_srv = token_step.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let seen_bodies_srv = seen_bodies_srv.clone();
                let token_step_srv = token_step_srv.clone();
                tokio::spawn(async move {
                    let Some((req_line, _headers, body)) = read_request(&mut sock).await else {
                        return;
                    };
                    let path = req_line.split_whitespace().nth(1).unwrap_or("");
                    match path {
                        "/.well-known/oauth-protected-resource/mcp"
                        | "/.well-known/oauth-protected-resource" => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                                .await;
                        }
                        "/.well-known/oauth-authorization-server" => {
                            let payload = serde_json::json!({
                                "token_endpoint": format!("http://{addr}/oauth/token")
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        "/oauth/token" => {
                            seen_bodies_srv.lock().unwrap().push(body.clone());
                            let step = token_step_srv.fetch_add(1, Ordering::SeqCst);
                            let resp = match step {
                                0 => {
                                    // Non-Bearer token_type must be rejected
                                    let payload = serde_json::json!({
                                        "access_token": "dpop-tok",
                                        "token_type": "DPoP",
                                        "expires_in": 300
                                    })
                                    .to_string();
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                        payload.len(),
                                        payload
                                    )
                                }
                                1 => {
                                    let payload = serde_json::json!({
                                        "access_token": "good-tok-1",
                                        "token_type": "Bearer",
                                        "expires_in": 1
                                    })
                                    .to_string();
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                        payload.len(),
                                        payload
                                    )
                                }
                                2 => "HTTP/1.1 400 Bad Request\r\nContent-Length: 13\r\n\r\ninvalid_scope".to_string(),
                                _ => {
                                    let payload = serde_json::json!({
                                        "access_token": "good-tok-2",
                                        "token_type": "bearer",
                                        "expires_in": 300
                                    })
                                    .to_string();
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                        payload.len(),
                                        payload
                                    )
                                }
                            };
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        _ => {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                                .await;
                        }
                    }
                });
            }
        });

        let provider = OAuthTokenProvider::new(
            Url::parse(&format!("http://{addr}/mcp")).unwrap(),
            "cid".to_string(),
            "secret".to_string(),
            SecretRedactor::default(),
        )
        .unwrap();

        // Step 0: DPoP token_type rejected
        let dpop_err = provider.get_access_token().await.unwrap_err();
        assert!(dpop_err.to_string().contains("token_type"));

        // Step 1: initial Bearer token succeeds
        assert_eq!(provider.get_access_token().await.unwrap(), "good-tok-1");

        // Step 2: force_refresh with bogus scope fails -> must NOT poison learned_scope
        let bogus_challenge = OAuthChallenge {
            resource_metadata: None,
            scope: Some("bogus:scope".to_string()),
        };
        assert!(provider
            .force_refresh(Some("good-tok-1"), Some(&bogus_challenge))
            .await
            .is_err());

        // Also verify a failed rm_changed discovery does NOT poison prior discovered config
        let blocked_rm_challenge = OAuthChallenge {
            resource_metadata: Some("http://169.254.169.254/latest/meta-data".to_string()),
            scope: Some("also-bogus:scope".to_string()),
        };
        assert!(provider
            .force_refresh(Some("good-tok-1"), Some(&blocked_rm_challenge))
            .await
            .is_err());

        // Step 3: next get_access_token succeeds without carrying the rejected bogus:scope
        assert_eq!(provider.get_access_token().await.unwrap(), "good-tok-2");
        let bodies = seen_bodies.lock().unwrap();
        assert_eq!(bodies.len(), 4);
        assert!(!bodies[3].contains("bogus"));

        server.abort();
    }
}
