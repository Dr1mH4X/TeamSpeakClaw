use std::borrow::Cow;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::stream::{self, BoxStream};
use futures_util::StreamExt;
use http::header::{HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE};
use http::{HeaderMap, StatusCode};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use rmcp::model::{
    ClientJsonRpcMessage, ClientRequest, ErrorData, JsonRpcMessage, ServerJsonRpcMessage,
};
use rmcp::transport::common::client_side_sse::{ExponentialBackoff, SseRetryPolicy};
use rmcp::transport::streamable_http_client::{
    AuthRequiredError, HttpStatusError, InsufficientScopeError, SseError, StreamableHttpClient,
    StreamableHttpError, StreamableHttpPostResponse, StreamableHttpResponseLimits,
};
use sse_stream::{Sse, SseStream};

use crate::config::mcp::{is_allowed_mcp_ip, is_public_ip, validate_explicit_mcp_http_url};
use crate::mcp::oauth::{parse_www_authenticate_headers, OAuthTokenProvider};
use crate::mcp::redact::SecretRedactor;

const HEADER_SESSION_ID: &str = "Mcp-Session-Id";
const HEADER_LAST_EVENT_ID: &str = "Last-Event-Id";
const EVENT_STREAM_MIME_TYPE: &str = "text/event-stream";
const JSON_MIME_TYPE: &str = "application/json";

const DNS_TIMEOUT_SECS: u64 = 5;
const CONNECT_TIMEOUT_SECS: u64 = 10;
const SSE_MAX_RECONNECT_ATTEMPTS: usize = 5;
const SSE_MAX_RECONNECT_DELAY_SECS: u64 = 30;
const MAX_RETRY_AFTER_BYTES: usize = 128;
const JSON_RPC_BODY_PREVIEW_LEN: usize = 256;
const ERROR_REDACTION_READ_HEADROOM: usize = 4096;
const BODY_READ_FAILURE: &str = "<failed to read response body>";

/// Reserved headers rejected when passed through `rmcp`'s `custom_headers` argument
/// (`MCP-Protocol-Version` is allowed because rmcp's worker injects it post-init).
const WORKER_RESERVED_HEADERS: &[&str] = &[
    "accept",
    "authorization",
    HEADER_SESSION_ID,
    HEADER_LAST_EVENT_ID,
];

#[derive(Debug, thiserror::Error)]
pub(crate) enum McpHttpError {
    #[error("{0}")]
    Request(String),
    #[error("SSRF policy blocked MCP endpoint: {0}")]
    BlockedEndpoint(String),
}

#[derive(Debug, thiserror::Error)]
enum BoundedSseStreamError {
    #[error("{0}")]
    Source(String),
    #[error("SSE event exceeded the maximum size of {max_size} bytes")]
    EventTooLarge { max_size: usize },
}

/// DNS resolver that resolves hostnames with a bounded timeout and rejects any
/// hostname resolving to an address disallowed by MCP network policy (or non-public
/// addresses when `public_only` is enabled, e.g. OAuth discovery for a public MCP server).
#[derive(Debug, Default)]
pub(crate) struct McpDnsResolver {
    public_only: bool,
}

impl Resolve for McpDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        let public_only = self.public_only;
        Box::pin(async move {
            let resolved = tokio::time::timeout(
                Duration::from_secs(DNS_TIMEOUT_SECS),
                tokio::net::lookup_host((host.as_str(), 0)),
            )
            .await
            .map_err(|_| {
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("DNS lookup timed out for MCP host '{host}'"),
                )) as Box<dyn std::error::Error + Send + Sync>
            })?
            .map_err(|err| {
                Box::new(std::io::Error::new(
                    err.kind(),
                    format!("DNS lookup failed for MCP host '{host}': {err}"),
                )) as Box<dyn std::error::Error + Send + Sync>
            })?;

            let mut addresses: Vec<SocketAddr> = Vec::new();
            for address in resolved {
                let allowed = if public_only {
                    is_public_ip(address.ip())
                } else {
                    is_allowed_mcp_ip(address.ip())
                };
                if !allowed {
                    return Err(Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!(
                            "MCP host '{host}' resolved to disallowed IP address {}",
                            address.ip()
                        ),
                    ))
                        as Box<dyn std::error::Error + Send + Sync>);
                }
                if !addresses.contains(&address) {
                    addresses.push(address);
                }
            }

            if addresses.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    format!("MCP host '{host}' resolved to no addresses"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }

            let iter: Addrs = Box::new(addresses.into_iter());
            Ok(iter)
        })
    }
}

/// 构建 MCP 出站 `reqwest::Client`（供 Streamable HTTP 与 OAuth 2.0 发现/换票共用）。
pub(crate) fn build_mcp_http_client(
    request_timeout: Option<Duration>,
    public_only: bool,
) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .dns_resolver(Arc::new(McpDnsResolver { public_only }))
        .user_agent(format!("TeamSpeakClaw/{}", env!("CARGO_PKG_VERSION")));
    if let Some(timeout) = request_timeout {
        builder = builder.timeout(timeout);
    }
    builder.build().context("failed to build MCP HTTP client")
}

#[derive(Debug)]
struct McpSseRetryPolicy {
    sse_event_too_large: Arc<AtomicBool>,
    backoff: ExponentialBackoff,
}

