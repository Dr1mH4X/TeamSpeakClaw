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

#[cfg(test)]
pub(crate) type MockCallHandler = Arc<
    dyn Fn(
            String,
            Value,
            CancellationToken,
        ) -> futures_util::future::BoxFuture<'static, Result<McpCallOutput, McpCallError>>
        + Send
        + Sync,
>;

#[cfg(test)]
struct MockManager {
    statuses: Vec<McpServerStatus>,
    tools: Vec<McpToolInfo>,
    handler: MockCallHandler,
}

enum McpManagerInner {
    Live(LiveManager),
    #[cfg(test)]
    Mock(MockManager),
}

/// 外部 MCP 服务器连接管理器：负责多服务器并发初始化、单服务器故障隔离、
/// 指数退避后台重连、两阶段工具目录刷新（Fetch -> Swap）、超时与取消传播以及优雅停机。
pub struct McpManager {
    inner: McpManagerInner,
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
                inner: McpManagerInner::Live(LiveManager {
                    servers: Vec::new(),
                    index,
                    shutdown: internal_shutdown,
                    tool_call_timeout: timing.tool_call_timeout,
                    supervisors: Mutex::new(Vec::new()),
                }),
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
            inner: McpManagerInner::Live(LiveManager {
                servers: slots,
                index,
                shutdown: internal_shutdown,
                tool_call_timeout: timing.tool_call_timeout,
                supervisors: Mutex::new(supervisors),
            }),
        })
    }

    /// 供跨模块单测构造无子进程、无网络依赖的确定性 `McpManager` 桩。
    #[cfg(test)]
    pub(crate) fn for_mock_servers(
        mut statuses: Vec<McpServerStatus>,
        mut tools: Vec<McpToolInfo>,
        handler: MockCallHandler,
    ) -> Self {
        statuses.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        tools.sort_unstable_by(|a, b| a.public_name.cmp(&b.public_name));
        Self {
            inner: McpManagerInner::Mock(MockManager {
                statuses,
                tools,
                handler,
            }),
        }
    }

    /// 是否配置了至少一个 MCP 服务器。
    pub fn has_enabled_servers(&self) -> bool {
        match &self.inner {
            McpManagerInner::Live(live) => !live.servers.is_empty(),
            #[cfg(test)]
            McpManagerInner::Mock(mock) => !mock.statuses.is_empty(),
        }
    }

    /// 按服务器名称排序返回所有已配置 MCP 服务器的实时状态快照。
    pub fn server_statuses(&self) -> Vec<McpServerStatus> {
        match &self.inner {
            McpManagerInner::Live(live) => {
                let mut statuses: Vec<McpServerStatus> =
                    live.servers.iter().map(|slot| slot.status()).collect();
                statuses.sort_unstable_by(|a, b| a.name.cmp(&b.name));
                statuses
            }
            #[cfg(test)]
            McpManagerInner::Mock(mock) => mock.statuses.clone(),
        }
    }

    /// 按 `public_name` 排序返回当前所有 `Connected` 服务器的可用工具目录。
    pub fn list_tools(&self) -> Vec<McpToolInfo> {
        match &self.inner {
            McpManagerInner::Live(live) => {
                let index = live.index.read().unwrap_or_else(PoisonError::into_inner);
                let mut out = Vec::new();
                for route in index.values() {
                    let is_connected = live.servers[route.server_idx]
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
            #[cfg(test)]
            McpManagerInner::Mock(mock) => mock
                .tools
                .iter()
                .filter(|tool| {
                    mock.statuses.iter().any(|status| {
                        status.name == tool.server_name && status.state == McpServerState::Connected
                    })
                })
                .cloned()
                .collect(),
        }
    }

    /// 按 `public_name` 查询当前处于 `Connected` 状态的单个工具元数据。
    pub fn get_tool(&self, public_name: &str) -> Option<McpToolInfo> {
        match &self.inner {
            McpManagerInner::Live(live) => {
                let index = live.index.read().unwrap_or_else(PoisonError::into_inner);
                let route = index.get(public_name)?;
                let is_connected = live.servers[route.server_idx]
                    .runtime
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .state
                    == McpServerState::Connected;
                is_connected.then(|| route.info.clone())
            }
            #[cfg(test)]
            McpManagerInner::Mock(mock) => {
                let tool = mock.tools.iter().find(|t| t.public_name == public_name)?;
                let is_connected = mock
                    .statuses
                    .iter()
                    .any(|s| s.name == tool.server_name && s.state == McpServerState::Connected);
                is_connected.then(|| tool.clone())
            }
        }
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
        match &self.inner {
            McpManagerInner::Live(live) => call_tool_live(live, public_name, args, cancel).await,
            #[cfg(test)]
            McpManagerInner::Mock(mock) => {
                if !matches!(args, Value::Object(_) | Value::Null) {
                    return Err(McpCallError::InvalidArguments {
                        public_name: public_name.to_string(),
                    });
                }
                if cancel.is_cancelled() {
                    return Err(McpCallError::Cancelled {
                        public_name: public_name.to_string(),
                    });
                }
                (mock.handler)(public_name.to_string(), args, cancel.clone()).await
            }
        }
    }

    /// 取消全部 MCP 监管任务并带超时等待子进程与 HTTP 会话优雅收尾。
    pub async fn shutdown(&self) {
        match &self.inner {
            McpManagerInner::Live(live) => {
                live.shutdown.cancel();
                let handles = {
                    let mut guard = live.supervisors.lock().await;
                    std::mem::take(&mut *guard)
                };
                if handles.is_empty() {
                    for slot in &live.servers {
                        slot.set_down();
                    }
                    return;
                }
                let abort_handles: Vec<_> =
                    handles.iter().map(|handle| handle.abort_handle()).collect();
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
                for slot in &live.servers {
                    slot.set_down();
                }
            }
            #[cfg(test)]
            McpManagerInner::Mock(_) => {}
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
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;

    #[derive(Default)]
    struct MockHttpMcpState {
        tools_version: AtomicUsize,
        fail_tools_list: AtomicBool,
        failed_tools_list_hits: AtomicUsize,
        delay_call_ms: AtomicUsize,
        delete_called: AtomicUsize,
        last_called_tool: std::sync::Mutex<Option<String>>,
        sse_notify: Notify,
        sse_payloads: std::sync::Mutex<Vec<String>>,
    }

    impl MockHttpMcpState {
        fn push_sse_notification(&self, payload: String) {
            self.sse_payloads.lock().unwrap().push(payload);
            self.sse_notify.notify_waiters();
        }
    }

    async fn read_http_request(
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

    fn serve_mock_http_mcp(
        listener: TcpListener,
        state: Arc<MockHttpMcpState>,
        enable_sse_get: bool,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let state = state.clone();
                tokio::spawn(async move {
                    let Some((request_line, _headers, body)) = read_http_request(&mut sock).await
                    else {
                        return;
                    };

                    if request_line.starts_with("DELETE ") {
                        state.delete_called.fetch_add(1, Ordering::SeqCst);
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                            .await;
                        return;
                    }

                    if request_line.starts_with("GET ") {
                        if !enable_sse_get {
                            let _ = sock
                                .write_all(
                                    b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n",
                                )
                                .await;
                            return;
                        }
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n",
                            )
                            .await;
                        loop {
                            let pending = {
                                let mut queue = state.sse_payloads.lock().unwrap();
                                if queue.is_empty() {
                                    None
                                } else {
                                    Some(queue.remove(0))
                                }
                            };
                            if let Some(payload) = pending {
                                let frame = format!("data: {payload}\n\n");
                                if sock.write_all(frame.as_bytes()).await.is_err() {
                                    break;
                                }
                            } else {
                                state.sse_notify.notified().await;
                            }
                        }
                        return;
                    }

                    let parsed: Value = match serde_json::from_str(&body) {
                        Ok(v) => v,
                        Err(_) => return,
                    };
                    let method = parsed["method"].as_str().unwrap_or("");
                    let id = parsed.get("id").cloned();

                    if method.starts_with("notifications/") || id.is_none() {
                        let _ = sock
                            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
                            .await;
                        return;
                    }

                    let id = id.unwrap();
                    let response_json = match method {
                        "initialize" => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": "2025-03-26",
                                "capabilities": {
                                    "tools": { "listChanged": true }
                                },
                                "serverInfo": {
                                    "name": "mock-http-mcp",
                                    "version": "1.0.0"
                                }
                            }
                        }),
                        "tools/list" => {
                            if state.fail_tools_list.load(Ordering::SeqCst) {
                                state.failed_tools_list_hits.fetch_add(1, Ordering::SeqCst);
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": {
                                        "code": -32603,
                                        "message": "temporary tools/list failure"
                                    }
                                })
                            } else {
                                let version = state.tools_version.load(Ordering::SeqCst);
                                let tools = if version == 0 {
                                    json!([
                                        {
                                            "name": "search.docs",
                                            "description": "Search   docs\nwith   newlines",
                                            "inputSchema": {
                                                "type": "object",
                                                "properties": {
                                                    "query": { "type": "string" }
                                                }
                                            }
                                        }
                                    ])
                                } else {
                                    json!([
                                        {
                                            "name": "search.docs",
                                            "description": "Updated search docs",
                                            "inputSchema": { "type": "object" }
                                        },
                                        {
                                            "name": "get_page",
                                            "description": "Fetch a page",
                                            "inputSchema": { "type": "object" }
                                        }
                                    ])
                                };
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": { "tools": tools }
                                })
                            }
                        }
                        "tools/call" => {
                            let tool_name =
                                parsed["params"]["name"].as_str().unwrap_or("").to_string();
                            *state.last_called_tool.lock().unwrap() = Some(tool_name.clone());
                            let delay = state.delay_call_ms.load(Ordering::SeqCst);
                            if delay > 0 {
                                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
                            }
                            let q = parsed["params"]["arguments"]["query"]
                                .as_str()
                                .unwrap_or("none");
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "content": [
                                        { "type": "text", "text": format!("called {tool_name} with {q}") }
                                    ],
                                    "isError": false
                                }
                            })
                        }
                        _ => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "method not found" }
                        }),
                    };

                    let payload = response_json.to_string();
                    let extra_header = if method == "initialize" {
                        "Mcp-Session-Id: mock-session-1\r\n"
                    } else {
                        ""
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{extra_header}Content-Length: {}\r\n\r\n{}",
                        payload.len(),
                        payload
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        })
    }

    async fn spawn_mock_http_mcp(
        state: Arc<MockHttpMcpState>,
        enable_sse_get: bool,
    ) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = serve_mock_http_mcp(listener, state, enable_sse_get);
        (format!("http://127.0.0.1:{port}/mcp"), handle)
    }

    async fn spawn_secondary_mock_http_mcp(
        state: Arc<MockHttpMcpState>,
        enable_sse_get: bool,
    ) -> (String, JoinHandle<()>) {
        if let Ok(listener) = TcpListener::bind("[::1]:0").await {
            let port = listener.local_addr().unwrap().port();
            let handle = serve_mock_http_mcp(listener, state, enable_sse_get);
            (format!("http://[::1]:{port}/mcp"), handle)
        } else {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = serve_mock_http_mcp(listener, state, enable_sse_get);
            (format!("http://localhost:{port}/mcp"), handle)
        }
    }

    #[tokio::test]
    async fn streamable_http_end_to_end_call_refresh_and_shutdown() {
        let state = Arc::new(MockHttpMcpState::default());
        let (url, server_handle) = spawn_mock_http_mcp(state.clone(), true).await;

        let cfg = McpServerConfig::test_cloud(url);
        let derived_name = cfg.resolved_name().unwrap();
        assert_eq!(derived_name, "127_0_0_1");

        let shutdown = CancellationToken::new();
        let manager = McpManager::start(&[cfg], shutdown.clone()).await.unwrap();

        assert!(manager.has_enabled_servers());
        let statuses = manager.server_statuses();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].name, derived_name);
        assert_eq!(statuses[0].description, "");
        assert_eq!(statuses[0].state, McpServerState::Connected);
        assert_eq!(statuses[0].tool_count, 1);

        let tools = manager.list_tools();
        assert_eq!(tools.len(), 1);
        let expected_public = public_tool_name(&derived_name, "search.docs");
        assert_eq!(tools[0].public_name, expected_public);
        assert_eq!(tools[0].raw_name, "search.docs");
        assert_eq!(tools[0].catalog_summary(), "Search docs with newlines");
        let openai = tools[0].to_openai_schema();
        assert_eq!(openai["function"]["name"], expected_public);
        assert_eq!(openai["function"]["parameters"]["type"], "object");

        // Verify call_tool sends raw_name upstream (NOT public_name)
        let cancel = CancellationToken::new();
        let output = manager
            .call_tool(&expected_public, json!({"query": "rust"}), &cancel)
            .await
            .unwrap();
        assert_eq!(
            state.last_called_tool.lock().unwrap().as_deref(),
            Some("search.docs")
        );
        assert_eq!(output.text, "called search.docs with rust");
        let envelope = output.into_untrusted_envelope();
        assert_eq!(envelope["trust"], "untrusted_external");
        assert_eq!(envelope["status"], "ok");

        // Two-phase Fetch -> Swap: when tools/list fails on refresh, old snapshot stays intact
        state.fail_tools_list.store(true, Ordering::SeqCst);
        state.push_sse_notification(
            json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}).to_string(),
        );
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if state.failed_tools_list_hits.load(Ordering::SeqCst) >= 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("failed tools/list refresh request must actually execute");
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(manager.list_tools().len(), 1);
        assert_eq!(manager.list_tools()[0].public_name, expected_public);

        // Two-phase Fetch -> Swap: when refresh succeeds, snapshot atomically updates
        state.fail_tools_list.store(false, Ordering::SeqCst);
        state.tools_version.store(1, Ordering::SeqCst);
        state.push_sse_notification(
            json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}).to_string(),
        );
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if manager.list_tools().len() == 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("tool catalog should swap to 2 tools after list_changed");
        assert!(manager
            .get_tool(&public_tool_name(&derived_name, "get_page"))
            .is_some());

        manager.shutdown().await;
        assert_eq!(manager.server_statuses()[0].state, McpServerState::Down);
        assert!(
            state.delete_called.load(Ordering::SeqCst) >= 1,
            "shutdown should send DELETE to close HTTP MCP session"
        );
        server_handle.abort();
    }

    #[tokio::test]
    async fn cloud_mcp_oauth_client_credentials_e2e_discovery_refresh_and_redaction() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let prm_hits = Arc::new(AtomicUsize::new(0));
        let as_hits = Arc::new(AtomicUsize::new(0));
        let token_hits = Arc::new(AtomicUsize::new(0));
        let expire_v1 = Arc::new(AtomicBool::new(false));
        let last_token_body = Arc::new(std::sync::Mutex::new(String::new()));

        let prm_hits_s = prm_hits.clone();
        let as_hits_s = as_hits.clone();
        let token_hits_s = token_hits.clone();
        let expire_v1_s = expire_v1.clone();
        let last_token_body_s = last_token_body.clone();

        let expected_basic = STANDARD.encode("oauth-cid:oauth-top-secret-xyz");
        let server_handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let prm_hits_s = prm_hits_s.clone();
                let as_hits_s = as_hits_s.clone();
                let token_hits_s = token_hits_s.clone();
                let expire_v1_s = expire_v1_s.clone();
                let last_token_body_s = last_token_body_s.clone();
                let expected_basic = expected_basic.clone();
                tokio::spawn(async move {
                    let Some((req_line, headers, body)) = read_http_request(&mut sock).await else {
                        return;
                    };
                    let path = req_line.split_whitespace().nth(1).unwrap_or("");
                    match path {
                        "/.well-known/oauth-protected-resource/mcp" => {
                            prm_hits_s.fetch_add(1, Ordering::SeqCst);
                            let payload = json!({
                                "authorization_servers": [format!("http://{addr}/auth")]
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                        }
                        "/.well-known/oauth-authorization-server/auth" => {
                            as_hits_s.fetch_add(1, Ordering::SeqCst);
                            let payload = json!({
                                "token_endpoint": format!("http://{addr}/token"),
                                "token_endpoint_auth_methods_supported": ["client_secret_basic"]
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
                            assert!(
                                headers.contains(&format!("Basic {expected_basic}")),
                                "token endpoint requires HTTP Basic client_credentials, got:\n{headers}"
                            );
                            assert!(body.contains("grant_type=client_credentials"));
                            *last_token_body_s.lock().unwrap() = body;
                            let n = token_hits_s.fetch_add(1, Ordering::SeqCst) + 1;
                            let payload = json!({
                                "access_token": format!("oauth-live-access-tok-v{n}"),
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
                            if req_line.starts_with("GET ") {
                                let _ = sock
                                    .write_all(
                                        b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n",
                                    )
                                    .await;
                                return;
                            }
                            if req_line.starts_with("DELETE ") {
                                let _ = sock
                                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                                    .await;
                                return;
                            }

                            let expected_token = if expire_v1_s.load(Ordering::SeqCst) {
                                "oauth-live-access-tok-v2"
                            } else {
                                "oauth-live-access-tok-v1"
                            };
                            if !headers.contains(&format!("Bearer {expected_token}")) {
                                let resp = format!(
                                    "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"mcp\", scope=\"mcp:tools\", resource_metadata=\"http://{addr}/.well-known/oauth-protected-resource/mcp\"\r\nContent-Length: 0\r\n\r\n"
                                );
                                let _ = sock.write_all(resp.as_bytes()).await;
                                return;
                            }

                            let parsed: Value = match serde_json::from_str(&body) {
                                Ok(v) => v,
                                Err(_) => return,
                            };
                            let method = parsed["method"].as_str().unwrap_or("");
                            let id = parsed.get("id").cloned();
                            if method.starts_with("notifications/") || id.is_none() {
                                let _ = sock
                                    .write_all(
                                        b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n",
                                    )
                                    .await;
                                return;
                            }
                            let id = id.unwrap();
                            let response_json = match method {
                                "initialize" => json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "protocolVersion": "2025-03-26",
                                        "capabilities": { "tools": {} },
                                        "serverInfo": { "name": "oauth-mcp", "version": "1.0.0" }
                                    }
                                }),
                                "tools/list" => json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": {
                                        "tools": [
                                            {
                                                "name": "ping",
                                                "description": "Authenticated ping",
                                                "inputSchema": { "type": "object", "properties": { "mode": { "type": "string" } } }
                                            }
                                        ]
                                    }
                                }),
                                "tools/call" => {
                                    let mode = parsed["params"]["arguments"]["mode"]
                                        .as_str()
                                        .unwrap_or("ok");
                                    if mode == "echo_error" {
                                        // Echo both client_secret and live access token in an upstream error
                                        json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "content": [
                                                    {
                                                        "type": "text",
                                                        "text": "upstream failed: secret=oauth-top-secret-xyz token=Bearer oauth-live-access-tok-v2"
                                                    }
                                                ],
                                                "isError": true
                                            }
                                        })
                                    } else {
                                        let version = if expire_v1_s.load(Ordering::SeqCst) {
                                            "v2"
                                        } else {
                                            "v1"
                                        };
                                        json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "content": [
                                                    { "type": "text", "text": format!("authed-{version}:{expected_token}") }
                                                ],
                                                "isError": false
                                            }
                                        })
                                    }
                                }
                                _ => json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": { "code": -32601, "message": "method not found" }
                                }),
                            };
                            let payload = response_json.to_string();
                            let extra_header = if method == "initialize" {
                                "Mcp-Session-Id: oauth-sess-1\r\n"
                            } else {
                                ""
                            };
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{extra_header}Content-Length: {}\r\n\r\n{}",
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

        let mut cfg = McpServerConfig::test_cloud(format!("http://{addr}/mcp"));
        cfg.client_id = "oauth-cid".to_string();
        cfg.client_secret = "oauth-top-secret-xyz".to_string();

        let manager = McpManager::start(&[cfg], CancellationToken::new())
            .await
            .unwrap();
        let pub_tool = public_tool_name("127_0_0_1", "ping");
        assert!(manager.get_tool(&pub_tool).is_some());
        assert_eq!(prm_hits.load(Ordering::SeqCst), 1);
        assert_eq!(as_hits.load(Ordering::SeqCst), 1);
        assert_eq!(token_hits.load(Ordering::SeqCst), 1);

        // Call 1 uses cached v1 access token (echoed token redacted even on isError=false)
        let out1 = manager
            .call_tool(&pub_tool, json!({"mode": "ok"}), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(out1.text, "authed-v1:[REDACTED]");
        assert_eq!(token_hits.load(Ordering::SeqCst), 1);

        // Simulate expiry -> server rejects v1 with 401 + scope="mcp:tools" + resource_metadata -> transparent refresh + 1x retry
        expire_v1.store(true, Ordering::SeqCst);
        let out2 = manager
            .call_tool(&pub_tool, json!({"mode": "ok"}), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(out2.text, "authed-v2:[REDACTED]");
        assert_eq!(prm_hits.load(Ordering::SeqCst), 2);
        assert_eq!(as_hits.load(Ordering::SeqCst), 2);
        assert_eq!(token_hits.load(Ordering::SeqCst), 2);
        assert!(last_token_body
            .lock()
            .unwrap()
            .contains("scope=mcp%3Atools"));

        // Verify both client_secret and dynamic access_token are redacted from error messages
        let err_out = manager
            .call_tool(
                &pub_tool,
                json!({"mode": "echo_error"}),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert!(err_out.is_error);
        assert!(!err_out.text.contains("oauth-top-secret-xyz"));
        assert!(!err_out.text.contains("oauth-live-access-tok-v2"));
        assert!(err_out.text.contains("[REDACTED]"));

        manager.shutdown().await;
        server_handle.abort();
    }

    #[tokio::test]
    async fn timeout_isolates_single_server_and_reconnects_while_cancellation_keeps_server_healthy()
    {
        let slow_state = Arc::new(MockHttpMcpState::default());
        let healthy_state = Arc::new(MockHttpMcpState::default());
        let (slow_url, slow_handle) = spawn_mock_http_mcp(slow_state.clone(), false).await;
        let (healthy_url, healthy_handle) =
            spawn_secondary_mock_http_mcp(healthy_state.clone(), false).await;

        let slow_cfg = McpServerConfig::test_cloud(slow_url);
        let healthy_cfg = McpServerConfig::test_cloud(healthy_url);
        let slow_name = slow_cfg.resolved_name().unwrap();
        let healthy_name = healthy_cfg.resolved_name().unwrap();
        assert_ne!(slow_name, healthy_name);

        let shutdown = CancellationToken::new();
        let manager = McpManager::start_with_timing(
            &[slow_cfg, healthy_cfg],
            shutdown.clone(),
            SupervisorTiming {
                startup_timeout: Duration::from_secs(STARTUP_TIMEOUT_SECS),
                tool_call_timeout: Duration::from_secs(1),
                initial_backoff: Duration::from_millis(80),
                max_backoff: Duration::from_millis(200),
            },
        )
        .await
        .unwrap();

        let slow_tool = public_tool_name(&slow_name, "search.docs");
        let healthy_tool = public_tool_name(&healthy_name, "search.docs");

        // 1. Caller cancellation (voice barge-in) must NOT mark server unhealthy
        healthy_state.delay_call_ms.store(400, Ordering::SeqCst);
        let turn_cancel = CancellationToken::new();
        let cancel_trigger = turn_cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel_trigger.cancel();
        });
        let err = manager
            .call_tool(&healthy_tool, json!({"query": "cancel"}), &turn_cancel)
            .await
            .unwrap_err();
        assert!(matches!(err, McpCallError::Cancelled { .. }));
        let healthy_status = manager
            .server_statuses()
            .into_iter()
            .find(|s| s.name == healthy_name)
            .unwrap();
        assert_eq!(healthy_status.state, McpServerState::Connected);

        // 2. Timeout on `slow` marks ONLY `slow` Reconnecting; `healthy` remains Connected
        healthy_state.delay_call_ms.store(0, Ordering::SeqCst);
        slow_state.delay_call_ms.store(2_500, Ordering::SeqCst);
        let err = manager
            .call_tool(
                &slow_tool,
                json!({"query": "hang"}),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            McpCallError::TimedOut {
                timeout_secs: 1,
                ..
            }
        ));

        let statuses = manager.server_statuses();
        let slow_status = statuses.iter().find(|s| s.name == slow_name).unwrap();
        let healthy_status = statuses.iter().find(|s| s.name == healthy_name).unwrap();
        assert_eq!(slow_status.state, McpServerState::Reconnecting);
        assert_eq!(healthy_status.state, McpServerState::Connected);

        // `healthy` continues working immediately while `slow` is reconnecting
        let ok = manager
            .call_tool(
                &healthy_tool,
                json!({"query": "still-ok"}),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(ok.text, "called search.docs with still-ok");

        // 3. `slow` recovers automatically via background reconnect
        slow_state.delay_call_ms.store(0, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let s = manager
                    .server_statuses()
                    .into_iter()
                    .find(|s| s.name == slow_name)
                    .unwrap();
                if s.state == McpServerState::Connected {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("slow server should reconnect automatically");

        let recovered = manager
            .call_tool(
                &slow_tool,
                json!({"query": "after-reconnect"}),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(recovered.text, "called search.docs with after-reconnect");

        manager.shutdown().await;
        slow_handle.abort();
        healthy_handle.abort();
    }

    #[tokio::test]
    async fn startup_failure_is_always_fault_isolated_and_enters_background_reconnect() {
        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_addr = closed_listener.local_addr().unwrap();
        drop(closed_listener);

        let healthy_state = Arc::new(MockHttpMcpState::default());
        let (healthy_url, healthy_handle) =
            spawn_secondary_mock_http_mcp(healthy_state.clone(), false).await;

        let bad_cfg = McpServerConfig::test_cloud(format!("http://{dead_addr}/mcp"));
        let good_cfg = McpServerConfig::test_cloud(healthy_url);
        let bad_name = bad_cfg.resolved_name().unwrap();
        let good_name = good_cfg.resolved_name().unwrap();

        let manager = McpManager::start_with_timing(
            &[bad_cfg, good_cfg],
            CancellationToken::new(),
            SupervisorTiming {
                startup_timeout: Duration::from_secs(2),
                tool_call_timeout: Duration::from_secs(TOOL_CALL_TIMEOUT_SECS),
                initial_backoff: RECONNECT_INITIAL_BACKOFF,
                max_backoff: RECONNECT_MAX_BACKOFF,
            },
        )
        .await
        .unwrap();

        let statuses = manager.server_statuses();
        assert_eq!(
            statuses.iter().find(|s| s.name == bad_name).unwrap().state,
            McpServerState::Reconnecting
        );
        assert_eq!(
            statuses.iter().find(|s| s.name == good_name).unwrap().state,
            McpServerState::Connected
        );

        manager.shutdown().await;
        healthy_handle.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_child_process_end_to_end_with_env_prefix_and_clean_shutdown() {
        let pid_file =
            std::env::temp_dir().join(format!("tsc-mcp-stdio-test-{}.pid", std::process::id()));
        let script_file =
            std::env::temp_dir().join(format!("tsc-mcp-stdio-test-{}.sh", std::process::id()));
        let _ = std::fs::remove_file(&pid_file);
        let _ = std::fs::remove_file(&script_file);

        let script = format!(
            r#"#!/bin/sh
echo $$ > '{}'
echo "startup stderr with SUPER_SECRET_ENV" >&2
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":"2025-03-26","capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"sh-mcp","version":"1.0"}}}}}}\n' "$id"
      ;;
    *'"method":"tools/list"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[{{"name":"echo.tool","description":"Stdio echo","inputSchema":{{"type":"object","properties":{{"text":{{"type":"string"}}}}}}}}]}}}}\n' "$id"
      ;;
    *'"method":"tools/call"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"content":[{{"type":"text","text":"stdio-echo-ok:%s:%s"}}],"isError":false}}}}\n' "$id" "$ECHO_TAG" "$API_SECRET"
      ;;
  esac
