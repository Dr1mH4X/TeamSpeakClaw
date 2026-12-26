use std::collections::{BTreeMap, BTreeSet};
use std::process::Stdio;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::future::join_all;
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, Tool as RmcpTool,
};
use rmcp::service::{NotificationContext, Peer, RoleClient, RunningService, ServiceError};
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use rmcp::transport::TokioChildProcess;
use rmcp::ClientHandler;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, Mutex, Notify};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};
use url::Url;

use crate::config::mcp::{
    normalize_mcp_http_url, parse_stdio_command, validate_mcp_servers, ParsedStdioCommand,
    STARTUP_TIMEOUT_SECS, TOOL_CALL_TIMEOUT_SECS,
};
use crate::config::{McpServerConfig, McpTransport};
use crate::mcp::content::{render_call_tool_result, sanitize_external_text, McpCallOutput};
use crate::mcp::http_transport::McpHttpClient;
use crate::mcp::naming::public_tool_name;
use crate::mcp::oauth::OAuthTokenProvider;
use crate::mcp::redact::SecretRedactor;

const CATALOG_SUMMARY_MAX_CHARS: usize = 160;
const STDERR_LOG_MAX_CHARS: usize = 512;
const STDERR_LINE_MAX_BYTES: usize = 16 * 1024;
const RECONNECT_INITIAL_BACKOFF: Duration = Duration::from_secs(2);
const RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(60);
const HEALTH_POLL_INTERVAL: Duration = Duration::from_secs(2);
const CLOSE_SERVICE_TIMEOUT: Duration = Duration::from_secs(5);
const SHUTDOWN_GUARD_TIMEOUT: Duration = Duration::from_secs(8);
const SUPERVISOR_CMD_CAPACITY: usize = 32;

/// 单个 MCP 服务器的运行连接状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpServerState {
    Connecting,
    Connected,
    Reconnecting,
    Down,
}

impl McpServerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Reconnecting => "reconnecting",
            Self::Down => "down",
        }
    }
}

/// 单个 MCP 服务器的对外状态快照（用于 `mcp_tools` 目录查询与启动摘要）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerStatus {
    pub name: String,
    pub description: String,
    pub transport: McpTransport,
    pub state: McpServerState,
    pub tool_count: usize,
    pub last_error: Option<String>,
}

/// 经过名称规范化与 Schema 规整后的外部 MCP 工具元数据。
#[derive(Debug, Clone, PartialEq)]
pub struct McpToolInfo {
    pub public_name: String,
    pub server_name: String,
    pub raw_name: String,
    pub description: String,
    pub input_schema: Value,
}

impl McpToolInfo {
    /// 导出 OpenAI function calling 工具 schema。
    pub fn to_openai_schema(&self) -> Value {
        serde_json::json!({
            "type": "function",
            "function": {
                "name": self.public_name,
                "description": self.description,
                "parameters": self.input_schema,
            }
        })
    }

    /// 导出单行、折叠空白且不超过 160 字符的简短目录摘要，供 `mcp_tools { action: "list" }` 展示。
    pub fn catalog_summary(&self) -> String {
        let collapsed = self
            .description
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        truncate_summary(&collapsed, CATALOG_SUMMARY_MAX_CHARS)
    }
}

/// MCP 工具调用失败分类（所有错误文案均已脱敏）。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum McpCallError {
    #[error("MCP tool '{public_name}' is not available")]
    ToolNotFound { public_name: String },
    #[error("MCP server '{server}' is unavailable: {reason}")]
    ServerUnavailable { server: String, reason: String },
    #[error("MCP tool '{public_name}' arguments must be a JSON object")]
    InvalidArguments { public_name: String },
    #[error("MCP tool '{public_name}' timed out after {timeout_secs}s")]
    TimedOut {
        public_name: String,
        timeout_secs: u64,
    },
    #[error("MCP tool '{public_name}' was cancelled")]
    Cancelled { public_name: String },
    #[error("MCP tool '{public_name}' failed: {message}")]
    CallFailed {
        public_name: String,
        message: String,
    },
}

#[derive(Debug, Clone, Copy)]
struct SupervisorTiming {
    startup_timeout: Duration,
    tool_call_timeout: Duration,
    initial_backoff: Duration,
    max_backoff: Duration,
}

enum SupervisorCmd {
    RefreshTools { expected_gen: u64 },
}

#[derive(Clone)]
struct McpClientHandler {
    server_name: String,
    session_gen: u64,
    cmd_tx: mpsc::Sender<SupervisorCmd>,
}

impl ClientHandler for McpClientHandler {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("teamspeakclaw", env!("CARGO_PKG_VERSION")),
        )
    }

    fn on_tool_list_changed(
        &self,
        _context: NotificationContext<RoleClient>,
    ) -> impl std::future::Future<Output = ()> + Send + '_ {
        if self
            .cmd_tx
            .try_send(SupervisorCmd::RefreshTools {
                expected_gen: self.session_gen,
            })
            .is_err()
        {
            debug!(
                server = %self.server_name,
                "Dropped duplicate/backpressured MCP tools/list_changed notification"
            );
        }
        std::future::ready(())
    }
}