impl SseRetryPolicy for McpSseRetryPolicy {
    fn retry(&self, current_times: usize) -> Option<Duration> {
        if self.sse_event_too_large.load(Ordering::Acquire) {
            return None;
        }
        self.backoff.retry(current_times)
    }
}

/// Custom `rmcp::transport::streamable_http_client::StreamableHttpClient` built on
/// TeamSpeakClaw's existing `reqwest 0.12` (`rustls-tls` + `ring`), enforcing fail-closed
/// IP/DNS pinning, no redirects, no proxy, optional headless OAuth 2.0 Bearer auth with
/// automatic 401 refresh + 1x retry, secret redaction, and bounded JSON/SSE/error limits.
#[derive(Clone)]
pub(crate) struct McpHttpClient {
    client: reqwest::Client,
    oauth: Option<Arc<OAuthTokenProvider>>,
    redactor: SecretRedactor,
    sse_event_too_large: Arc<AtomicBool>,
}

impl McpHttpClient {
    pub(crate) fn new(
        oauth: Option<Arc<OAuthTokenProvider>>,
        redactor: SecretRedactor,
    ) -> Result<Self> {
        let client = build_mcp_http_client(None, false)?;
        Ok(Self {
            client,
            oauth,
            redactor,
            sse_event_too_large: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn sse_retry_policy(&self) -> Arc<dyn SseRetryPolicy> {
        let mut backoff = ExponentialBackoff::default();
        backoff.max_times = Some(SSE_MAX_RECONNECT_ATTEMPTS);
        backoff.max_delay = Some(Duration::from_secs(SSE_MAX_RECONNECT_DELAY_SECS));
        Arc::new(McpSseRetryPolicy {
            sse_event_too_large: self.sse_event_too_large.clone(),
            backoff,
        })
    }

    fn validate_uri(&self, uri: &str) -> Result<(), StreamableHttpError<McpHttpError>> {
        validate_explicit_mcp_http_url(uri).map_err(|err| {
            StreamableHttpError::Client(McpHttpError::BlockedEndpoint(
                self.redactor.redact(&err.to_string()),
            ))
        })?;
        Ok(())
    }

    fn map_reqwest_err(&self, err: reqwest::Error) -> StreamableHttpError<McpHttpError> {
        StreamableHttpError::Client(McpHttpError::Request(
            self.redactor.redact(&err.to_string()),
        ))
    }

    fn map_oauth_err(&self, err: anyhow::Error) -> StreamableHttpError<McpHttpError> {
        StreamableHttpError::Client(McpHttpError::Request(
            self.redactor.redact(&err.to_string()),
        ))
    }

    async fn resolve_bearer_token(
        &self,
        auth_header: Option<String>,
    ) -> Result<Option<String>, StreamableHttpError<McpHttpError>> {
        if let Some(ref oauth) = self.oauth {
            let token = oauth
                .get_access_token()
                .await
                .map_err(|err| self.map_oauth_err(err))?;
            Ok(Some(token))
        } else {
            Ok(auth_header)
        }
    }

    async fn refresh_after_unauthorized(
        &self,
        failed_token: Option<&str>,
        headers: &HeaderMap,
    ) -> Result<Option<String>, StreamableHttpError<McpHttpError>> {
        let Some(ref oauth) = self.oauth else {
            return Ok(None);
        };
        let raw_headers = collect_www_authenticate_headers(headers)?;
        let challenge =
            (!raw_headers.is_empty()).then(|| parse_www_authenticate_headers(raw_headers));
        let fresh_token = oauth
            .force_refresh(failed_token, challenge.as_ref())
            .await
            .map_err(|err| self.map_oauth_err(err))?;
        Ok(Some(fresh_token))
    }

    fn apply_headers(
        &self,
        mut builder: reqwest::RequestBuilder,
        auth_token: Option<&str>,
        custom_headers: &HashMap<HeaderName, HeaderValue>,
    ) -> Result<reqwest::RequestBuilder, StreamableHttpError<McpHttpError>> {
        for (name, value) in custom_headers {
            validate_worker_custom_header(name)
                .map_err(StreamableHttpError::ReservedHeaderConflict)?;
            builder = builder.header(name, value);
        }
        if let Some(auth_header) = auth_token {
            builder = builder.bearer_auth(auth_header);
        }
        Ok(builder)
    }

    async fn send_get_stream_request(
        &self,
        uri: &str,
        session_id: Option<&str>,
        last_event_id: Option<&str>,
        bearer_token: Option<&str>,
        custom_headers: &HashMap<HeaderName, HeaderValue>,
    ) -> Result<reqwest::Response, StreamableHttpError<McpHttpError>> {
        let mut request = self.client.get(uri);
        request = self.apply_headers(request, bearer_token, custom_headers)?;
        request = request.header(ACCEPT, [EVENT_STREAM_MIME_TYPE, JSON_MIME_TYPE].join(", "));
        if let Some(session_id) = session_id {
            request = request.header(HEADER_SESSION_ID, session_id);
        }
        if let Some(last_event_id) = last_event_id {
            request = request.header(HEADER_LAST_EVENT_ID, last_event_id);
        }
        request
            .send()
            .await
            .map_err(|err| self.map_reqwest_err(err))
    }

    async fn send_delete_session_request(
        &self,
        uri: &str,
        session_id: &str,
        bearer_token: Option<&str>,
        custom_headers: &HashMap<HeaderName, HeaderValue>,
    ) -> Result<reqwest::Response, StreamableHttpError<McpHttpError>> {
        let mut request = self.client.delete(uri);
        request = self.apply_headers(request, bearer_token, custom_headers)?;
        request = request.header(HEADER_SESSION_ID, session_id);
        request
            .send()
            .await
            .map_err(|err| self.map_reqwest_err(err))
    }

    async fn send_post_message_request(
        &self,
        uri: &str,
        message: &ClientJsonRpcMessage,
        session_id: Option<&str>,
        bearer_token: Option<&str>,
        custom_headers: &HashMap<HeaderName, HeaderValue>,
    ) -> Result<reqwest::Response, StreamableHttpError<McpHttpError>> {
        let mut request = self.client.post(uri);
        request = self.apply_headers(request, bearer_token, custom_headers)?;
        request = request.header(ACCEPT, [EVENT_STREAM_MIME_TYPE, JSON_MIME_TYPE].join(", "));
        if let Some(session_id) = session_id {
            request = request.header(HEADER_SESSION_ID, session_id);
        }
        request
            .json(message)
            .send()
            .await
            .map_err(|err| self.map_reqwest_err(err))
    }
}

impl StreamableHttpClient for McpHttpClient {
    type Error = McpHttpError;

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, StreamableHttpError<Self::Error>> {
        self.get_stream_with_max_sse_event_size(
            uri,
            session_id,
            last_event_id,
            auth_header,
            custom_headers,
            StreamableHttpResponseLimits::default().max_sse_event_size,
        )
        .await
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, StreamableHttpError<Self::Error>> {
        self.validate_uri(&uri)?;

        let token = self.resolve_bearer_token(auth_header).await?;
        let session_was_attached = session_id.is_some();
        let mut response = self
            .send_get_stream_request(
                uri.as_ref(),
                session_id.as_deref(),
                last_event_id.as_deref(),
                token.as_deref(),
                &custom_headers,
            )
            .await?;

        if response.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh_token) = self
                .refresh_after_unauthorized(token.as_deref(), response.headers())
                .await?
            {
                response = self
                    .send_get_stream_request(
                        uri.as_ref(),
                        session_id.as_deref(),
                        last_event_id.as_deref(),
                        Some(fresh_token.as_str()),
                        &custom_headers,
                    )
                    .await?;
            }
        }

        let status = response.status();
        if status == StatusCode::METHOD_NOT_ALLOWED {
            return Err(StreamableHttpError::ServerDoesNotSupportSse);
        }
        if status == StatusCode::NOT_FOUND && session_was_attached {
            return Err(StreamableHttpError::SessionExpired);
        }
        if status.is_redirection() {
            return Err(StreamableHttpError::UnexpectedServerResponse(Cow::Owned(
                format!("HTTP {status}"),
            )));
        }
        if let Some(auth_err) = check_auth_challenge(status, response.headers(), &self.redactor)? {
            return Err(auth_err);
        }
        if let Some(http_err) = http_status_error(status, response.headers()) {
            return Err(http_err.into());
        }
        if !status.is_success() {
            return Err(StreamableHttpError::UnexpectedServerResponse(Cow::Owned(
                format!("HTTP {status}"),
            )));
        }

        match response.headers().get(CONTENT_TYPE) {
            Some(ct) => {
                if !media_type_is(ct.as_bytes(), EVENT_STREAM_MIME_TYPE)
                    && !media_type_is(ct.as_bytes(), JSON_MIME_TYPE)
                {
                    return Err(StreamableHttpError::UnexpectedContentType(Some(
                        self.redactor
                            .redact(&String::from_utf8_lossy(ct.as_bytes())),
                    )));
                }
            }
            None => return Err(StreamableHttpError::UnexpectedContentType(None)),
        }

        Ok(bounded_sse_stream(
            response,
            max_sse_event_size,
            self.redactor.clone(),
            self.sse_event_too_large.clone(),
        ))
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), StreamableHttpError<Self::Error>> {
        self.validate_uri(&uri)?;

        let token = self.resolve_bearer_token(auth_header).await?;
        let mut response = self
            .send_delete_session_request(
                uri.as_ref(),
                session_id.as_ref(),
                token.as_deref(),
                &custom_headers,
            )
            .await?;

        if response.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh_token) = self
                .refresh_after_unauthorized(token.as_deref(), response.headers())
                .await?
            {
                response = self
                    .send_delete_session_request(
                        uri.as_ref(),
                        session_id.as_ref(),
                        Some(fresh_token.as_str()),
                        &custom_headers,
                    )
                    .await?;
            }
        }

        let status = response.status();
        if status == StatusCode::METHOD_NOT_ALLOWED || status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        if let Some(auth_err) = check_auth_challenge(status, response.headers(), &self.redactor)? {
            return Err(auth_err);
        }
        if !status.is_success() {
            return Err(StreamableHttpError::UnexpectedServerResponse(Cow::Owned(
                format!("HTTP {status}"),
            )));
        }
        Ok(())
    }

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        self.post_message_with_response_limits(
            uri,
            message,
            session_id,
            auth_header,
            custom_headers,
            StreamableHttpResponseLimits::default(),
        )
        .await
    }

    async fn post_message_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        let mut limits = StreamableHttpResponseLimits::default();
        limits.max_sse_event_size = max_sse_event_size;
        self.post_message_with_response_limits(
            uri,
            message,
            session_id,
            auth_header,
            custom_headers,
            limits,
        )
        .await
    }

    async fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        limits: StreamableHttpResponseLimits,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        self.validate_uri(&uri)?;

        let token = self.resolve_bearer_token(auth_header).await?;
        let session_was_attached = session_id.is_some();
        let mut response = self
            .send_post_message_request(
                uri.as_ref(),
                &message,
                session_id.as_deref(),
                token.as_deref(),
                &custom_headers,
            )
            .await?;

        if response.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh_token) = self
                .refresh_after_unauthorized(token.as_deref(), response.headers())
                .await?
            {
                response = self
                    .send_post_message_request(
                        uri.as_ref(),
                        &message,
                        session_id.as_deref(),
                        Some(fresh_token.as_str()),
                        &custom_headers,
                    )
                    .await?;
            }
        }

        let status = response.status();
        if let Some(auth_err) = check_auth_challenge(status, response.headers(), &self.redactor)? {
            return Err(auth_err);
        }
        if matches!(status, StatusCode::ACCEPTED | StatusCode::NO_CONTENT) {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        if status == StatusCode::NOT_FOUND && session_was_attached {
            return Err(StreamableHttpError::SessionExpired);
        }
        if status.is_redirection() {
            return Err(StreamableHttpError::UnexpectedServerResponse(Cow::Owned(
                format!("HTTP {status}"),
            )));
        }

        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .map(|ct| String::from_utf8_lossy(ct.as_bytes()).to_string());
        let is_json_response = content_type
            .as_deref()
            .is_some_and(|ct| media_type_is(ct.as_bytes(), JSON_MIME_TYPE));

        let status_error = match (
            http_status_error(status, response.headers()),
            is_json_response,
        ) {
            (Some(err), is_json) if !is_json || status == StatusCode::TOO_MANY_REQUESTS => {
                return Err(err.into());
            }
            (err, _) => err,
        };

        let content_length = response.content_length();
        let response_session_id = response
            .headers()
            .get(HEADER_SESSION_ID)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        let awaits_no_response = matches!(
            message,
            ClientJsonRpcMessage::Notification(_)
                | ClientJsonRpcMessage::Response(_)
                | ClientJsonRpcMessage::Error(_)
        );
        if status.is_success() && content_length == Some(0) && awaits_no_response {
            return Ok(StreamableHttpPostResponse::Accepted);
        }

        if !status.is_success() {
            let is_auth_failure =
                matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
            let body = if is_json_response && !is_auth_failure {
                match read_bounded_response(
                    response,
                    content_length,
                    limits.max_json_response_size,
                    &self.redactor,
                )
                .await
                {
                    Ok(raw_body) => {
                        let full_body = String::from_utf8_lossy(&raw_body).into_owned();
                        if let Some(error_message) = parse_json_rpc_error(&full_body) {
                            if let Some(resp) = legacy_discover_response(
                                &message,
                                session_was_attached,
                                status,
                                &full_body,
                            ) {
                                return Ok(resp);
                            }
                            return Ok(StreamableHttpPostResponse::Json(
                                error_message,
                                response_session_id,
                            ));
                        }
                        self.redactor
                            .redact_and_bound(&full_body, limits.max_error_response_size)
                    }
                    Err(err @ StreamableHttpError::ResponseBodyTooLarge { .. }) => {
                        return Err(status_error.map(StreamableHttpError::from).unwrap_or(err));
                    }
                    Err(StreamableHttpError::Client(_)) => {
                        truncated_read_failure(limits.max_error_response_size)
                    }
                    Err(err) => return Err(err),
                }
            } else {
                let read_cap = limits
                    .max_error_response_size
                    .saturating_add(ERROR_REDACTION_READ_HEADROOM);
                match read_truncated_response(response, read_cap, &self.redactor).await {
                    Ok(raw_prefix) => self.redactor.redact_and_bound(
                        &String::from_utf8_lossy(&raw_prefix),
                        limits.max_error_response_size,
                    ),
                    Err(StreamableHttpError::Client(_)) => {
                        truncated_read_failure(limits.max_error_response_size)
                    }
                    Err(err) => return Err(err),
                }
            };

            if let Some(resp) =
                legacy_discover_response(&message, session_was_attached, status, &body)
            {
                return Ok(resp);
            }
            if let Some(err) = status_error {
                return Err(err.into());
            }
            return Err(StreamableHttpError::UnexpectedServerResponse(Cow::Owned(
                format!("HTTP {status}: {body}"),
            )));
        }

        match content_type.as_deref() {
            Some(ct) if media_type_is(ct.as_bytes(), EVENT_STREAM_MIME_TYPE) => {
                let event_stream = bounded_sse_stream(
                    response,
                    limits.max_sse_event_size,
                    self.redactor.clone(),
                    self.sse_event_too_large.clone(),
                );
                Ok(StreamableHttpPostResponse::Sse(
                    event_stream,
                    response_session_id,
                ))
            }
            Some(ct) if media_type_is(ct.as_bytes(), JSON_MIME_TYPE) => {
                let body = read_bounded_response(
                    response,
                    content_length,
                    limits.max_json_response_size,
                    &self.redactor,
                )
                .await?;
                match serde_json::from_slice::<ServerJsonRpcMessage>(&body) {
                    Ok(parsed) => Ok(StreamableHttpPostResponse::Json(
                        parsed,
                        response_session_id,
                    )),
                    Err(err) if awaits_no_response => {
                        tracing::warn!(
                            error = %err,
                            "MCP HTTP notification response was non-JSON-RPC; treating as accepted"
                        );
                        Ok(StreamableHttpPostResponse::Accepted)
                    }
                    Err(err) => Err(StreamableHttpError::UnexpectedServerResponse(Cow::Owned(
                        json_rpc_parse_error_message(&err, &body, &self.redactor),
                    ))),
                }
            }
            _ if awaits_no_response => Ok(StreamableHttpPostResponse::Accepted),
            _ => Err(StreamableHttpError::UnexpectedContentType(
                content_type.map(|ct| self.redactor.redact(&ct)),
            )),
        }
    }
}

