use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::{anyhow, Context as _, Result};
use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch, Mutex};
use tokio::task::JoinHandle;
use tokio_tungstenite::{connect_async_tls_with_config, tungstenite::Message};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::adapter::im::{
    read_bounded_body, redact_and_bound_error_body, redact_secret, split_text_utf16,
    AbortHandleOnDrop, ChatKind, ConnectorPlatform, ConnectorState, ImConnector, ImInboundEvent,
    CONNECTOR_SHUTDOWN_TIMEOUT,
};
use crate::adapter::lifecycle::{run_retry_loop, AttemptOutcome, ReconnectState};
use crate::adapter::reconnect::join_or_abort;
use crate::config::ImConnectorConfig;

const SATORI_OP_EVENT: u8 = 0;
const SATORI_OP_PING: u8 = 1;
const SATORI_OP_PONG: u8 = 2;
const SATORI_OP_IDENTIFY: u8 = 3;
const SATORI_OP_READY: u8 = 4;

/// Satori Channel.type: 1 表示私聊（DIRECT），其余（如 0 TEXT）归类为群聊。
const SATORI_CHANNEL_TYPE_DIRECT: u8 = 1;

const SATORI_MAX_CHUNK_UNITS: usize = 4000;
const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const WS_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_API_ERROR_BODY_CHARS: usize = 300;
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

#[derive(Debug, Deserialize)]
struct SatoriFrame {
    op: u8,
    body: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct SatoriIdentifyFrame<'a> {
    op: u8,
    body: SatoriIdentifyBody<'a>,
}

#[derive(Debug, Serialize)]
struct SatoriIdentifyBody<'a> {
    token: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sn: Option<i64>,
}

#[derive(Debug, Serialize)]
struct SatoriOpOnlyFrame {
    op: u8,
}

#[derive(Debug, Deserialize)]
struct SatoriReadyBody {
    #[serde(default)]
    logins: Vec<SatoriLogin>,
}

#[derive(Debug, Deserialize, Clone)]
struct SatoriLogin {
    platform: Option<String>,
    self_id: Option<String>,
    user: Option<SatoriUser>,
}

impl SatoriLogin {
    fn resolved_self_id(&self) -> Option<&str> {
        self.self_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.user
                    .as_ref()
                    .map(|u| u.id.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
    }
}

#[derive(Debug, Deserialize, Clone)]
struct SatoriUser {
    id: String,
    name: Option<String>,
    nick: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SatoriMember {
    nick: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SatoriChannel {
    id: String,
    #[serde(rename = "type", default)]
    channel_type: u8,
}

#[derive(Debug, Deserialize)]
struct SatoriMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SatoriEvent {
    sn: Option<i64>,
    id: Option<i64>,
    #[serde(rename = "type")]
    event_type: String,
    login: Option<SatoriLogin>,
    platform: Option<String>,
    self_id: Option<String>,
    channel: Option<SatoriChannel>,
    user: Option<SatoriUser>,
    member: Option<SatoriMember>,
    message: Option<SatoriMessage>,
}

impl SatoriEvent {
    fn resolved_platform(&self) -> Option<&str> {
        self.login
            .as_ref()
            .and_then(|l| l.platform.as_deref())
            .or(self.platform.as_deref())
    }

    fn resolved_self_id(&self) -> Option<&str> {
        self.login
            .as_ref()
            .and_then(SatoriLogin::resolved_self_id)
            .or(self.self_id.as_deref())
    }
}

#[derive(Debug, Serialize)]
struct MessageCreateRequest<'a> {
    channel_id: &'a str,
    content: &'a str,
}

/// 运行期解析出的 Satori 登录路由身份：优先取配置指定值，缺省时由 `READY` 或匹配事件补全。
#[derive(Debug, Default, Clone)]
struct SatoriIdentity {
    configured_platform: Option<String>,
    configured_self_id: Option<String>,
    resolved_platform: Option<String>,
    resolved_self_id: Option<String>,
}

impl SatoriIdentity {
    fn from_config(config: &ImConnectorConfig) -> Self {
        let configured_platform = non_empty_trimmed(&config.satori_platform);
        let configured_self_id = non_empty_trimmed(&config.satori_self_id);
        Self {
            resolved_platform: configured_platform.clone(),
            resolved_self_id: configured_self_id.clone(),
            configured_platform,
            configured_self_id,
        }
    }

    fn apply_ready(&mut self, logins: &[SatoriLogin]) {
        // 优先选择同时携带完整 platform 与 self_id 的匹配登录项，避免残缺条目导致后续回填歧义；
        // 重连收到新的 READY 时按该登录项原子刷新未配置字段，防止跨平台旧值残留。
        let matched = logins
            .iter()
            .find(|login| {
                self.matches_configured_filter(login.platform.as_deref(), login.resolved_self_id())
                    && login
                        .platform
                        .as_deref()
                        .and_then(non_empty_trimmed)
                        .is_some()
                    && login
                        .resolved_self_id()
                        .and_then(non_empty_trimmed)
                        .is_some()
            })
            .or_else(|| {
                logins.iter().find(|login| {
                    self.matches_configured_filter(
                        login.platform.as_deref(),
                        login.resolved_self_id(),
                    )
                })
            });
        if let Some(login) = matched {
            if self.configured_platform.is_none() {
                self.resolved_platform = login.platform.as_deref().and_then(non_empty_trimmed);
            }
            if self.configured_self_id.is_none() {
                self.resolved_self_id = login.resolved_self_id().and_then(non_empty_trimmed);
            }
        }
    }