enum ResolvedServerTransport {
    Stdio(ParsedStdioCommand),
    StreamableHttp {
        url: Url,
        oauth: Option<Arc<OAuthTokenProvider>>,
    },
}

struct ServerRuntimeSnapshot {
    state: McpServerState,
    last_error: Option<String>,
    tools: Vec<McpToolInfo>,
    session_gen: u64,
    peer: Option<Peer<RoleClient>>,
}

struct ServerSlot {
    name: String,
    description: String,
    transport_kind: McpTransport,
    transport: ResolvedServerTransport,
    redactor: SecretRedactor,
    runtime: RwLock<ServerRuntimeSnapshot>,
    cmd_tx: mpsc::Sender<SupervisorCmd>,
    unhealthy_notify: Notify,
}

impl ServerSlot {
    fn new(config: &McpServerConfig, cmd_tx: mpsc::Sender<SupervisorCmd>) -> Result<Self> {
        let transport_kind = config.transport()?;
        let name = config.resolved_name()?;
        let redactor = SecretRedactor::from_config(config);
        let (description, transport) = match transport_kind {
            McpTransport::Stdio => {
                let parsed = parse_stdio_command(&config.command)?;
                (
                    config.description.trim().to_string(),
                    ResolvedServerTransport::Stdio(parsed),
                )
            }
            McpTransport::StreamableHttp => {
                let url = normalize_mcp_http_url(&config.url)?;
                let oauth = if !config.client_id.trim().is_empty()
                    && !config.client_secret.trim().is_empty()
                {
                    Some(Arc::new(OAuthTokenProvider::new(
                        url.clone(),
                        config.client_id.clone(),
                        config.client_secret.clone(),
                        redactor.clone(),
                    )?))
                } else {
                    None
                };
                (
                    String::new(),
                    ResolvedServerTransport::StreamableHttp { url, oauth },
                )
            }
        };

        Ok(Self {
            name,
            description,
            transport_kind,
            transport,
            redactor,
            runtime: RwLock::new(ServerRuntimeSnapshot {
                state: McpServerState::Connecting,
                last_error: None,
                tools: Vec::new(),
                session_gen: 0,
                peer: None,
            }),
            cmd_tx,
            unhealthy_notify: Notify::new(),
        })
    }

    fn next_session_gen(&self) -> u64 {
        let mut guard = self.runtime.write().unwrap_or_else(PoisonError::into_inner);
        guard.session_gen = guard.session_gen.saturating_add(1);
        guard.session_gen
    }

    fn set_connected(&self, session_gen: u64, peer: Peer<RoleClient>, tools: Vec<McpToolInfo>) {
        let mut guard = self.runtime.write().unwrap_or_else(PoisonError::into_inner);
        guard.state = McpServerState::Connected;
        guard.last_error = None;
        guard.session_gen = session_gen;
        guard.peer = Some(peer);
        guard.tools = tools;
    }

    fn swap_tools_if_gen(&self, expected_gen: u64, tools: Vec<McpToolInfo>) -> bool {
        let mut guard = self.runtime.write().unwrap_or_else(PoisonError::into_inner);
        if guard.session_gen != expected_gen || guard.state != McpServerState::Connected {
            return false;
        }
        guard.tools = tools;
        true
    }

    fn set_reconnecting(&self, reason: String) {
        let mut guard = self.runtime.write().unwrap_or_else(PoisonError::into_inner);
        guard.state = McpServerState::Reconnecting;
        guard.last_error = Some(reason);
        guard.peer = None;
    }

    fn set_down(&self) {
        let mut guard = self.runtime.write().unwrap_or_else(PoisonError::into_inner);
        guard.state = McpServerState::Down;
        guard.peer = None;
    }

    fn mark_unhealthy_from_caller(&self, expected_gen: u64, reason: String) {
        let changed = {
            let mut guard = self.runtime.write().unwrap_or_else(PoisonError::into_inner);
            if guard.session_gen != expected_gen || guard.state != McpServerState::Connected {
                false
            } else {
                guard.state = McpServerState::Reconnecting;
                guard.last_error = Some(reason);
                guard.peer = None;
                true
            }
        };
        if changed {
            // 零丢弃唤醒：即便 cmd_tx 被 RefreshTools 填满，Notify 也会持久保存许可并立即唤醒监管协程。
            self.unhealthy_notify.notify_one();
        }
    }

