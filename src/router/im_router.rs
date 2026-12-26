use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use tokio::sync::broadcast;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::adapter::headless::TsAdapter;
use crate::adapter::im::{
    ChatKind, ConnectorEntry, ConnectorPlatform, ConnectorRegistry, ImConnector, ImInboundEvent,
};
use crate::adapter::reconnect::drain_managed_tasks;
use crate::config::{AppConfig, ImConnectorConfig};
use crate::llm::context::SessionSource;
use crate::llm::LlmEngine;
use crate::memory::{MemoryStore, PlatformKey};
use crate::permission::{CallerIdentity, PermissionGate};
use crate::router::{
    strip_trigger_prefix, TurnError, TurnInput, TurnPermit, TurnRequest, TurnSession, TurnSink,
};
use crate::tools::{ImCaller, ImCallerOrigin, ToolRegistry, UnifiedExecutionContext};
use crate::ui::{ActivityLabel, Ui};

/// 通用多平台 IM 路由：并发监听全部已启用连接器的入站流，单个连接器故障或通道关闭仅收敛自身监听任务，
/// 不影响其他连接器或 TeamSpeak 主会话。
#[derive(Clone)]
pub struct ImRouter {
    config: Arc<AppConfig>,
    connectors: Arc<ConnectorRegistry>,
    gate: Arc<PermissionGate>,
    llm: Arc<LlmEngine>,
    registry: Arc<ToolRegistry>,
    ts_adapter: Option<Arc<TsAdapter>>,
    memory: Option<Arc<MemoryStore>>,
    ui: Ui,
}

impl ImRouter {
    pub fn new(
        config: Arc<AppConfig>,
        connectors: Arc<ConnectorRegistry>,
        gate: Arc<PermissionGate>,
        llm: Arc<LlmEngine>,
        registry: Arc<ToolRegistry>,
        ts_adapter: Option<Arc<TsAdapter>>,
        ui: Ui,
    ) -> Self {
        Self {
            config,
            connectors,
            gate,
            llm,
            registry,
            ts_adapter,
            memory: None,
            ui,
        }
    }

    pub fn with_memory(mut self, memory: Option<Arc<MemoryStore>>) -> Self {
        self.memory = memory;
        self
    }

    /// 并发消费所有已启用连接器的事件，直至 `shutdown` 取消；任何单个连接器的事件流关闭都不会向上传播错误。
    #[cfg(test)]
    pub async fn run(&self, shutdown: CancellationToken) {
        self.run_with_subscriptions(self.connectors.subscribe_all(), shutdown)
            .await;
    }

    /// 使用调用方在连接器启动时同步预订阅的事件接收端并发消费入站事件，
    /// 避免启动阶段异步等待期间连接器收到的首批消息在无人订阅时被直接丢弃。
    pub async fn run_with_subscriptions(
        &self,
        subscriptions: Vec<(ConnectorEntry, broadcast::Receiver<ImInboundEvent>)>,
        shutdown: CancellationToken,
    ) {
        if subscriptions.is_empty() {
            return;
        }
        info!(
            connectors = subscriptions.len(),
            "ImRouter: listening for IM connector events"
        );

        let mut listeners = JoinSet::new();
        for (entry, rx) in subscriptions {
            let router = self.clone();
            let listener_shutdown = shutdown.clone();
            listeners.spawn(async move {
                router
                    .run_connector_loop(entry, rx, listener_shutdown)
                    .await;
            });
        }

        while let Some(res) = listeners.join_next().await {
            if let Err(err) = res {
                error!(error = %err, "IM connector listener task panicked; isolated from TeamSpeak session");
            }
        }
    }