    /// 仅当事件命中当前活跃路由身份且与已解析字段一致时，才回填缺失字段，
    /// 避免多平台 Satori 桥将不同平台的 `platform` 与 `self_id` 拼接污染出站路由头。
    fn apply_event_fallback(&mut self, platform: Option<&str>, self_id: Option<&str>) {
        let platform = platform.and_then(non_empty_trimmed);
        let self_id = self_id.and_then(non_empty_trimmed);
        if !self.matches_active_identity(platform.as_deref(), self_id.as_deref()) {
            return;
        }
        let can_fill_platform = self.resolved_platform.is_none()
            && (self.resolved_self_id.is_none()
                || self_id.as_deref() == self.resolved_self_id.as_deref());
        let can_fill_self_id = self.resolved_self_id.is_none()
            && (self.resolved_platform.is_none()
                || platform.as_deref() == self.resolved_platform.as_deref());

        if can_fill_platform {
            if let Some(platform) = platform {
                self.resolved_platform = Some(platform);
            }
        }
        if can_fill_self_id {
            if let Some(self_id) = self_id {
                self.resolved_self_id = Some(self_id);
            }
        }
    }

    fn matches_configured_filter(&self, platform: Option<&str>, self_id: Option<&str>) -> bool {
        let platform = platform.and_then(non_empty_trimmed);
        let self_id = self_id.and_then(non_empty_trimmed);
        let platform_ok = self
            .configured_platform
            .as_deref()
            .is_none_or(|want| platform.as_deref() == Some(want));
        let self_ok = self
            .configured_self_id
            .as_deref()
            .is_none_or(|want| self_id.as_deref() == Some(want));
        platform_ok && self_ok
    }

    /// 检查事件是否归属本连接器当前绑定的活跃登录身份（配置过滤严格匹配；运行期绑定后拒绝异平台事件）。
    fn matches_active_identity(&self, platform: Option<&str>, self_id: Option<&str>) -> bool {
        let platform = platform.and_then(non_empty_trimmed);
        let self_id = self_id.and_then(non_empty_trimmed);
        let platform_ok = match (
            self.configured_platform.as_deref(),
            self.resolved_platform.as_deref(),
        ) {
            (Some(want), _) => platform.as_deref() == Some(want),
            (None, Some(active)) => platform.as_deref().is_none_or(|p| p == active),
            (None, None) => true,
        };
        let self_ok = match (
            self.configured_self_id.as_deref(),
            self.resolved_self_id.as_deref(),
        ) {
            (Some(want), _) => self_id.as_deref() == Some(want),
            (None, Some(active)) => self_id.as_deref().is_none_or(|s| s == active),
            (None, None) => true,
        };
        platform_ok && self_ok
    }

    fn outbound_headers(&self) -> Option<(String, String)> {
        Some((
            self.resolved_platform.clone()?,
            self.resolved_self_id.clone()?,
        ))
    }