    fn unhealthy_reason(&self, expected_gen: u64) -> Option<String> {
        let guard = self.runtime.read().unwrap_or_else(PoisonError::into_inner);
        if guard.session_gen == expected_gen && guard.state == McpServerState::Reconnecting {
            Some(
                guard
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "MCP server marked unhealthy".to_string()),
            )
        } else {
            None
        }
    }

    fn status(&self) -> McpServerStatus {
        let guard = self.runtime.read().unwrap_or_else(PoisonError::into_inner);
        let tool_count = if guard.state == McpServerState::Connected {
            guard.tools.len()
        } else {
            0
        };
        McpServerStatus {
            name: self.name.clone(),
            description: self.description.clone(),
            transport: self.transport_kind,
            state: guard.state,
            tool_count,
            last_error: guard.last_error.clone(),
        }
    }
}

#[derive(Clone)]
struct ToolRoute {
    server_idx: usize,
    info: McpToolInfo,
}

type ToolIndex = Arc<RwLock<BTreeMap<String, ToolRoute>>>;

struct ConnectedSession {
    session_gen: u64,
    service: RunningService<RoleClient, McpClientHandler>,
    stderr_task: Option<JoinHandle<()>>,
    tools: Vec<McpToolInfo>,
}

enum SyncToolsError {
    TransportFatal(String),
    Recoverable(String),
    Cancelled,
}

struct LiveManager {
    servers: Vec<Arc<ServerSlot>>,
    index: ToolIndex,
    shutdown: CancellationToken,
    tool_call_timeout: Duration,
    supervisors: Mutex<Vec<JoinHandle<()>>>,
}

/// 外部 MCP 服务器连接管理器：负责多服务器并发初始化、单服务器故障隔离、
/// 指数退避后台重连、两阶段工具目录刷新（Fetch -> Swap）、超时与取消传播以及优雅停机。
pub struct McpManager {
    live: LiveManager,
}

impl McpManager {
    /// 启动所有已配置的 MCP 服务器。未配置任何服务器时直接返回空管理器；
    /// 单个服务器连接失败不会中止主程序启动，自动转入后台指数退避重连。
    pub async fn start(configs: &[McpServerConfig], shutdown: CancellationToken) -> Result<Self> {
        Self::start_with_timing(
            configs,
            shutdown,
            SupervisorTiming {
                startup_timeout: Duration::from_secs(STARTUP_TIMEOUT_SECS),
                tool_call_timeout: Duration::from_secs(TOOL_CALL_TIMEOUT_SECS),
                initial_backoff: RECONNECT_INITIAL_BACKOFF,
                max_backoff: RECONNECT_MAX_BACKOFF,
            },
        )
        .await
    }

    async fn start_with_timing(
        configs: &[McpServerConfig],
        shutdown: CancellationToken,
        timing: SupervisorTiming,
    ) -> Result<Self> {
        validate_mcp_servers(configs)?;
        let internal_shutdown = shutdown.child_token();
        let index: ToolIndex = Arc::new(RwLock::new(BTreeMap::new()));

        if configs.is_empty() {
            return Ok(Self {
                live: LiveManager {
                    servers: Vec::new(),
                    index,
                    shutdown: internal_shutdown,
                    tool_call_timeout: timing.tool_call_timeout,
                    supervisors: Mutex::new(Vec::new()),
                },
            });
        }

        let mut slots = Vec::with_capacity(configs.len());
        let mut receivers = Vec::with_capacity(configs.len());
        for cfg in configs {
            let (cmd_tx, cmd_rx) = mpsc::channel(SUPERVISOR_CMD_CAPACITY);
            slots.push(Arc::new(ServerSlot::new(cfg, cmd_tx)?));
            receivers.push(cmd_rx);
        }

        // 并发建立各服务器初始连接并执行首次工具目录同步（单实例失败始终隔离）
        let connect_futs = slots.iter().map(|slot| {
            let slot = slot.clone();
            let ct = internal_shutdown.clone();
            async move { connect_and_sync(&slot, timing.startup_timeout, &ct).await }
        });
        let results = join_all(connect_futs).await;

        let mut connected_sessions: Vec<Option<ConnectedSession>> = Vec::with_capacity(slots.len());
        for (slot, outcome) in slots.iter().zip(results) {
            match outcome {
                Ok(session) => {
                    info!(
                        server = %slot.name,
                        transport = %slot.transport_kind,
                        tools = session.tools.len(),
                        "MCP server connected"
                    );
                    slot.set_connected(
                        session.session_gen,
                        session.service.peer().clone(),
                        session.tools.clone(),
                    );
                    connected_sessions.push(Some(session));
                }
                Err(err) => {
                    let redacted = slot.redactor.redact(&err);
                    warn!(
                        server = %slot.name,
                        transport = %slot.transport_kind,
                        error = %redacted,
                        "MCP server failed to connect during startup; entering background reconnect"
                    );
                    slot.set_reconnecting(redacted);
                    connected_sessions.push(None);
                }
            }
        }

        rebuild_tool_index(&slots, &index);

        let all_slots = slots.clone();
        let mut supervisors = Vec::with_capacity(slots.len());
        for ((slot, cmd_rx), initial_session) in
            slots.iter().cloned().zip(receivers).zip(connected_sessions)
        {
            let ctx = SupervisorContext {
                slot,
                all_slots: all_slots.clone(),
                index: index.clone(),
                shutdown: internal_shutdown.clone(),
                startup_timeout: timing.startup_timeout,
                initial_backoff: timing.initial_backoff,
                max_backoff: timing.max_backoff,
            };
            let handle = tokio::spawn(async move {
                run_server_supervisor(ctx, cmd_rx, initial_session).await;
            });
            supervisors.push(handle);
        }

        Ok(Self {
            live: LiveManager {
                servers: slots,
                index,
                shutdown: internal_shutdown,
                tool_call_timeout: timing.tool_call_timeout,
                supervisors: Mutex::new(supervisors),
            },
        })
    }