fn validate_worker_custom_header(name: &HeaderName) -> Result<(), String> {
    if WORKER_RESERVED_HEADERS
        .iter()
        .any(|reserved| name.as_str().eq_ignore_ascii_case(reserved))
    {
        return Err(name.to_string());
    }
    Ok(())
}

fn collect_www_authenticate_headers(
    headers: &HeaderMap,
) -> Result<Vec<&str>, StreamableHttpError<McpHttpError>> {
    let mut values = Vec::new();
    for header in headers.get_all(WWW_AUTHENTICATE) {
        let value = header.to_str().map_err(|_| {
            StreamableHttpError::UnexpectedServerResponse(Cow::Borrowed(
                "invalid www-authenticate header value",
            ))
        })?;
        values.push(value);
    }
    Ok(values)
}

fn check_auth_challenge(
    status: StatusCode,
    headers: &HeaderMap,
    redactor: &SecretRedactor,
) -> Result<Option<StreamableHttpError<McpHttpError>>, StreamableHttpError<McpHttpError>> {
    if status == StatusCode::UNAUTHORIZED {
        let values = collect_www_authenticate_headers(headers)?;
        if !values.is_empty() {
            let combined = values.join(", ");
            return Ok(Some(StreamableHttpError::AuthRequired(
                AuthRequiredError::new(redactor.redact(&combined)),
            )));
        }
    }
    if status == StatusCode::FORBIDDEN {
        let values = collect_www_authenticate_headers(headers)?;
        if !values.is_empty() {
            let redacted_values: Vec<String> =
                values.iter().map(|value| redactor.redact(value)).collect();
            let scope =
                parse_www_authenticate_headers(redacted_values.iter().map(String::as_str)).scope;
            return Ok(Some(StreamableHttpError::InsufficientScope(
                InsufficientScopeError::new(redacted_values.join(", "), scope),
            )));
        }
    }
    Ok(None)
}