    fn effective_self_id(&self, event_self_id: Option<&str>) -> Option<String> {
        event_self_id
            .and_then(non_empty_trimmed)
            .or_else(|| self.resolved_self_id.clone())
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// 从 Satori HTTP 基地址（如 `http://127.0.0.1:5500/v1`）派生 HTTP API 基址与 WS `/events` 地址。
fn derive_satori_urls(endpoint: &str) -> Result<(String, url::Url)> {
    let parsed =
        url::Url::parse(endpoint.trim()).map_err(|_| anyhow!("Invalid Satori endpoint URL"))?;
    let ws_scheme = match parsed.scheme() {
        "http" => "ws",
        "https" => "wss",
        other => anyhow::bail!("Satori endpoint must use http or https, got '{other}'"),
    };
    if parsed.host_str().is_none() {
        anyhow::bail!("Satori endpoint must include a host");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        anyhow::bail!("Satori endpoint must be a base URL without query or fragment");
    }

    let http_base = parsed.as_str().trim_end_matches('/').to_string();
    let mut ws_url = parsed;
    ws_url
        .set_scheme(ws_scheme)
        .map_err(|()| anyhow!("Failed to derive Satori WebSocket scheme"))?;
    let trimmed_path = ws_url.path().trim_end_matches('/');
    let events_path = format!("{trimmed_path}/events");
    ws_url.set_path(&events_path);

    Ok((http_base, ws_url))
}

/// 基于 Satori v1 协议的连接器（WebSocket 事件接收 + HTTP `message.create` 出站）。
pub struct SatoriConnector {
    id: String,
    http_base: String,
    token: String,
    http: reqwest::Client,
    identity: Arc<StdMutex<SatoriIdentity>>,
    event_tx: StdMutex<Option<broadcast::Sender<ImInboundEvent>>>,
    state_tx: watch::Sender<ConnectorState>,
    shutdown: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl SatoriConnector {
    pub fn start(config: &ImConnectorConfig, shutdown: CancellationToken) -> Result<Arc<Self>> {
        let (http_base, ws_url) = derive_satori_urls(&config.endpoint)?;
        let http = reqwest::Client::builder()
            .build()
            .map_err(|err| anyhow!("Failed to initialize Satori HTTP client: {err}"))?;
        let identity = Arc::new(StdMutex::new(SatoriIdentity::from_config(config)));
        let (event_tx, _) = broadcast::channel::<ImInboundEvent>(256);
        let (state_tx, _) = watch::channel(ConnectorState::Connecting);

        let id = config.id.clone();
        let token = config.token.trim().to_string();
        let loop_ctx = SatoriLoopContext {
            connector_id: id.clone(),
            ws_url,
            token: token.clone(),
            identity: identity.clone(),
            event_tx: event_tx.clone(),
            state_tx: state_tx.clone(),
            shutdown: shutdown.clone(),
        };
        let task = tokio::spawn(async move {
            run_ws_loop(loop_ctx).await;
        });

        Ok(Arc::new(Self {
            id,
            http_base,
            token,
            http,
            identity,
            event_tx: StdMutex::new(Some(event_tx)),
            state_tx,
            shutdown,
            task: Mutex::new(Some(task)),
        }))
    }
}

#[async_trait]
impl ImConnector for SatoriConnector {
    fn id(&self) -> &str {
        &self.id
    }

    fn platform(&self) -> ConnectorPlatform {
        ConnectorPlatform::Satori
    }

    fn connection_state(&self) -> watch::Receiver<ConnectorState> {
        self.state_tx.subscribe()
    }

    fn subscribe(&self) -> broadcast::Receiver<ImInboundEvent> {
        let guard = self.event_tx.lock().expect("satori event_tx lock poisoned");
        match guard.as_ref() {
            Some(tx) => tx.subscribe(),
            None => {
                let (tx, rx) = broadcast::channel(1);
                drop(tx);
                rx
            }
        }
    }

    async fn send_text(&self, chat_id: &str, text: &str) -> Result<()> {
        let chat_id = chat_id.trim();
        if chat_id.is_empty() {
            anyhow::bail!("Satori channel_id must not be empty");
        }
        let Some((platform, self_id)) = self
            .identity
            .lock()
            .expect("satori identity lock poisoned")
            .outbound_headers()
        else {
            anyhow::bail!(
                "Satori connector '{}' has not resolved platform/self_id yet",
                self.id
            );
        };

        let chunks = split_text_utf16(text, SATORI_MAX_CHUNK_UNITS);
        if chunks.is_empty() {
            return Ok(());
        }
        let url = format!("{}/message.create", self.http_base);

        for chunk in chunks {
            let escaped = escape_satori_text(&chunk);
            let payload = MessageCreateRequest {
                channel_id: chat_id,
                content: &escaped,
            };
            let response = self
                .http
                .post(&url)
                .timeout(HTTP_TIMEOUT)
                .bearer_auth(&self.token)
                .header("Satori-Platform", &platform)
                .header("Satori-User-ID", &self_id)
                .header("X-Platform", &platform)
                .header("X-Self-ID", &self_id)
                .json(&payload)
                .send()
                .await
                .map_err(|err| {
                    anyhow!(
                        "Satori message.create request failed: {}",
                        redact_secret(&err.to_string(), &self.token)
                    )
                })?;

            let status = response.status();
            if !status.is_success() {
                let raw_body = read_bounded_body(response, MAX_ERROR_BODY_BYTES, true, &self.token)
                    .await
                    .unwrap_or_default();
                let safe_body =
                    redact_and_bound_error_body(&raw_body, &self.token, MAX_API_ERROR_BODY_CHARS);
                anyhow::bail!(
                    "Satori message.create HTTP {}: {}",
                    status.as_u16(),
                    safe_body
                );
            }
        }

        Ok(())
    }

    async fn shutdown(&self) {
        self.shutdown.cancel();
        self.state_tx.send_replace(ConnectorState::Down);
        self.event_tx
            .lock()
            .expect("satori event_tx lock poisoned")
            .take();
        let handle = self.task.lock().await.take();
        if let Some(handle) = handle {
            let mut guard = AbortHandleOnDrop::new(handle);
            if let Some(task) = guard.handle_mut() {
                if let Err(err) =
                    join_or_abort(task, "Satori connector", CONNECTOR_SHUTDOWN_TIMEOUT).await
                {
                    warn!(
                        connector_id = %self.id,
                        error = %err,
                        "Satori runtime task failed during shutdown"
                    );
                }
            }
            guard.disarm();
        }
    }
}

impl Drop for SatoriConnector {
    fn drop(&mut self) {
        self.shutdown.cancel();
        if let Ok(mut guard) = self.event_tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.task.try_lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

struct SatoriLoopContext {
    connector_id: String,
    ws_url: url::Url,
    token: String,
    identity: Arc<StdMutex<SatoriIdentity>>,
    event_tx: broadcast::Sender<ImInboundEvent>,
    state_tx: watch::Sender<ConnectorState>,
    shutdown: CancellationToken,
}

async fn run_ws_loop(ctx: SatoriLoopContext) {
    let mut retry = ReconnectState::default();
    // 预标记会话已建立：IM 连接器自愈重连无次数上限，耗尽分支不可达。
    retry.record_session_started();
    let last_sn = Arc::new(StdMutex::new(None::<i64>));
    let ctx = Arc::new(ctx);

    let loop_result = run_retry_loop(
        &mut retry,
        &ctx.shutdown,
        || {
            let ctx = ctx.clone();
            let last_sn = last_sn.clone();
            async move { run_ws_attempt(&ctx, &last_sn).await }
        },
        |attempt, delay| {
            warn!(
                connector_id = %ctx.connector_id,
                attempt,
                delay_secs = delay.as_secs(),
                "Satori connector retrying connection"
            );
        },
    )
    .await;

    if let Err(error) = loop_result {
        unreachable!("Satori retry loop exhausted unexpectedly: {error}");
    }
    ctx.state_tx.send_replace(ConnectorState::Down);
}

async fn run_ws_attempt(
    ctx: &SatoriLoopContext,
    last_sn: &StdMutex<Option<i64>>,
) -> AttemptOutcome {
    let mut ready_received = false;
    let result = run_single_ws_session(ctx, last_sn, &mut ready_received).await;
    if ctx.shutdown.is_cancelled() {
        return AttemptOutcome::Cancelled;
    }
    ctx.state_tx.send_replace(ConnectorState::Reconnecting);
    let error = match result {
        Ok(()) => {
            warn!(
                connector_id = %ctx.connector_id,
                "Satori WebSocket disconnected; scheduling reconnect"
            );
            anyhow!("Satori WebSocket disconnected")
        }
        Err(err) => {
            let safe = redact_secret(&format!("{err:#}"), &ctx.token);
            warn!(
                connector_id = %ctx.connector_id,
                error = %safe,
                "Satori WebSocket session failed; scheduling reconnect"
            );
            anyhow!("{safe}")
        }
    };
    AttemptOutcome::Failed {
        error,
        session_started: ready_received,
    }
}

async fn run_single_ws_session(
    ctx: &SatoriLoopContext,
    last_sn: &StdMutex<Option<i64>>,
    ready_received: &mut bool,
) -> Result<()> {
    let connector_id = ctx.connector_id.as_str();
    let ws_stream = tokio::select! {
        biased;
        _ = ctx.shutdown.cancelled() => return Ok(()),
        _ = tokio::time::sleep(WS_HANDSHAKE_TIMEOUT) => {
            anyhow::bail!("Satori WebSocket handshake timed out");
        }
        res = connect_async_tls_with_config(ctx.ws_url.as_str(), None, false, None) => {
            let (stream, _) = res.context("Satori WebSocket handshake failed")?;
            stream
        }
    };

    let (mut sink, mut stream) = ws_stream.split();

    let resume_sn = *last_sn.lock().expect("satori sn lock poisoned");
    let identify_json = serde_json::to_string(&SatoriIdentifyFrame {
        op: SATORI_OP_IDENTIFY,
        body: SatoriIdentifyBody {
            token: &ctx.token,
            sn: resume_sn,
        },
    })?;
    send_ws_message(
        &mut sink,
        Message::Text(identify_json.into()),
        &ctx.shutdown,
    )
    .await?;

    let mut awaiting_pong = false;
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            biased;
            _ = ctx.shutdown.cancelled() => return Ok(()),
            _ = heartbeat.tick() => {
                if awaiting_pong {
                    anyhow::bail!("Satori heartbeat PONG timeout");
                }
                let ping = serde_json::to_string(&SatoriOpOnlyFrame { op: SATORI_OP_PING })?;
                send_ws_message(&mut sink, Message::Text(ping.into()), &ctx.shutdown).await?;
                awaiting_pong = true;
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let frame: SatoriFrame = match serde_json::from_str(text.as_ref()) {
                            Ok(frame) => frame,
                            Err(err) => {
                                warn!(connector_id, error = %err, "Ignoring malformed Satori frame");
                                continue;
                            }
                        };
                        match frame.op {
                            SATORI_OP_READY => {
                                if let Some(body) = frame.body {
                                    match serde_json::from_value::<SatoriReadyBody>(body) {
                                        Ok(ready) => {
                                            ctx.identity
                                                .lock()
                                                .expect("satori identity lock poisoned")
                                                .apply_ready(&ready.logins);
                                        }
                                        Err(err) => {
                                            warn!(
                                                connector_id,
                                                error = %err,
                                                "Satori READY payload failed to deserialize; outbound headers may depend on configured identity or inbound events"
                                            );
                                        }
                                    }
                                }
                                *ready_received = true;
                                ctx.state_tx.send_replace(ConnectorState::Connected);
                                info!(connector_id, "Satori connector ready");
                            }
                            SATORI_OP_PONG => {
                                awaiting_pong = false;
                            }
                            SATORI_OP_PING => {
                                let pong = serde_json::to_string(&SatoriOpOnlyFrame { op: SATORI_OP_PONG })?;
                                send_ws_message(&mut sink, Message::Text(pong.into()), &ctx.shutdown).await?;
                            }
                            SATORI_OP_EVENT => {
                                let Some(body) = frame.body else {
                                    continue;
                                };
                                let event: SatoriEvent = match serde_json::from_value(body) {
                                    Ok(event) => event,
                                    Err(err) => {
                                        debug!(connector_id, error = %err, "Ignoring unrecognized Satori event");
                                        continue;
                                    }
                                };
                                if let Some(sn) = event.sn.or(event.id) {
                                    *last_sn.lock().expect("satori sn lock poisoned") = Some(sn);
                                }
                                let id_snapshot = {
                                    let mut guard = ctx
                                        .identity
                                        .lock()
                                        .expect("satori identity lock poisoned");
                                    guard.apply_event_fallback(
                                        event.resolved_platform(),
                                        event.resolved_self_id(),
                                    );
                                    guard.clone()
                                };
                                if let Some(inbound) = parse_satori_event(connector_id, &id_snapshot, event) {
                                    if let Err(err) = ctx.event_tx.send(inbound) {
                                        debug!(connector_id, error = %err, "No subscribers for Satori inbound event");
                                    }
                                }
                            }
                            other => {
                                debug!(connector_id, op = other, "Ignoring Satori opcode");
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        send_ws_message(&mut sink, Message::Pong(payload), &ctx.shutdown).await?;
                    }
                    Some(Ok(Message::Close(_))) => return Ok(()),
                    Some(Ok(_)) => {}
                    Some(Err(err)) => return Err(anyhow!("Satori WS read error: {err}")),
                    None => return Ok(()),
                }
            }
        }
    }
}

async fn send_ws_message<S>(
    sink: &mut S,
    message: Message,
    shutdown: &CancellationToken,
) -> Result<()>
where
    S: SinkExt<Message> + Unpin,
    S::Error: std::error::Error + Send + Sync + 'static,
{
    tokio::select! {
        biased;
        _ = shutdown.cancelled() => anyhow::bail!("Satori WS send cancelled"),
        res = tokio::time::timeout(WS_WRITE_TIMEOUT, sink.send(message)) => {
            res.map_err(|_| anyhow!("Satori WS write timed out"))?
                .context("Satori WS write failed")
        }
    }
}

fn parse_satori_event(
    connector_id: &str,
    identity: &SatoriIdentity,
    event: SatoriEvent,
) -> Option<ImInboundEvent> {
    if event.event_type != "message-created" {
        return None;
    }
    let event_platform = event.resolved_platform();
    let event_self_id = event.resolved_self_id();

    if !identity.matches_active_identity(event_platform, event_self_id) {
        return None;
    }
    let effective_self = identity.effective_self_id(event_self_id);

    let channel = event.channel?;
    let user = event.user?;
    if effective_self.as_deref() == Some(user.id.as_str()) {
        return None;
    }

    let raw_content = event.message?.content?;
    let (text, addressed_by_content) =
        parse_satori_content(&raw_content, effective_self.as_deref());
    if text.is_empty() {
        return None;
    }

    let chat_kind = if channel.channel_type == SATORI_CHANNEL_TYPE_DIRECT {
        ChatKind::Private
    } else {
        ChatKind::Group
    };
    let addressed = chat_kind == ChatKind::Private || addressed_by_content;
    let sender_name = event
        .member
        .and_then(|m| m.nick)
        .and_then(|s| non_empty_trimmed(&s))
        .or_else(|| user.nick.as_deref().and_then(non_empty_trimmed))
        .or_else(|| user.name.as_deref().and_then(non_empty_trimmed))
        .unwrap_or_else(|| user.id.clone());

    Some(ImInboundEvent {
        connector_id: connector_id.to_string(),
        platform: ConnectorPlatform::Satori,
        chat_kind,
        chat_id: channel.id,
        sender_id: user.id,
        sender_name,
        text,
        addressed,
    })
}

/// 解析 Satori 元素串：提取可读纯文本，检测 `<at id="<self_id>"/>` 与 `<quote><author id="<self_id>"/>`，
/// 并剥离 `<quote>...</quote>` 引用正文以避免历史内容混入当前用户输入。
fn parse_satori_content(content: &str, self_id: Option<&str>) -> (String, bool) {
    let mut out = String::with_capacity(content.len());
    let mut addressed = false;
    let mut quote_depth = 0usize;
    let mut rest = content;

    while let Some(open) = rest.find('<') {
        if open > 0 && quote_depth == 0 {
            out.push_str(&unescape_satori_text(&rest[..open]));
        }
        let after_open = &rest[open + 1..];
        let Some(close) = find_tag_close(after_open) else {
            if quote_depth == 0 {
                out.push_str(&unescape_satori_text(&rest[open..]));
            }
            rest = "";
            break;
        };
        let tag_body = after_open[..close].trim();
        let is_closing = tag_body.starts_with('/');
        let is_self_closing = !is_closing && tag_body.ends_with('/');
        let tag_name = tag_body
            .trim_start_matches('/')
            .split(|ch: char| ch.is_whitespace() || ch == '/')
            .next()
            .unwrap_or("");

        if tag_name.eq_ignore_ascii_case("quote") {
            if is_closing {
                quote_depth = quote_depth.saturating_sub(1);
            } else if !is_self_closing {
                quote_depth += 1;
            }
        } else if quote_depth > 0 {
            if !is_closing
                && tag_name.eq_ignore_ascii_case("author")
                && extract_xml_attr(tag_body, "id")
                    .as_deref()
                    .is_some_and(|id| self_id == Some(id))
            {
                addressed = true;
            }
        } else if !is_closing && tag_name.eq_ignore_ascii_case("at") {
            if extract_xml_attr(tag_body, "id")
                .as_deref()
                .is_some_and(|id| self_id == Some(id))
            {
                addressed = true;
            }
        } else if (tag_name.eq_ignore_ascii_case("br")
            || (is_closing && tag_name.eq_ignore_ascii_case("p")))
            && !out.ends_with('\n')
            && !out.is_empty()
        {
            out.push('\n');
        }

        rest = &after_open[close + 1..];
    }

    if !rest.is_empty() && quote_depth == 0 {
        out.push_str(&unescape_satori_text(rest));
    }

    (out.trim().to_string(), addressed)
}

/// 查找标签闭合 `>`，跳过单/双引号属性值内部可能出现的 `>`。
fn find_tag_close(after_open: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in after_open.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

/// 词法级 XML 属性读取：严格按 `key="value"` / `key='value'` 跳过引号边界，
/// 防止其他属性值内嵌 `id='bot'` 伪造属性匹配。
fn extract_xml_attr(tag_body: &str, attr_name: &str) -> Option<String> {
    let bytes = tag_body.as_bytes();
    let len = bytes.len();
    // 跳过标签名
    let mut i = 0usize;
    while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }

    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= len {
            break;
        }

        let name_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let name = &tag_body[name_start..i];

        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            // 布尔属性（无 `=...`），继续下一项
            continue;
        }
        i += 1; // 跳过 '='
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < len && bytes[i] != quote {
                i += 1;
            }
            if i >= len {
                break;
            }
            let raw_val = &tag_body[val_start..i];
            i += 1; // 跳过闭合引号
            unescape_satori_text(raw_val)
        } else {
            let val_start = i;
            while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                i += 1;
            }
            unescape_satori_text(&tag_body[val_start..i])
        };