    /// 是否配置了至少一个 MCP 服务器。
    pub fn has_enabled_servers(&self) -> bool {
        !self.live.servers.is_empty()
    }

    /// 按服务器名称排序返回所有已配置 MCP 服务器的实时状态快照。
    pub fn server_statuses(&self) -> Vec<McpServerStatus> {
        let mut statuses: Vec<McpServerStatus> =
            self.live.servers.iter().map(|slot| slot.status()).collect();
        statuses.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        statuses
    }

    /// 按 `public_name` 排序返回当前所有 `Connected` 服务器的可用工具目录。
    pub fn list_tools(&self) -> Vec<McpToolInfo> {
        let index = self
            .live
            .index
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        for route in index.values() {
            let is_connected = self.live.servers[route.server_idx]
                .runtime
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .state
                == McpServerState::Connected;
            if is_connected {
                out.push(route.info.clone());
            }
        }
        out
    }

    /// 按 `public_name` 查询当前处于 `Connected` 状态的单个工具元数据。
    pub fn get_tool(&self, public_name: &str) -> Option<McpToolInfo> {
        let index = self
            .live
            .index
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let route = index.get(public_name)?;
        let is_connected = self.live.servers[route.server_idx]
            .runtime
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .state
            == McpServerState::Connected;
        is_connected.then(|| route.info.clone())
    }

    /// 按对外 `public_name` 调度并执行上游 MCP 工具调用（上游实际发送 `raw_name`）：
    /// - `cancel` 触发时立即返回 `McpCallError::Cancelled`，且不将健康服务器标为异常；
    /// - 超时或致命传输错误仅将该服务器切入 `Reconnecting` 并触发后台退避重连，隔离其余服务器。
    pub async fn call_tool(
        &self,
        public_name: &str,
        args: Value,
        cancel: &CancellationToken,
    ) -> Result<McpCallOutput, McpCallError> {
        call_tool_live(&self.live, public_name, args, cancel).await
    }

    /// 取消全部 MCP 监管任务并带超时等待子进程与 HTTP 会话优雅收尾。
    pub async fn shutdown(&self) {
        self.live.shutdown.cancel();
        let handles = {
            let mut guard = self.live.supervisors.lock().await;
            std::mem::take(&mut *guard)
        };
        if handles.is_empty() {
            for slot in &self.live.servers {
                slot.set_down();
            }
            return;
        }
        let abort_handles: Vec<_> = handles.iter().map(|handle| handle.abort_handle()).collect();
        if tokio::time::timeout(SHUTDOWN_GUARD_TIMEOUT, join_all(handles))
            .await
            .is_err()
        {
            warn!(
                timeout_secs = SHUTDOWN_GUARD_TIMEOUT.as_secs(),
                "Timed out waiting for MCP server supervisors to shut down; aborting remaining tasks"
            );
            for abort in abort_handles {
                abort.abort();
            }
        }
        for slot in &self.live.servers {
            slot.set_down();
        }
    }
}