fn http_status_error(status: StatusCode, headers: &HeaderMap) -> Option<HttpStatusError> {
    if status != StatusCode::TOO_MANY_REQUESTS && !status.is_server_error() {
        return None;
    }
    let retry_after = headers
        .get(RETRY_AFTER)
        .filter(|value| value.as_bytes().len() <= MAX_RETRY_AFTER_BYTES)
        .and_then(|value| std::str::from_utf8(value.as_bytes()).ok())
        .map(str::to_owned);
    Some(HttpStatusError::new(status.as_u16(), retry_after))
}

fn media_type_is(value: &[u8], expected: &str) -> bool {
    value
        .split(|byte| *byte == b';')
        .next()
        .and_then(|essence| std::str::from_utf8(essence).ok())
        .is_some_and(|essence| {
            essence
                .trim_matches([' ', '\t'])
                .eq_ignore_ascii_case(expected)
        })
}

fn parse_json_rpc_error(body: &str) -> Option<ServerJsonRpcMessage> {
    match serde_json::from_str::<ServerJsonRpcMessage>(body) {
        Ok(message @ JsonRpcMessage::Error(_)) => Some(message),
        _ => None,
    }
}

fn legacy_discover_response(
    message: &ClientJsonRpcMessage,
    session_was_attached: bool,
    status: StatusCode,
    body: &str,
) -> Option<StreamableHttpPostResponse> {
    if session_was_attached
        || !status.is_client_error()
        || matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
    {
        return None;
    }
    let ClientJsonRpcMessage::Request(request) = message else {
        return None;
    };
    if !matches!(request.request, ClientRequest::DiscoverRequest(_)) {
        return None;
    }
    let error = match serde_json::from_str::<ServerJsonRpcMessage>(body) {
        Ok(ServerJsonRpcMessage::Error(error)) => error.error,
        _ => ErrorData::invalid_request(
            format!("server/discover rejected with HTTP {status}: {body}"),
            None,
        ),
    };
    Some(StreamableHttpPostResponse::Json(
        ServerJsonRpcMessage::error(error, Some(request.id.clone())),
        None,
    ))
}