    async fn run_connector_loop(
        &self,
        entry: ConnectorEntry,
        mut rx: broadcast::Receiver<ImInboundEvent>,
        shutdown: CancellationToken,
    ) {
        let connector_id = entry.config.id.clone();
        let mut tasks = JoinSet::new();

        loop {
            let event = tokio::select! {
                biased;
                _ = shutdown.cancelled() => break,
                Some(res) = tasks.join_next(), if !tasks.is_empty() => {
                    if let Err(err) = res {
                        error!(
                            connector_id = %connector_id,
                            error = %err,
                            "IM message task failed"
                        );
                    }
                    continue;
                }
                received = rx.recv() => received,
            };

            let event = match event {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    warn!(
                        connector_id = %connector_id,
                        skipped,
                        "IM event router lagged; skipped buffered events"
                    );
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    warn!(
                        connector_id = %connector_id,
                        "IM connector event stream closed; stopping listener without affecting TeamSpeak"
                    );
                    break;
                }
            };

            // 同步准入预检必须在容量占位与到达顺序票据之前完成
            let Some(stripped) = precheck_im_turn(&entry.config, &self.llm, &event) else {
                continue;
            };

            let source = event.session_source();
            let activity_label = ActivityLabel::new(
                platform_activity_tag(event.platform),
                format_activity_target(&event),
            );
            let Ok(permit) = TurnPermit::reserve_with_ui(&self.llm, &self.ui, activity_label)
            else {
                warn!(
                    connector_id = %event.connector_id,
                    chat_id = %event.chat_id,
                    "IM LLM turn queue full; dropping message"
                );
                continue;
            };
            let ticket = self.llm.enqueue_turn_ticket(&source);

            let router = self.clone();
            let connector_cfg = entry.config.clone();
            let connector = entry.connector.clone();
            tasks.spawn(async move {
                let session = permit.acquire_session(&router.llm, &source, ticket).await;
                router
                    .handle_text(connector_cfg, connector, source, event, stripped, session)
                    .await;
            });
        }

        drain_managed_tasks(&mut tasks, "IM message").await;
    }

    async fn handle_text(
        &self,
        connector_cfg: ImConnectorConfig,
        connector: Arc<dyn ImConnector>,
        source: SessionSource,
        event: ImInboundEvent,
        stripped: String,
        session: TurnSession,
    ) {
        let caller_role = connector_cfg
            .resolve_role(&event.sender_id)
            .map(str::to_string);
        let online = match self.ts_adapter {
            Some(ref adapter) => adapter.list_clients_json(0).await.0,
            None => String::new(),
        };
        let origin = ImCallerOrigin {
            connector_id: event.connector_id.clone(),
            platform: event.platform,
            chat_kind: event.chat_kind,
            chat_id: event.chat_id.clone(),
            sender_id: event.sender_id.clone(),
        };
        let caller_key = PlatformKey::for_im(&origin.connector_id, &origin.sender_id);
        let (local_now, hot_memory) = crate::router::build_turn_extras(
            &self.config,
            self.memory.as_ref(),
            caller_key.as_ref(),
        )
        .await;
        let user_ctx = crate::prompt::context::im_context_with_extras(
            &origin,
            &event.sender_name,
            &online,
            local_now.as_deref(),
            hot_memory.as_deref(),
        );
        let allowed_tools = self.gate.get_allowed_tools(CallerIdentity::Im {
            role: caller_role.as_deref(),
        });
        debug!(
            connector_id = %event.connector_id,
            caller_role = ?caller_role,
            allowed_tools = ?allowed_tools,
            "IM caller ACL resolved"
        );

        let sink = ImReplySink {
            connector,
            chat_id: event.chat_id,
        };
        let cancel = CancellationToken::new();
        let request = TurnRequest {
            llm: &self.llm,
            registry: &self.registry,
            source: &source,
            user_ctx: user_ctx.as_str(),
            allowed_tools: &allowed_tools,
            input: TurnInput::Text(&stripped),
            callbacks: None,
            cancel: &cancel,
        };
        match request
            .run(
                session,
                || {
                    UnifiedExecutionContext::for_im(
                        ImCaller {
                            connectors: self.connectors.clone(),
                            origin: origin.clone(),
                            caller_name: event.sender_name.clone(),
                            caller_role: caller_role.clone(),
                            ts_adapter: self.ts_adapter.clone(),
                        },
                        self.gate.clone(),
                        self.config.clone(),
                    )
                },
                &sink,
            )
            .await
        {
            Err(TurnError::Failed(error)) => {
                error!(connector_id = %origin.connector_id, error = %error, "IM LLM error")
            }
            Err(TurnError::ReplyFailed(error)) => {
                warn!(connector_id = %origin.connector_id, error = %error, "IM reply delivery failed")
            }
            _ => {}
        }
    }
}

fn platform_activity_tag(platform: ConnectorPlatform) -> &'static str {
    match platform {
        ConnectorPlatform::Telegram => "TG",
        ConnectorPlatform::Satori => "SAT",
        ConnectorPlatform::Feishu => "LARK",
    }
}