async fn call_tool_live(
    live: &LiveManager,
    public_name: &str,
    args: Value,
    cancel: &CancellationToken,
) -> Result<McpCallOutput, McpCallError> {
    let arguments = match args {
        Value::Object(map) => Some(map),
        Value::Null => None,
        _ => {
            return Err(McpCallError::InvalidArguments {
                public_name: public_name.to_string(),
            });
        }
    };

    let route = {
        let index = live.index.read().unwrap_or_else(PoisonError::into_inner);
        index.get(public_name).cloned()
    }
    .ok_or_else(|| McpCallError::ToolNotFound {
        public_name: public_name.to_string(),
    })?;

    let slot = &live.servers[route.server_idx];
    let (peer, session_gen) = {
        let guard = slot.runtime.read().unwrap_or_else(PoisonError::into_inner);
        match (&guard.peer, guard.state) {
            (Some(peer), McpServerState::Connected) => (peer.clone(), guard.session_gen),
            _ => {
                let reason = guard
                    .last_error
                    .clone()
                    .unwrap_or_else(|| format!("server is {}", guard.state.as_str()));
                return Err(McpCallError::ServerUnavailable {
                    server: slot.name.clone(),
                    reason,
                });
            }
        }
    };

    if cancel.is_cancelled() {
        return Err(McpCallError::Cancelled {
            public_name: public_name.to_string(),
        });
    }

    let mut params = CallToolRequestParams::new(route.info.raw_name.clone());
    if let Some(map) = arguments {
        if !map.is_empty() {
            params = params.with_arguments(map);
        }
    }

    let timeout = live.tool_call_timeout;
    let timeout_secs = timeout.as_secs().max(1);
    let call_fut = peer.call_tool(params);
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => {
            // 丢弃 call_fut 会触发 rmcp AbandonedRequestGuard 发送 notifications/cancelled，
            // 语音打断/回合取消绝不将健康服务器标记为异常。
            return Err(McpCallError::Cancelled {
                public_name: public_name.to_string(),
            });
        }
        _ = live.shutdown.cancelled() => {
            return Err(McpCallError::ServerUnavailable {
                server: slot.name.clone(),
                reason: "MCP manager is shutting down".to_string(),
            });
        }
        _ = tokio::time::sleep(timeout) => {
            let reason = format!(
                "tool call '{}' timed out after {}s",
                route.info.raw_name, timeout_secs
            );
            slot.mark_unhealthy_from_caller(session_gen, reason);
            return Err(McpCallError::TimedOut {
                public_name: public_name.to_string(),
                timeout_secs,
            });
        }
        res = call_fut => res,
    };

    match result {
        Ok(call_result) => Ok(render_call_tool_result(
            &slot.name,
            public_name,
            &route.info.raw_name,
            call_result,
            &slot.redactor,
        )),
        Err(err) => match err {
            ServiceError::TransportClosed
            | ServiceError::TransportSend(_)
            | ServiceError::Timeout { .. } => {
                let redacted = slot.redactor.redact(&err.to_string());
                slot.mark_unhealthy_from_caller(session_gen, redacted.clone());
                Err(McpCallError::ServerUnavailable {
                    server: slot.name.clone(),
                    reason: redacted,
                })
            }
            other => {
                let redacted = slot.redactor.redact(&other.to_string());
                Err(McpCallError::CallFailed {
                    public_name: public_name.to_string(),
                    message: redacted,
                })
            }
        },
    }
}

struct SupervisorContext {
    slot: Arc<ServerSlot>,
    all_slots: Vec<Arc<ServerSlot>>,
    index: ToolIndex,
    shutdown: CancellationToken,
    startup_timeout: Duration,
    initial_backoff: Duration,
    max_backoff: Duration,
}