fn truncated_read_failure(max_error_response_size: usize) -> String {
    BODY_READ_FAILURE[..BODY_READ_FAILURE.len().min(max_error_response_size)].to_owned()
}

fn json_rpc_parse_error_message(
    err: &serde_json::Error,
    body: &[u8],
    redactor: &SecretRedactor,
) -> String {
    let preview = if body.is_empty() {
        "<empty>".to_string()
    } else {
        redactor.redact_and_bound(&String::from_utf8_lossy(body), JSON_RPC_BODY_PREVIEW_LEN)
    };
    format!("could not parse JSON response as ServerJsonRpcMessage: {err}: {preview}")
}

async fn read_bounded_response(
    mut response: reqwest::Response,
    content_length: Option<u64>,
    max_size: usize,
    redactor: &SecretRedactor,
) -> Result<Vec<u8>, StreamableHttpError<McpHttpError>> {
    if content_length.is_some_and(|len| len > max_size as u64) {
        return Err(StreamableHttpError::ResponseBodyTooLarge { max_size });
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        StreamableHttpError::Client(McpHttpError::Request(redactor.redact(&err.to_string())))
    })? {
        if chunk.len() > max_size.saturating_sub(body.len()) {
            return Err(StreamableHttpError::ResponseBodyTooLarge { max_size });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn read_truncated_response(
    mut response: reqwest::Response,
    max_size: usize,
    redactor: &SecretRedactor,
) -> Result<Vec<u8>, StreamableHttpError<McpHttpError>> {
    let mut body = Vec::new();
    while body.len() < max_size {
        let Some(chunk) = response.chunk().await.map_err(|err| {
            StreamableHttpError::Client(McpHttpError::Request(redactor.redact(&err.to_string())))
        })?
        else {
            break;
        };
        let take = chunk.len().min(max_size - body.len());
        body.extend_from_slice(&chunk[..take]);
    }
    Ok(body)
}

#[derive(Debug)]
struct SseEventSizeLimiter {
    max_size: usize,
    retained_size: usize,
    line_size: usize,
    line_is_comment: bool,
    previous_was_cr: bool,
}

impl SseEventSizeLimiter {
    fn new(max_size: usize) -> Self {
        Self {
            max_size,
            retained_size: 0,
            line_size: 0,
            line_is_comment: false,
            previous_was_cr: false,
        }
    }

    fn observe(&mut self, chunk: &[u8]) -> Result<(), ()> {
        for &byte in chunk {
            if self.previous_was_cr {
                self.previous_was_cr = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\r' => {
                    self.finish_line()?;
                    self.previous_was_cr = true;
                }
                b'\n' => self.finish_line()?,
                _ => {
                    if self.line_size == 0 {
                        self.line_is_comment = byte == b':';
                    }
                    self.line_size = self.line_size.saturating_add(1);
                    self.check_limit()?;
                }
            }
        }
        Ok(())
    }

    fn finish_line(&mut self) -> Result<(), ()> {
        if self.line_size == 0 {
            self.retained_size = 0;
        } else if !self.line_is_comment {
            self.retained_size = self
                .retained_size
                .saturating_add(self.line_size)
                .saturating_add(1);
        }
        self.line_size = 0;
        self.line_is_comment = false;
        self.check_limit()
    }

    fn check_limit(&self) -> Result<(), ()> {
        if self.retained_size.saturating_add(self.line_size) > self.max_size {
            Err(())
        } else {
            Ok(())
        }
    }
}

fn bounded_sse_stream(
    response: reqwest::Response,
    max_event_size: usize,
    redactor: SecretRedactor,
    sse_event_too_large: Arc<AtomicBool>,
) -> BoxStream<'static, Result<Sse, SseError>> {
    let chunk_stream = stream::unfold(
        (
            response,
            SseEventSizeLimiter::new(max_event_size),
            redactor,
            sse_event_too_large,
            false,
        ),
        |(mut resp, mut limiter, redactor, sse_event_too_large, failed)| async move {
            if failed {
                return None;
            }
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    if limiter.observe(&chunk).is_err() {
                        sse_event_too_large.store(true, Ordering::Release);
                        Some((
                            Err(BoundedSseStreamError::EventTooLarge {
                                max_size: limiter.max_size,
                            }),
                            (resp, limiter, redactor, sse_event_too_large, true),
                        ))
                    } else {
                        Some((
                            Ok(chunk),
                            (resp, limiter, redactor, sse_event_too_large, false),
                        ))
                    }
                }
                Ok(None) => None,
                Err(err) => {
                    let msg = redactor.redact(&err.to_string());
                    Some((
                        Err(BoundedSseStreamError::Source(msg)),
                        (resp, limiter, redactor, sse_event_too_large, true),
                    ))
                }
            }
        },
    );
    SseStream::from_bytes_stream(chunk_stream).boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::{PingRequest, RequestId};
    use std::collections::BTreeMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use url::Url;

    fn ping_message() -> ClientJsonRpcMessage {
        ClientJsonRpcMessage::request(
            ClientRequest::PingRequest(PingRequest::default()),
            RequestId::Number(1),
        )
    }

    #[tokio::test]
    async fn ssrf_blocks_unspecified_link_local_imds_and_multicast() {
        let client = McpHttpClient::new(None, SecretRedactor::default()).unwrap();

        for always_blocked in [
            "http://0.0.0.0:8080/mcp",
            "http://[::]:8080/mcp",
            "http://169.254.169.254/latest/meta-data",
            "http://[fe80::1]/mcp",
            "http://[::ffff:169.254.169.254]/mcp",
            "http://224.0.0.1/mcp",
        ] {
            let err = client
                .post_message(
                    Arc::from(always_blocked),
                    ping_message(),
                    None,
                    None,
                    HashMap::new(),
                )
                .await
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    StreamableHttpError::Client(McpHttpError::BlockedEndpoint(_))
                ),
                "client must block {always_blocked}, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn allows_loopback_and_handles_protocol_responses_and_size_limits() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_task = tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];

            // Request 1: return 202 Accepted
            let (mut sock, _) = listener.accept().await.unwrap();
            let n = sock.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
            assert!(req_text
                .to_ascii_lowercase()
                .contains("accept: text/event-stream, application/json"));
            sock.write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            drop(sock);

            // Request 2: attached session -> return 404 SessionExpired
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await.unwrap();
            sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            drop(sock);

            // Request 3: oversized JSON response -> ResponseBodyTooLarge
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await.unwrap();
            let big = "x".repeat(512);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                big.len(),
                big
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let url = format!("http://{addr}/mcp");
        let client = McpHttpClient::new(None, SecretRedactor::default()).unwrap();

        let resp1 = client
            .post_message(
                Arc::from(url.as_str()),
                ping_message(),
                None,
                None,
                HashMap::new(),
            )
            .await
            .unwrap();
        assert!(matches!(resp1, StreamableHttpPostResponse::Accepted));

        let resp2 = client
            .post_message(
                Arc::from(url.as_str()),
                ping_message(),
                Some(Arc::from("sess-1")),
                None,
                HashMap::new(),
            )
            .await;
        assert!(matches!(resp2, Err(StreamableHttpError::SessionExpired)));

        let mut tiny_limits = StreamableHttpResponseLimits::default();
        tiny_limits.max_json_response_size = 64;
        let resp3 = client
            .post_message_with_response_limits(
                Arc::from(url.as_str()),
                ping_message(),
                None,
                None,
                HashMap::new(),
                tiny_limits,
            )
            .await;
        assert!(matches!(
            resp3,
            Err(StreamableHttpError::ResponseBodyTooLarge { max_size: 64 })
        ));

        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_3xx_on_get_stream_and_delete_and_redacts_error_and_auth_challenges() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_task = tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];

            // 1. GET stream returns 302 with text/event-stream — must be rejected
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await.unwrap();
            sock.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/\r\nContent-Type: text/event-stream\r\nContent-Length: 0\r\n\r\n",
            )
            .await
            .unwrap();
            drop(sock);

            // 2. DELETE session returns 307 — must be rejected
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await.unwrap();
            sock.write_all(
                b"HTTP/1.1 307 Temporary Redirect\r\nLocation: http://169.254.169.254/\r\nContent-Length: 0\r\n\r\n",
            )
            .await
            .unwrap();
            drop(sock);

            // 3. POST returns 400 non-JSON-RPC JSON with secret straddling max_error_response_size (32)
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await.unwrap();
            let body = r#"{"detail":"prefix_padding_TOP_SECRET_CRED_999"}"#;
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            drop(sock);

            // 4. POST returns 401 with WWW-Authenticate echoing secret
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await.unwrap();
            sock.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"mcp\", error_description=\"bad TOP_SECRET_CRED_999\"\r\nContent-Length: 0\r\n\r\n",
            )
            .await
            .unwrap();
        });

        let redactor = SecretRedactor::from_secrets(&["TOP_SECRET_CRED_999"], &BTreeMap::new());
        let client = McpHttpClient::new(None, redactor).unwrap();
        let uri: Arc<str> = Arc::from(format!("http://{addr}/mcp"));

        let get_err = client
            .get_stream(uri.clone(), None, None, None, HashMap::new())
            .await
            .err()
            .expect("HTTP 302 on get_stream must fail");
        assert!(
            matches!(get_err, StreamableHttpError::UnexpectedServerResponse(ref msg) if msg.contains("302")),
            "expected UnexpectedServerResponse(302), got {get_err:?}"
        );

        let del_err = client
            .delete_session(uri.clone(), Arc::from("sess-1"), None, HashMap::new())
            .await
            .expect_err("HTTP 307 on delete_session must fail");
        assert!(
            matches!(del_err, StreamableHttpError::UnexpectedServerResponse(ref msg) if msg.contains("307")),
            "expected UnexpectedServerResponse(307), got {del_err:?}"
        );

        let mut limits = StreamableHttpResponseLimits::default();
        limits.max_error_response_size = 32;
        let post_400_err = client
            .post_message_with_response_limits(
                uri.clone(),
                ping_message(),
                None,
                None,
                HashMap::new(),
                limits,
            )
            .await
            .expect_err("HTTP 400 non-JSON-RPC JSON must fail");
        let err_str = post_400_err.to_string();
        assert!(
            !err_str.contains("TOP_SECRET") && !err_str.contains("TOP_"),
            "partial secret leaked across truncation boundary: {err_str}"
        );

        let post_401_err = client
            .post_message(uri, ping_message(), None, None, HashMap::new())
            .await
            .expect_err("HTTP 401 with WWW-Authenticate must fail");
        match post_401_err {
            StreamableHttpError::AuthRequired(auth) => {
                assert!(!auth.www_authenticate_header.contains("TOP_SECRET_CRED_999"));
                assert!(auth.www_authenticate_header.contains("[REDACTED]"));
            }
            other => panic!("expected AuthRequired, got {other:?}"),
        }

        server_task.await.unwrap();
    }

    async fn read_full_http_request(
        sock: &mut tokio::net::TcpStream,
    ) -> Option<(String, String, String)> {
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

    #[tokio::test]
    async fn oauth_retries_once_on_401_and_returns_redacted_error_if_retry_also_401() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let token_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let token_counter_srv = token_counter.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let Some((first_line, headers, body)) = read_full_http_request(&mut sock).await
                else {
                    continue;
                };
                let path = first_line.split_whitespace().nth(1).unwrap_or("");
                match path {
                    "/.well-known/oauth-protected-resource/mcp" => {
                        let payload = serde_json::json!({
                            "authorization_servers": [format!("http://{addr}")]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                            payload.len(),
                            payload
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                    "/.well-known/oauth-authorization-server" => {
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
                        let idx =
                            token_counter_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        if idx == 2 {
                            assert!(
                                body.contains("scope=mcp%3Atools") && !body.contains("wrong"),
                                "retry token fetch must use Bearer scope from multi-header WWW-Authenticate, got: {body}"
                            );
                        }
                        let payload = serde_json::json!({
                            "access_token": format!("ephemeral-tok-{idx}"),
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
                    "/mcp" => {
                        // Always reject with 401 (with both Basic and Bearer WWW-Authenticate headers)
                        // echoing the sent token to verify multi-header parsing, 1x retry cap, and redaction
                        let echoed = if headers.contains("ephemeral-tok-2") {
                            "ephemeral-tok-2"
                        } else {
                            "ephemeral-tok-1"
                        };
                        let resp = format!(
                            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"admin\", scope=\"wrong\"\r\nWWW-Authenticate: Bearer realm=\"mcp\", scope=\"mcp:tools\", error_description=\"rejected {echoed}\"\r\nContent-Length: 0\r\n\r\n"
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                    _ => {
                        let _ = sock
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                            .await;
                    }
                }
            }
        });

        let url_str = format!("http://{addr}/mcp");
        let redactor = SecretRedactor::default();
        let oauth = Arc::new(
            OAuthTokenProvider::new(
                Url::parse(&url_str).unwrap(),
                "cid".to_string(),
                "my-client-secret".to_string(),
                redactor.clone(),
            )
            .unwrap(),
        );
        let client = McpHttpClient::new(Some(oauth), redactor).unwrap();

        let err = client
            .post_message(
                Arc::from(url_str.as_str()),
                ping_message(),
                None,
                None,
                HashMap::new(),
            )
            .await
            .expect_err("persistent 401 must fail after 1x refresh retry");

        // Exactly 2 token fetches: initial + 1x force_refresh retry (never infinite loop)
        assert_eq!(token_counter.load(std::sync::atomic::Ordering::SeqCst), 2);
        match err {
            StreamableHttpError::AuthRequired(auth) => {
                assert!(!auth.www_authenticate_header.contains("ephemeral-tok-2"));
                assert!(auth.www_authenticate_header.contains("[REDACTED]"));
            }
            other => panic!("expected AuthRequired, got {other:?}"),
        }

        server.abort();
    }

    #[tokio::test]
    async fn post_rejects_3xx_even_with_json_rpc_error_and_oversized_sse_stops_retries() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // 1. 302 redirect carrying a JSON-RPC error + Mcp-Session-Id must still be rejected
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_full_http_request(&mut sock).await;
            let body = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"redirected"}}"#;
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/other\r\nMcp-Session-Id: evil-sess\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            drop(sock);

            // 2. Oversized SSE event on GET stream must trip sse_retry_policy to None
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = read_full_http_request(&mut sock).await;
            let big = format!("data: {}\n\n", "a".repeat(512));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{}",
                big.len(),
                big
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let client = McpHttpClient::new(None, SecretRedactor::default()).unwrap();
        let retry_policy = client.sse_retry_policy();
        assert!(retry_policy.retry(0).is_some());
        assert!(retry_policy.retry(SSE_MAX_RECONNECT_ATTEMPTS).is_none());

        // Custom authorization header must be rejected by WORKER_RESERVED_HEADERS
        let mut bad_headers = HashMap::new();
        bad_headers.insert(
            HeaderName::from_static("authorization"),
            HeaderValue::from_static("Bearer spoofed"),
        );
        let reserved_err = client
            .apply_headers(
                client.client.get(format!("http://{addr}/mcp")),
                None,
                &bad_headers,
            )
            .expect_err("custom authorization header must be rejected");
        assert!(matches!(
            reserved_err,
            StreamableHttpError::ReservedHeaderConflict(ref name)
                if name.eq_ignore_ascii_case("authorization")
        ));

        let uri: Arc<str> = Arc::from(format!("http://{addr}/mcp"));
        let redirect_err = client
            .post_message(uri.clone(), ping_message(), None, None, HashMap::new())
            .await
            .expect_err("HTTP 302 with JSON-RPC error must still fail");
        assert!(
            matches!(redirect_err, StreamableHttpError::UnexpectedServerResponse(ref msg) if msg.contains("302")),
            "expected UnexpectedServerResponse(302), got {redirect_err:?}"
        );

        let mut sse = client
            .get_stream_with_max_sse_event_size(uri, None, None, None, HashMap::new(), 64)
            .await
            .unwrap();
        let first = sse.next().await.expect("expected SSE size error");
        assert!(first.is_err());
        assert!(
            retry_policy.retry(0).is_none(),
            "oversized SSE event must terminate retries immediately"
        );

        server.await.unwrap();
    }
}