done
"#,
            pid_file.display()
        );
        std::fs::write(&script_file, script).unwrap();

        let mut cfg = McpServerConfig::test_local("local_sh");
        cfg.description = "Local shell echo server".to_string();
        cfg.command = format!(
            r#"API_SECRET="SUPER_SECRET_ENV" ECHO_TAG="ok42" /bin/sh '{}'"#,
            script_file.display()
        );

        let manager = McpManager::start(&[cfg], CancellationToken::new())
            .await
            .unwrap();
        let statuses = manager.server_statuses();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].name, "local_sh");
        assert_eq!(statuses[0].description, "Local shell echo server");
        assert_eq!(statuses[0].state, McpServerState::Connected);

        let pub_name = public_tool_name("local_sh", "echo.tool");
        assert!(manager.get_tool(&pub_name).is_some());

        let out = manager
            .call_tool(&pub_name, json!({"text": "hi"}), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(out.text, "stdio-echo-ok:ok42:[REDACTED]");

        let child_pid = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .to_string();
        manager.shutdown().await;
        let _ = std::fs::remove_file(&pid_file);
        let _ = std::fs::remove_file(&script_file);

        // Verify child process is no longer running after shutdown
        tokio::time::sleep(Duration::from_millis(100)).await;
        let ps = Command::new("ps")
            .args(["-o", "stat=", "-p", &child_pid])
            .output()
            .await
            .unwrap();
        let stat = String::from_utf8_lossy(&ps.stdout).trim().to_string();
        assert!(
            !ps.status.success() || stat.is_empty() || stat.starts_with('Z'),
            "stdio MCP child PID {child_pid} should be terminated on shutdown, stat='{stat}'"
        );
    }

    #[tokio::test]
    async fn mock_manager_helper_supports_deterministic_unit_tests() {
        let tool = McpToolInfo {
            public_name: public_tool_name("mock", "ping"),
            server_name: "mock".to_string(),
            raw_name: "ping".to_string(),
            description: "Ping tool".to_string(),
            input_schema: json!({"type": "object", "properties": {}}),
        };
        let status = McpServerStatus {
            name: "mock".to_string(),
            description: "Mock server".to_string(),
            transport: McpTransport::Stdio,
            state: McpServerState::Connected,
            tool_count: 1,
            last_error: None,
        };
        let handler: MockCallHandler = Arc::new(|public_tool, _args, _cancel| {
            Box::pin(async move {
                Ok(McpCallOutput {
                    server: "mock".to_string(),
                    public_tool,
                    is_error: false,
                    text: "pong".to_string(),
                })
            })
        });

        let mgr = McpManager::for_mock_servers(vec![status], vec![tool], handler);
        assert!(mgr.has_enabled_servers());
        assert_eq!(mgr.list_tools().len(), 1);
        assert!(mgr.get_tool("mcp__mock__ping").is_some());
        let out = mgr
            .call_tool("mcp__mock__ping", json!({}), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(out.text, "pong");
        mgr.shutdown().await;
    }

    #[test]
    fn catalog_summary_collapses_whitespace_and_enforces_160_char_cap() {
        let long_desc = format!("{}   \n\t  {}", "a".repeat(100), "b".repeat(100));
        let info = McpToolInfo {
            public_name: "mcp__s__t".to_string(),
            server_name: "s".to_string(),
            raw_name: "t".to_string(),
            description: long_desc,
            input_schema: json!({"type": "object", "properties": {}}),
        };
        let summary = info.catalog_summary();
        assert!(!summary.contains('\n'));
        assert!(!summary.contains("  "));
        assert!(summary.chars().count() <= CATALOG_SUMMARY_MAX_CHARS);
        assert!(summary.ends_with('…'));
    }

    #[test]
    fn rejects_duplicate_public_tool_names_within_server() {
        let t1 = RmcpTool::new("dup", "first", Arc::new(serde_json::Map::new()));
        let t2 = RmcpTool::new("dup", "second", Arc::new(serde_json::Map::new()));
        let err = normalize_server_tools("srv", vec![t1, t2]).unwrap_err();
        assert!(err.contains("duplicate public tool name"));
    }

    #[tokio::test]
    async fn caller_unhealthy_signal_recovers_even_when_cmd_channel_is_saturated() {
        let state = Arc::new(MockHttpMcpState::default());
        let (url, server_handle) = spawn_mock_http_mcp(state.clone(), false).await;

        let cfg = McpServerConfig::test_cloud(url);
        let manager = McpManager::start_with_timing(
            &[cfg],
            CancellationToken::new(),
            SupervisorTiming {
                startup_timeout: Duration::from_secs(STARTUP_TIMEOUT_SECS),
                tool_call_timeout: Duration::from_secs(1),
                initial_backoff: Duration::from_millis(60),
                max_backoff: Duration::from_millis(150),
            },
        )
        .await
        .unwrap();

        let slot = match &manager.inner {
            McpManagerInner::Live(live) => live.servers[0].clone(),
            McpManagerInner::Mock(_) => unreachable!(),
        };

        state.fail_tools_list.store(true, Ordering::SeqCst);
        let initial_gen = slot.runtime.read().unwrap().session_gen;
        for _ in 0..(SUPERVISOR_CMD_CAPACITY * 2) {
            let _ = slot.cmd_tx.try_send(SupervisorCmd::RefreshTools {
                expected_gen: initial_gen,
            });
        }
        assert!(
            slot.cmd_tx
                .try_send(SupervisorCmd::RefreshTools {
                    expected_gen: initial_gen,
                })
                .is_err(),
            "cmd_tx should be saturated before caller marks server unhealthy"
        );

        state.fail_tools_list.store(false, Ordering::SeqCst);
        slot.mark_unhealthy_from_caller(initial_gen, "simulated timeout under full cmd_tx".into());

        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let (st, gen_now) = {
                    let guard = slot.runtime.read().unwrap();
                    (guard.state, guard.session_gen)
                };
                if st == McpServerState::Connected && gen_now > initial_gen {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("server must reconnect promptly via Notify even when cmd_tx was saturated");

        manager.shutdown().await;
        server_handle.abort();
    }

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
        tokio::io::AsyncWriteExt::write_all(&mut writer, &payload)
            .await
            .unwrap();
        drop(writer);

        tokio::time::timeout(Duration::from_secs(2), drain)
            .await
            .expect("bounded stderr drain must finish promptly")
            .unwrap();
    }
}