fn format_activity_target(event: &ImInboundEvent) -> String {
    match event.chat_kind {
        ChatKind::Private => event.sender_name.clone(),
        ChatKind::Group => format!("{} @{}", event.sender_name, event.chat_id),
    }
}

/// 同步入站准入校验（fail-closed）：`allowed_chats` 与 `allowed_users` 均为空时默认拒绝；
/// 各自非空时必须命中白名单。
fn is_inbound_admitted(config: &ImConnectorConfig, event: &ImInboundEvent) -> bool {
    if config.allowed_chats.is_empty() && config.allowed_users.is_empty() {
        return false;
    }
    if !config.allowed_chats.is_empty()
        && !config
            .allowed_chats
            .iter()
            .any(|chat| chat == &event.chat_id)
    {
        return false;
    }
    if !config.allowed_users.is_empty()
        && !config
            .allowed_users
            .iter()
            .any(|user| user == &event.sender_id)
    {
        return false;
    }
    true
}

/// 回合准入前的同步预检：白名单准入、群聊触发判定、前缀剥离、非空与长度边界均在事件循环内同步完成。
fn precheck_im_turn(
    config: &ImConnectorConfig,
    llm: &LlmEngine,
    event: &ImInboundEvent,
) -> Option<String> {
    if !is_inbound_admitted(config, event) {
        debug!(
            connector_id = %event.connector_id,
            chat_id = %event.chat_id,
            sender_id = %event.sender_id,
            "IM message dropped by admission allowlist"
        );
        return None;
    }

    let raw = event.text.trim();
    if raw.is_empty() {
        return None;
    }

    let stripped_by_prefix = strip_trigger_prefix(raw, &config.trigger_prefixes);
    let triggered = match event.chat_kind {
        ChatKind::Private => true,
        ChatKind::Group => event.addressed || stripped_by_prefix.is_some(),
    };
    if !triggered {
        return None;
    }

    let final_text = stripped_by_prefix.unwrap_or(raw).trim();
    if final_text.is_empty() {
        return None;
    }

    info!(
        connector_id = %event.connector_id,
        platform = %event.platform,
        chat_kind = %event.chat_kind,
        chat_id = %event.chat_id,
        sender_id = %event.sender_id,
        user = %event.sender_name,
        message_chars = final_text.chars().count(),
        "IM message received"
    );

    if let Err(error) = llm.check_user_text_bounds(final_text) {
        warn!(
            connector_id = %event.connector_id,
            error = %error,
            "IM message dropped for exceeding size limit"
        );
        return None;
    }

    Some(final_text.to_string())
}

/// IM 回合回复落点：直接回复触发本回合的来源会话。
struct ImReplySink {
    connector: Arc<dyn ImConnector>,
    chat_id: String,
}