        if name.eq_ignore_ascii_case(attr_name) {
            return Some(value);
        }
    }
    None
}

fn unescape_satori_text(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn escape_satori_text(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn derives_satori_http_and_ws_urls() {
        let (http, ws) = derive_satori_urls("http://127.0.0.1:5500/v1/").unwrap();
        assert_eq!(http, "http://127.0.0.1:5500/v1");
        assert_eq!(ws.as_str(), "ws://127.0.0.1:5500/v1/events");

        let (https, wss) = derive_satori_urls("https://bridge.example.com/satori/v1").unwrap();
        assert_eq!(https, "https://bridge.example.com/satori/v1");
        assert_eq!(wss.as_str(), "wss://bridge.example.com/satori/v1/events");

        assert!(derive_satori_urls("ws://127.0.0.1:5500/v1").is_err());
        assert!(derive_satori_urls("http://127.0.0.1:5500/v1?a=1").is_err());
    }

    #[test]
    fn parses_satori_elements_handles_quotes_and_blocks_attr_spoofing() {
        let (text, mentioned) = parse_satori_content(
            r#"<at id="bot-1" name="Bot"/> <p>hello &amp; &lt;world&gt;</p><img src="http://x"/>"#,
            Some("bot-1"),
        );
        assert!(mentioned);
        assert_eq!(text, "hello & <world>");

        let (text, mentioned) =
            parse_satori_content(r#"<at id="other-user"/> hey<br/>there"#, Some("bot-1"));
        assert!(!mentioned);
        assert_eq!(text, "hey\nthere");

        // 引号内的伪造属性不得触发 @bot
        let (text, mentioned) = parse_satori_content(
            r#"<at name="evil id='bot-1'" id="u-other"/> sneaky"#,
            Some("bot-1"),
        );
        assert!(!mentioned);
        assert_eq!(text, "sneaky");

        // <quote> 回复机器人：剥离旧正文并置 addressed=true；回复他人不触发且同样剥离旧正文
        let (text, addressed) = parse_satori_content(
            r#"<quote id="m0"><author id="bot-1"/>old bot msg</quote>new follow-up"#,
            Some("bot-1"),
        );
        assert!(addressed);
        assert_eq!(text, "new follow-up");

        let (text, addressed) = parse_satori_content(
            r#"<quote id="m1"><author id="u-other"/><at id="bot-1"/>quoted</quote>just chatting"#,
            Some("bot-1"),
        );
        assert!(!addressed);
        assert_eq!(text, "just chatting");

        assert_eq!(
            escape_satori_text("a < b & c > d"),
            "a &lt; b &amp; c &gt; d"
        );
    }

    #[test]
    fn event_fallback_never_pollutes_identity_from_filtered_platform() {
        let mut cfg = ImConnectorConfig::test_satori("sat-qq");
        cfg.satori_platform = "qq".to_string();
        cfg.satori_self_id = String::new();
        let mut identity = SatoriIdentity::from_config(&cfg);

        // 不匹配平台的事件不得回填 resolved_self_id
        identity.apply_event_fallback(Some("discord"), Some("disc-bot-1"));
        assert_eq!(identity.outbound_headers(), None);

        // 命中配置的 qq 平台后才回填
        identity.apply_event_fallback(Some("qq"), Some("qq-bot-9"));
        assert_eq!(
            identity.outbound_headers(),
            Some(("qq".to_string(), "qq-bot-9".to_string()))
        );
    }

    #[test]
    fn multi_login_ready_filters_other_platforms_and_blocks_cross_platform_splice() {
        // 默认未显式指定 platform/self_id 时，READY 应绑定首个完整登录项并拦截其他平台事件
        let cfg = ImConnectorConfig::test_satori("sat-multi");
        let mut identity = SatoriIdentity::from_config(&cfg);
        identity.apply_ready(&[
            SatoriLogin {
                platform: Some("qq".to_string()),
                self_id: Some("bot-qq".to_string()),
                user: None,
            },
            SatoriLogin {
                platform: Some("discord".to_string()),
                self_id: Some("bot-dc".to_string()),
                user: None,
            },
        ]);
        assert_eq!(
            identity.outbound_headers(),
            Some(("qq".to_string(), "bot-qq".to_string()))
        );

        let discord_event: SatoriEvent = serde_json::from_value(serde_json::json!({
            "type": "message-created",
            "login": { "platform": "discord", "self_id": "bot-dc" },
            "channel": { "id": "dc-1", "type": 1 },
            "user": { "id": "u-1", "name": "Alice" },
            "message": { "content": "hi" }
        }))
        .unwrap();
        assert!(
            parse_satori_event("sat-multi", &identity, discord_event).is_none(),
            "events from non-bound login must not enter this connector and misroute replies"
        );

        // READY 为空时，不得将事件 1 的 platform 与事件 2 的异平台 self_id 拼在一起
        let mut fallback = SatoriIdentity::from_config(&cfg);
        fallback.apply_event_fallback(Some("qq"), None);
        fallback.apply_event_fallback(Some("discord"), Some("bot-dc"));
        fallback.apply_event_fallback(None, Some("bot-dc"));
        assert_eq!(fallback.outbound_headers(), None);
        fallback.apply_event_fallback(Some("qq"), Some("bot-qq"));
        assert_eq!(
            fallback.outbound_headers(),
            Some(("qq".to_string(), "bot-qq".to_string()))
        );
    }

    #[test]
    fn parses_satori_events_with_filters_and_self_exclusion() {
        let mut cfg = ImConnectorConfig::test_satori("sat-qq");
        cfg.satori_platform = "qq".to_string();
        cfg.satori_self_id = "bot-1".to_string();
        let identity = SatoriIdentity::from_config(&cfg);

        let group_event: SatoriEvent = serde_json::from_value(serde_json::json!({
            "sn": 1,
            "type": "message-created",
            "login": { "platform": "qq", "self_id": "bot-1" },
            "channel": { "id": "grp-100", "type": 0 },
            "user": { "id": "u-1", "name": "Alice" },
            "member": { "nick": "GroupAlice" },
            "message": { "content": "<at id=\"bot-1\"/> play song" }
        }))
        .unwrap();
        let inbound = parse_satori_event("sat-qq", &identity, group_event).unwrap();
        assert_eq!(inbound.chat_kind, ChatKind::Group);
        assert_eq!(inbound.chat_id, "grp-100");
        assert_eq!(inbound.sender_id, "u-1");
        assert_eq!(inbound.sender_name, "GroupAlice");
        assert_eq!(inbound.text, "play song");
        assert!(inbound.addressed);

        let dm_event: SatoriEvent = serde_json::from_value(serde_json::json!({
            "sn": 2,
            "type": "message-created",
            "login": { "platform": "qq", "self_id": "bot-1" },
            "channel": { "id": "private:u-2", "type": 1 },
            "user": { "id": "u-2", "name": "Bob" },
            "message": { "content": "hi" }
        }))
        .unwrap();
        let inbound = parse_satori_event("sat-qq", &identity, dm_event).unwrap();
        assert_eq!(inbound.chat_kind, ChatKind::Private);
        assert!(inbound.addressed);

        let other_platform: SatoriEvent = serde_json::from_value(serde_json::json!({
            "type": "message-created",
            "login": { "platform": "discord", "self_id": "bot-1" },
            "channel": { "id": "c1", "type": 0 },
            "user": { "id": "u-1", "name": "Alice" },
            "message": { "content": "hi" }
        }))
        .unwrap();
        assert!(parse_satori_event("sat-qq", &identity, other_platform).is_none());

        let self_msg: SatoriEvent = serde_json::from_value(serde_json::json!({
            "type": "message-created",
            "login": { "platform": "qq", "self_id": "bot-1" },
            "channel": { "id": "grp-100", "type": 0 },
            "user": { "id": "bot-1", "name": "Bot" },
            "message": { "content": "self" }
        }))
        .unwrap();
        assert!(parse_satori_event("sat-qq", &identity, self_msg).is_none());
    }

    #[tokio::test]
    async fn satori_ws_handshake_event_stream_and_http_message_create_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let captured_headers: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
        let captured_body: Arc<StdMutex<Option<serde_json::Value>>> = Arc::new(StdMutex::new(None));
        let server_headers = captured_headers.clone();
        let server_body = captured_body.clone();

        let server = tokio::spawn(async move {
            let (ws_tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(ws_tcp).await.unwrap();
            let identify = ws.next().await.unwrap().unwrap();
            let identify_val: serde_json::Value =
                serde_json::from_str(identify.to_text().unwrap()).unwrap();
            assert_eq!(identify_val["op"], SATORI_OP_IDENTIFY);
            assert_eq!(identify_val["body"]["token"], "satori-secret");

            ws.send(Message::Text(
                serde_json::json!({
                    "op": SATORI_OP_READY,
                    "body": {
                        "logins": [{ "platform": "qq", "self_id": "bot-99" }]
                    }
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();

            ws.send(Message::Text(
                serde_json::json!({
                    "op": SATORI_OP_EVENT,
                    "body": {
                        "sn": 7,
                        "type": "message-created",
                        "login": { "platform": "qq", "self_id": "bot-99" },
                        "channel": { "id": "grp-7", "type": 0 },
                        "user": { "id": "u-7", "name": "Carol" },
                        "message": { "content": "<at id=\"bot-99\"/> status" }
                    }
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();

            let (mut http_tcp, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = http_tcp.read(&mut buf).await.unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            let (head, body) = raw.split_once("\r\n\r\n").unwrap();
            server_headers.lock().unwrap().push(head.to_string());
            *server_body.lock().unwrap() = Some(serde_json::from_str(body).unwrap());
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]";
            let _ = http_tcp.write_all(resp.as_bytes()).await;

            let _ = ws.close(None).await;
        });

        let mut cfg = ImConnectorConfig::test_satori("sat-test");
        cfg.enabled = true;
        cfg.endpoint = format!("http://{addr}/v1");
        cfg.token = "satori-secret".to_string();

        let connector = SatoriConnector::start(&cfg, CancellationToken::new()).unwrap();
        let mut rx = connector.subscribe();
        let mut state_rx = connector.connection_state();

        let inbound = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("must receive satori event")
            .unwrap();
        assert_eq!(inbound.connector_id, "sat-test");
        assert_eq!(inbound.chat_id, "grp-7");
        assert_eq!(inbound.sender_name, "Carol");
        assert_eq!(inbound.text, "status");
        assert!(inbound.addressed);

        if *state_rx.borrow() != ConnectorState::Connected {
            tokio::time::timeout(Duration::from_secs(2), state_rx.changed())
                .await
                .unwrap()
                .unwrap();
        }
        assert_eq!(*state_rx.borrow(), ConnectorState::Connected);

        connector.send_text("grp-7", "ok <1 & 2>").await.unwrap();
        let headers = captured_headers.lock().unwrap()[0].to_ascii_lowercase();
        assert!(headers.contains("authorization: bearer satori-secret"));
        assert!(headers.contains("satori-platform: qq"));
        assert!(headers.contains("satori-user-id: bot-99"));
        assert!(headers.contains("x-platform: qq"));
        assert!(headers.contains("x-self-id: bot-99"));
        let body = captured_body.lock().unwrap().clone().unwrap();
        assert_eq!(body["channel_id"], "grp-7");
        assert_eq!(body["content"], "ok &lt;1 &amp; 2&gt;");

        connector.shutdown().await;
        assert_eq!(*connector.connection_state().borrow(), ConnectorState::Down);
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .expect("subscriber must observe closure after Satori shutdown"),
            Err(broadcast::error::RecvError::Closed)
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn satori_ws_attempt_resets_backoff_after_ready_and_resumes_last_sn() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // 第 1 次连接：READY + sn=42 事件，随后直接丢弃连接模拟异常断连
            let (ws_tcp, _) = listener.accept().await.unwrap();
            let mut ws1 = tokio_tungstenite::accept_async(ws_tcp).await.unwrap();
            let _ = ws1.next().await.unwrap().unwrap();
            ws1.send(Message::Text(
                serde_json::json!({
                    "op": SATORI_OP_READY,
                    "body": { "logins": [{ "platform": "qq", "self_id": "bot-1" }] }
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
            ws1.send(Message::Text(
                serde_json::json!({
                    "op": SATORI_OP_EVENT,
                    "body": {
                        "sn": 42,
                        "type": "message-created",
                        "login": { "platform": "qq", "self_id": "bot-1" },
                        "channel": { "id": "dm-1", "type": 1 },
                        "user": { "id": "u-1", "name": "Alice" },
                        "message": { "content": "before-drop" }
                    }
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
            drop(ws1);

            // 第 2 次连接：校验 IDENTIFY 携带上次 sn=42，再恢复 READY 与新事件后关闭
            let (ws_tcp2, _) = listener.accept().await.unwrap();
            let mut ws2 = tokio_tungstenite::accept_async(ws_tcp2).await.unwrap();
            let identify2 = ws2.next().await.unwrap().unwrap();
            let val2: serde_json::Value =
                serde_json::from_str(identify2.to_text().unwrap()).unwrap();
            assert_eq!(val2["op"], SATORI_OP_IDENTIFY);
            assert_eq!(val2["body"]["sn"], 42);

            ws2.send(Message::Text(
                serde_json::json!({
                    "op": SATORI_OP_READY,
                    "body": { "logins": [{ "platform": "qq", "self_id": "bot-1" }] }
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
            ws2.send(Message::Text(
                serde_json::json!({
                    "op": SATORI_OP_EVENT,
                    "body": {
                        "sn": 43,
                        "type": "message-created",
                        "login": { "platform": "qq", "self_id": "bot-1" },
                        "channel": { "id": "dm-1", "type": 1 },
                        "user": { "id": "u-1", "name": "Alice" },
                        "message": { "content": "after-reconnect" }
                    }
                })
                .to_string()
                .into(),
            ))
            .await
            .unwrap();
            drop(ws2);
        });

        let (_, ws_url) = derive_satori_urls(&format!("http://{addr}/v1")).unwrap();
        let (event_tx, mut rx) = broadcast::channel(16);
        let (state_tx, state_rx) = watch::channel(ConnectorState::Connecting);
        let ctx = SatoriLoopContext {
            connector_id: "sat-retry".to_string(),
            ws_url,
            token: "tok".to_string(),
            identity: Arc::new(StdMutex::new(SatoriIdentity::default())),
            event_tx,
            state_tx,
            shutdown: CancellationToken::new(),
        };
        let last_sn = StdMutex::new(None::<i64>);

        // 第 1 轮异常断开：因已收到 READY，session_started 必为 true（触发退避重置）并切入 Reconnecting
        let first_outcome = run_ws_attempt(&ctx, &last_sn).await;
        assert!(matches!(
            first_outcome,
            AttemptOutcome::Failed {
                session_started: true,
                ..
            }
        ));
        assert_eq!(*state_rx.borrow(), ConnectorState::Reconnecting);
        assert_eq!(rx.recv().await.unwrap().text, "before-drop");
        assert_eq!(*last_sn.lock().unwrap(), Some(42));

        // 第 2 轮重连：携带 sn=42 恢复并收到新事件
        let second_outcome = run_ws_attempt(&ctx, &last_sn).await;
        assert!(matches!(
            second_outcome,
            AttemptOutcome::Failed {
                session_started: true,
                ..
            }
        ));
        assert_eq!(rx.recv().await.unwrap().text, "after-reconnect");
        assert_eq!(*last_sn.lock().unwrap(), Some(43));

        server.await.unwrap();
    }
}