async fn run_server_supervisor(
    ctx: SupervisorContext,
    mut cmd_rx: mpsc::Receiver<SupervisorCmd>,
    initial_session: Option<ConnectedSession>,
) {
    let SupervisorContext {
        slot,
        all_slots,
        index,
        shutdown,
        startup_timeout,
        initial_backoff,
        max_backoff,
    } = ctx;
    let mut active = initial_session.map(|s| (s.session_gen, s.service, s.stderr_task));
    let mut backoff = initial_backoff;
    let mut health_tick = tokio::time::interval(HEALTH_POLL_INTERVAL);
    health_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        if shutdown.is_cancelled() {
            break;
        }

        if let Some((current_gen, service, stderr_task)) = active.take() {
            let reason = loop {
                if let Some(reason) = slot.unhealthy_reason(current_gen) {
                    break reason;
                }
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => {
                        close_session(service, stderr_task).await;
                        slot.set_down();
                        return;
                    }
                    _ = slot.unhealthy_notify.notified() => {
                        if let Some(reason) = slot.unhealthy_reason(current_gen) {
                            break reason;
                        }
                    }
                    maybe_cmd = cmd_rx.recv() => {
                        let Some(cmd) = maybe_cmd else {
                            close_session(service, stderr_task).await;
                            slot.set_down();
                            return;
                        };
                        if let Some(reason) = slot.unhealthy_reason(current_gen) {
                            break reason;
                        }
                        match cmd {
                            SupervisorCmd::RefreshTools { expected_gen } => {
                                if expected_gen != current_gen {
                                    continue;
                                }
                                match fetch_and_normalize_tools(
                                    &slot.name,
                                    service.peer(),
                                    startup_timeout,
                                    &shutdown,
                                    &slot.redactor,
                                )
                                .await
                                {
                                    Ok(new_tools) => {
                                        let count = new_tools.len();
                                        if slot.swap_tools_if_gen(current_gen, new_tools) {
                                            rebuild_tool_index(&all_slots, &index);
                                            info!(
                                                server = %slot.name,
                                                tools = count,
                                                "MCP tool catalog refreshed"
                                            );
                                        }
                                    }
                                    Err(SyncToolsError::TransportFatal(reason)) => {
                                        break reason;
                                    }
                                    Err(SyncToolsError::Recoverable(reason)) => {
                                        // 两阶段 Fetch -> Swap：拉取/校验失败时保持旧快照完整不动
                                        warn!(
                                            server = %slot.name,
                                            error = %reason,
                                            "MCP tool catalog refresh failed; keeping previous snapshot"
                                        );
                                    }
                                    Err(SyncToolsError::Cancelled) => {
                                        close_session(service, stderr_task).await;
                                        slot.set_down();
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    _ = health_tick.tick() => {
                        if let Some(reason) = slot.unhealthy_reason(current_gen) {
                            break reason;
                        }
                        if service.is_closed() || service.peer().is_transport_closed() {
                            break "MCP server transport closed unexpectedly".to_string();
                        }
                    }
                }
            };

            let redacted = slot.redactor.redact(&reason);
            warn!(
                server = %slot.name,
                error = %redacted,
                "MCP server marked unavailable; closing session and scheduling reconnect"
            );
            slot.set_reconnecting(redacted);
            close_session(service, stderr_task).await;
            while cmd_rx.try_recv().is_ok() {}
            backoff = initial_backoff;
            continue;
        }

        // Reconnecting 状态：指数退避等待后尝试重连与全量工具同步
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => break,
            _ = tokio::time::sleep(backoff) => {}
        }
        if shutdown.is_cancelled() {
            break;
        }

        match connect_and_sync(&slot, startup_timeout, &shutdown).await {
            Ok(session) => {
                info!(
                    server = %slot.name,
                    tools = session.tools.len(),
                    "MCP server reconnected"
                );
                slot.set_connected(
                    session.session_gen,
                    session.service.peer().clone(),
                    session.tools,
                );
                rebuild_tool_index(&all_slots, &index);
                backoff = initial_backoff;
                active = Some((session.session_gen, session.service, session.stderr_task));
            }
            Err(err) => {
                let redacted = slot.redactor.redact(&err);
                warn!(
                    server = %slot.name,
                    error = %redacted,
                    next_retry_secs = backoff.as_secs_f32(),
                    "MCP server reconnect attempt failed"
                );
                slot.set_reconnecting(redacted);
                backoff = backoff.saturating_mul(2).min(max_backoff);
            }
        }
    }

    if let Some((_, service, stderr_task)) = active.take() {
        close_session(service, stderr_task).await;
    }
    slot.set_down();
}

async fn connect_and_sync(
    slot: &ServerSlot,
    timeout: Duration,
    shutdown: &CancellationToken,
) -> std::result::Result<ConnectedSession, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    let session_gen = slot.next_session_gen();
    let handler = McpClientHandler {
        server_name: slot.name.clone(),
        session_gen,
        cmd_tx: slot.cmd_tx.clone(),
    };
    let service_ct = shutdown.child_token();

    let (service, stderr_task) = match &slot.transport {
        ResolvedServerTransport::Stdio(parsed) => {
            let (transport, stderr_opt) = spawn_stdio_transport(parsed)
                .map_err(|err| slot.redactor.redact(&err.to_string()))?;
            let stderr_task = stderr_opt.map(|stderr| {
                spawn_stderr_drain(
                    slot.name.clone(),
                    stderr,
                    slot.redactor.clone(),
                    service_ct.clone(),
                )
            });

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let serve_result = tokio::select! {
                biased;
                _ = shutdown.cancelled() => {
                    if let Some(task) = stderr_task {
                        task.abort();
                    }
                    return Err("shutdown requested during MCP stdio handshake".to_string());
                }
                res = tokio::time::timeout(
                    remaining,
                    rmcp::service::serve_client_with_ct(handler, transport, service_ct.clone()),
                ) => res,
            };

            match serve_result {
                Ok(Ok(service)) => (service, stderr_task),
                Ok(Err(err)) => {
                    service_ct.cancel();
                    if let Some(task) = stderr_task {
                        task.abort();
                    }
                    return Err(slot.redactor.redact(&format!("handshake failed: {err}")));
                }
                Err(_) => {
                    service_ct.cancel();
                    if let Some(task) = stderr_task {
                        task.abort();
                    }
                    return Err(format!(
                        "startup handshake timed out after {}s",
                        timeout.as_secs().max(1)
                    ));
                }
            }
        }
        ResolvedServerTransport::StreamableHttp { url, oauth } => {
            let http_client = McpHttpClient::new(oauth.clone(), slot.redactor.clone())
                .map_err(|err| slot.redactor.redact(&err.to_string()))?;
            let mut transport_cfg =
                StreamableHttpClientTransportConfig::with_uri(url.as_str().to_string());
            transport_cfg.retry_config = http_client.sse_retry_policy();
            let transport = StreamableHttpClientTransport::with_client(http_client, transport_cfg);

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let serve_result = tokio::select! {
                biased;
                _ = shutdown.cancelled() => {
                    return Err("shutdown requested during MCP HTTP handshake".to_string());
                }
                res = tokio::time::timeout(
                    remaining,
                    rmcp::service::serve_client_with_ct(handler, transport, service_ct.clone()),
                ) => res,
            };

            match serve_result {
                Ok(Ok(service)) => (service, None),
                Ok(Err(err)) => {
                    service_ct.cancel();
                    return Err(slot.redactor.redact(&format!("handshake failed: {err}")));
                }
                Err(_) => {
                    service_ct.cancel();
                    return Err(format!(
                        "startup handshake timed out after {}s",
                        timeout.as_secs().max(1)
                    ));
                }
            }
        }
    };

    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
    match fetch_and_normalize_tools(
        &slot.name,
        service.peer(),
        remaining,
        shutdown,
        &slot.redactor,
    )
    .await
    {
        Ok(tools) => Ok(ConnectedSession {
            session_gen,
            service,
            stderr_task,
            tools,
        }),
        Err(err) => {
            close_session(service, stderr_task).await;
            let msg = match err {
                SyncToolsError::TransportFatal(m) | SyncToolsError::Recoverable(m) => m,
                SyncToolsError::Cancelled => "shutdown requested during tool list sync".to_string(),
            };
            Err(msg)
        }
    }
}

fn spawn_stdio_transport(
    parsed: &ParsedStdioCommand,
) -> Result<(TokioChildProcess, Option<tokio::process::ChildStderr>)> {
    let mut cmd = Command::new(&parsed.program);
    cmd.args(&parsed.args);
    cmd.envs(&parsed.env);
    TokioChildProcess::builder(cmd)
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to spawn MCP stdio command '{}'", parsed.program))
}

fn spawn_stderr_drain(
    server_name: String,
    stderr: tokio::process::ChildStderr,
    redactor: SecretRedactor,
    cancel: CancellationToken,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        drain_stderr_bounded(&server_name, stderr, &redactor, &cancel).await;
    })
}