#[async_trait]
impl TurnSink for ImReplySink {
    async fn send(&self, text: &str) -> Result<()> {
        self.connector.send_text(&self.chat_id, text).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::im::test_support::MockConnector;
    use crate::adapter::im::ConnectorState;
    use crate::cli::UiMode;
    use crate::config::AclConfig;
    use std::time::Duration;

    fn engine() -> LlmEngine {
        LlmEngine::new(Arc::new(AppConfig::default()))
            .expect("engine builds without a network call")
    }

    fn sample_event(
        chat_kind: ChatKind,
        chat_id: &str,
        sender_id: &str,
        text: &str,
        addressed: bool,
    ) -> ImInboundEvent {
        ImInboundEvent {
            connector_id: "tg-main".to_string(),
            platform: ConnectorPlatform::Telegram,
            chat_kind,
            chat_id: chat_id.to_string(),
            sender_id: sender_id.to_string(),
            sender_name: "Alice".to_string(),
            text: text.to_string(),
            addressed,
        }
    }

    #[test]
    fn admission_is_fail_closed_and_enforces_chat_and_user_allowlists() {
        let mut cfg = ImConnectorConfig::test_telegram("tg-main");
        let ev = sample_event(ChatKind::Private, "chat-1", "user-1", "hi", true);

        // 双方均为空时 fail-closed 拒绝
        assert!(!is_inbound_admitted(&cfg, &ev));

        // 仅配置 allowed_chats 时放行该会话的任意用户
        cfg.allowed_chats = vec!["chat-1".to_string()];
        assert!(is_inbound_admitted(&cfg, &ev));
        assert!(!is_inbound_admitted(
            &cfg,
            &sample_event(ChatKind::Private, "chat-2", "user-1", "hi", true)
        ));

        // 同时配置 allowed_chats 与 allowed_users 时取交集
        cfg.allowed_users = vec!["user-2".to_string()];
        assert!(!is_inbound_admitted(&cfg, &ev));
        assert!(is_inbound_admitted(
            &cfg,
            &sample_event(ChatKind::Private, "chat-1", "user-2", "hi", true)
        ));

        // 仅配置 allowed_users 时放行该用户在任意会话中的消息
        cfg.allowed_chats.clear();
        assert!(is_inbound_admitted(
            &cfg,
            &sample_event(ChatKind::Group, "any-chat", "user-2", "!bot hi", false)
        ));
    }

    #[test]
    fn precheck_filters_untriggered_empty_and_oversized_messages_and_strips_prefix() {
        let llm = engine();
        let mut cfg = ImConnectorConfig::test_telegram("tg-main");
        cfg.allowed_chats = vec!["grp-1".to_string(), "dm-1".to_string()];
        cfg.trigger_prefixes = vec!["!bot".to_string()];

        // 群聊未命中前缀且未 addressed -> 丢弃
        assert!(precheck_im_turn(
            &cfg,
            &llm,
            &sample_event(ChatKind::Group, "grp-1", "u1", "just chatting", false)
        )
        .is_none());

        // 群聊命中前缀 -> 剥离前缀
        assert_eq!(
            precheck_im_turn(
                &cfg,
                &llm,
                &sample_event(ChatKind::Group, "grp-1", "u1", "!bot  hello", false)
            )
            .as_deref(),
            Some("hello")
        );

        // 群聊 addressed=true -> 无需前缀直接放行
        assert_eq!(
            precheck_im_turn(
                &cfg,
                &llm,
                &sample_event(ChatKind::Group, "grp-1", "u1", "hello", true)
            )
            .as_deref(),
            Some("hello")
        );

        // 仅有前缀或空白 -> 丢弃
        assert!(precheck_im_turn(
            &cfg,
            &llm,
            &sample_event(ChatKind::Group, "grp-1", "u1", "!bot   ", false)
        )
        .is_none());

        // 私聊无需前缀
        assert_eq!(
            precheck_im_turn(
                &cfg,
                &llm,
                &sample_event(ChatKind::Private, "dm-1", "u1", "direct msg", true)
            )
            .as_deref(),
            Some("direct msg")
        );

        // 超长文本在占位前丢弃
        let oversized = format!(
            "!bot {}",
            "x".repeat(crate::llm::engine::MAX_USER_TEXT_BYTES + 1)
        );
        assert!(precheck_im_turn(
            &cfg,
            &llm,
            &sample_event(ChatKind::Group, "grp-1", "u1", &oversized, false)
        )
        .is_none());
    }

    #[tokio::test]
    async fn single_connector_stream_closure_is_isolated_from_healthy_connectors() {
        let broken = Arc::new(MockConnector::new(
            "tg-broken",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let healthy = Arc::new(MockConnector::new(
            "sat-ok",
            ConnectorPlatform::Satori,
            ConnectorState::Connected,
        ));
        let registry = Arc::new(
            ConnectorRegistry::new(vec![
                (
                    ImConnectorConfig::test_telegram("tg-broken"),
                    broken.clone(),
                ),
                (ImConnectorConfig::test_satori("sat-ok"), healthy.clone()),
            ])
            .unwrap(),
        );

        let config = Arc::new(AppConfig::default());
        let gate = Arc::new(PermissionGate::new(AclConfig::default()));
        let llm = Arc::new(LlmEngine::new(config.clone()).unwrap());
        let tools = Arc::new(ToolRegistry::default());
        let router = ImRouter::new(
            config,
            registry,
            gate,
            llm,
            tools,
            None,
            Ui::new(UiMode::Plain),
        );

        let shutdown = CancellationToken::new();
        let router_task = tokio::spawn({
            let shutdown = shutdown.clone();
            async move { router.run(shutdown).await }
        });

        // 故障连接器关闭事件流：ImRouter 不应退出或影响健康连接器
        broken.close_events();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            !router_task.is_finished(),
            "closing one connector must not terminate ImRouter while healthy connectors remain"
        );

        shutdown.cancel();
        tokio::time::timeout(Duration::from_secs(2), router_task)
            .await
            .expect("ImRouter must stop promptly on shutdown")
            .unwrap();
    }
}