async fn drain_stderr_bounded<R: AsyncRead + Unpin>(
    server_name: &str,
    reader: R,
    redactor: &SecretRedactor,
    cancel: &CancellationToken,
) {
    let mut reader = BufReader::new(reader);
    let mut line_buf = Vec::new();
    let mut discarding = false;

    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            res = reader.fill_buf() => match res {
                Ok([]) | Err(_) => {
                    flush_stderr_line(server_name, &mut line_buf, redactor);
                    break;
                }
                Ok(buf) => buf,
            }
        };

        let consumed = if let Some(nl_pos) = chunk.iter().position(|&b| b == b'\n') {
            if !discarding {
                let take = STDERR_LINE_MAX_BYTES
                    .saturating_sub(line_buf.len())
                    .min(nl_pos);
                line_buf.extend_from_slice(&chunk[..take]);
            }
            flush_stderr_line(server_name, &mut line_buf, redactor);
            discarding = false;
            nl_pos + 1
        } else {
            if !discarding {
                let remaining = STDERR_LINE_MAX_BYTES.saturating_sub(line_buf.len());
                let take = remaining.min(chunk.len());
                line_buf.extend_from_slice(&chunk[..take]);
                if take < chunk.len() {
                    discarding = true;
                }
            }
            chunk.len()
        };
        reader.consume(consumed);
    }
}

fn flush_stderr_line(server_name: &str, line_buf: &mut Vec<u8>, redactor: &SecretRedactor) {
    while line_buf.last() == Some(&b'\r') {
        line_buf.pop();
    }
    if line_buf.is_empty() {
        return;
    }
    let decoded = String::from_utf8_lossy(line_buf);
    let safe = redactor.redact_and_bound(&decoded, STDERR_LOG_MAX_CHARS);
    if !safe.is_empty() {
        debug!(server = %server_name, stderr = %safe, "MCP stdio stderr");
    }
    line_buf.clear();
}

async fn fetch_and_normalize_tools(
    server_name: &str,
    peer: &Peer<RoleClient>,
    timeout: Duration,
    shutdown: &CancellationToken,
    redactor: &SecretRedactor,
) -> std::result::Result<Vec<McpToolInfo>, SyncToolsError> {
    if timeout.is_zero() {
        return Err(SyncToolsError::Recoverable(
            "tools/list timed out".to_string(),
        ));
    }
    let outcome = tokio::select! {
        biased;
        _ = shutdown.cancelled() => return Err(SyncToolsError::Cancelled),
        res = tokio::time::timeout(timeout, peer.list_all_tools()) => res,
    };

    let raw_tools = match outcome {
        Ok(Ok(tools)) => tools,
        Ok(Err(ServiceError::TransportClosed)) => {
            return Err(SyncToolsError::TransportFatal(
                "MCP transport closed during tools/list".to_string(),
            ));
        }
        Ok(Err(ServiceError::TransportSend(err))) => {
            return Err(SyncToolsError::TransportFatal(
                redactor.redact(&format!("transport error during tools/list: {err}")),
            ));
        }
        Ok(Err(err)) => {
            return Err(SyncToolsError::Recoverable(
                redactor.redact(&format!("tools/list failed: {err}")),
            ));
        }
        Err(_) => {
            return Err(SyncToolsError::Recoverable(
                "tools/list timed out".to_string(),
            ));
        }
    };

    normalize_server_tools(server_name, raw_tools).map_err(SyncToolsError::Recoverable)
}

fn normalize_server_tools(
    server_name: &str,
    raw_tools: Vec<RmcpTool>,
) -> std::result::Result<Vec<McpToolInfo>, String> {
    let mut seen_public_names = BTreeSet::new();
    let mut normalized = Vec::with_capacity(raw_tools.len());

    for tool in raw_tools {
        let raw_name = tool.name.to_string();
        if raw_name.trim().is_empty() {
            return Err(format!(
                "MCP server '{server_name}' returned a tool with an empty name"
            ));
        }
        let public_name = public_tool_name(server_name, &raw_name);
        if !seen_public_names.insert(public_name.clone()) {
            return Err(format!(
                "MCP server '{server_name}' produced duplicate public tool name '{public_name}'"
            ));
        }
        let description = sanitize_tool_description(
            server_name,
            &raw_name,
            tool.description.as_deref(),
            tool.title.as_deref(),
        );
        let input_schema = normalize_input_schema(tool.schema_as_json_value());
        normalized.push(McpToolInfo {
            public_name,
            server_name: server_name.to_string(),
            raw_name,
            description,
            input_schema,
        });
    }

    normalized.sort_unstable_by(|a, b| a.public_name.cmp(&b.public_name));
    Ok(normalized)
}

fn sanitize_tool_description(
    server_name: &str,
    raw_name: &str,
    description: Option<&str>,
    title: Option<&str>,
) -> String {
    for candidate in [description, title].into_iter().flatten() {
        let cleaned = sanitize_external_text(candidate);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    format!("MCP tool {raw_name} from server {server_name}")
}

fn normalize_input_schema(schema: Value) -> Value {
    let mut map = match schema {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    map.insert("type".to_string(), Value::String("object".to_string()));
    if !map.get("properties").is_some_and(Value::is_object) {
        map.insert(
            "properties".to_string(),
            Value::Object(serde_json::Map::new()),
        );
    }
    Value::Object(map)
}

fn rebuild_tool_index(servers: &[Arc<ServerSlot>], index: &ToolIndex) {
    let mut guard = index.write().unwrap_or_else(PoisonError::into_inner);
    let mut next = BTreeMap::new();
    for (server_idx, slot) in servers.iter().enumerate() {
        let tools = slot
            .runtime
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .tools
            .clone();
        for info in tools {
            if let Some(existing) = next.insert(
                info.public_name.clone(),
                ToolRoute {
                    server_idx,
                    info: info.clone(),
                },
            ) {
                warn!(
                    public_name = %info.public_name,
                    previous_server = %existing.info.server_name,
                    new_server = %info.server_name,
                    "Unexpected cross-server MCP public tool name collision"
                );
            }
        }
    }
    *guard = next;
}

async fn close_session(
    mut service: RunningService<RoleClient, McpClientHandler>,
    stderr_task: Option<JoinHandle<()>>,
) {
    if let Err(err) = service.close_with_timeout(CLOSE_SERVICE_TIMEOUT).await {
        debug!(error = %err, "MCP service close_with_timeout returned join error");
    }
    if let Some(task) = stderr_task {
        task.abort();
        let _ = task.await;
    }
}

fn truncate_summary(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let prefix: String = text.chars().take(keep).collect();
    format!("{prefix}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn drain_stderr_bounded_handles_oversized_and_non_utf8_lines_without_stalling() {
        let (mut writer, reader) = tokio::io::duplex(4096);
        let redactor = SecretRedactor::from_secrets(&["top-secret-val"], &BTreeMap::new());
        let cancel = CancellationToken::new();

        let drain = tokio::spawn({
            let redactor = redactor.clone();
            let cancel = cancel.clone();
            async move {
                drain_stderr_bounded("srv", reader, &redactor, &cancel).await;
            }
        });

        let mut payload = vec![b'x'; STDERR_LINE_MAX_BYTES * 3];
        payload.extend_from_slice(&[0xff, 0xfe, b'\n']);
        payload.extend_from_slice(b"after-giant-line top-secret-val\n");
        payload.extend_from_slice(b"trailing-without-newline");
        writer.write_all(&payload).await.unwrap();
        drop(writer);

        tokio::time::timeout(Duration::from_secs(2), drain)
            .await
            .expect("bounded stderr drain must finish promptly")
            .unwrap();
    }
}
