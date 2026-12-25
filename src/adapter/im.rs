pub mod satori;
pub mod telegram;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use futures_util::future::join_all;
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::adapter::reconnect::wait_with_timeout;
pub use crate::config::{ChatKind, ConnectorPlatform, ImConnectorConfig};
use crate::llm::context::SessionSource;

pub(crate) const CONNECTOR_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
/// 注册表外层停机看门狗必须宽于单个连接器的内部 `join_or_abort` 超时，
/// 否则外层超时会抢先取消 `shutdown()` future，导致内层无法执行 `handle.abort()`。
const REGISTRY_SHUTDOWN_GUARD_TIMEOUT: Duration = Duration::from_secs(6);
/// 上游 IM HTTP 响应体最大读取字节数（保护内存免受异常网关或反代超大响应体拖垮）。
pub(crate) const MAX_IM_HTTP_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// 停机护栏：若 `shutdown()` 在等待后台任务退出期间被外部提前取消或丢弃，
/// 确保在 `Drop` 时强制 `abort()` 后台任务，避免泄漏悬空任务。
pub(crate) struct AbortHandleOnDrop(Option<tokio::task::JoinHandle<()>>);

impl AbortHandleOnDrop {
    pub(crate) fn new(handle: tokio::task::JoinHandle<()>) -> Self {
        Self(Some(handle))
    }

    pub(crate) fn handle_mut(&mut self) -> Option<&mut tokio::task::JoinHandle<()>> {
        self.0.as_mut()
    }

    pub(crate) fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for AbortHandleOnDrop {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

/// 单个 IM 连接器的实时连接状态，供 UI 聚合展示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorState {
    Connecting,
    Connected,
    Reconnecting,
    Down,
}

/// 跨平台归一化的 IM 入站文本事件。所有平台 ID 统一采用字符串。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImInboundEvent {
    pub connector_id: String,
    pub platform: ConnectorPlatform,
    pub chat_kind: ChatKind,
    pub chat_id: String,
    pub sender_id: String,
    pub sender_name: String,
    pub text: String,
    /// 私聊或显式 @bot / 回复机器人消息
    pub addressed: bool,
}

impl ImInboundEvent {
    /// 返回该事件对应的跨平台规范会话来源键。
    pub fn session_source(&self) -> SessionSource {
        SessionSource::Connector {
            connector_id: self.connector_id.clone(),
            chat_kind: self.chat_kind,
            chat_id: self.chat_id.clone(),
        }
    }
}

/// 外部 IM 连接器最小收发契约。
#[async_trait]
pub trait ImConnector: Send + Sync {
    fn id(&self) -> &str;
    fn platform(&self) -> ConnectorPlatform;
    fn connection_state(&self) -> watch::Receiver<ConnectorState>;
    fn subscribe(&self) -> broadcast::Receiver<ImInboundEvent>;
    async fn send_text(&self, chat_id: &str, text: &str) -> Result<()>;
    async fn shutdown(&self);
}

/// 已注册的连接器实例及其准入/权限策略配置。
#[derive(Clone)]
pub struct ConnectorEntry {
    pub config: ImConnectorConfig,
    pub connector: Arc<dyn ImConnector>,
}

/// 持有所有已启用的 IM 连接器，提供按 `connector_id` 路由的受控出站与生命周期收尾。
pub struct ConnectorRegistry {
    entries: Vec<ConnectorEntry>,
    index_by_id: BTreeMap<String, usize>,
    /// 初始化阶段失败的连接器数量（用于 UI 准确汇总降级状态，不影响其他健康连接器运行）。
    init_failed_count: usize,
}

impl ConnectorRegistry {
    #[cfg(test)]
    pub fn new(entries: Vec<(ImConnectorConfig, Arc<dyn ImConnector>)>) -> Result<Self> {
        Self::new_with_failed_count(entries, 0)
    }

    fn new_with_failed_count(
        entries: Vec<(ImConnectorConfig, Arc<dyn ImConnector>)>,
        init_failed_count: usize,
    ) -> Result<Self> {
        let mut stored = Vec::with_capacity(entries.len());
        let mut index_by_id = BTreeMap::new();
        for (config, connector) in entries {
            if config.id != connector.id() {
                anyhow::bail!(
                    "connector config id '{}' does not match connector instance id '{}'",
                    config.id,
                    connector.id()
                );
            }
            if index_by_id.contains_key(&config.id) {
                anyhow::bail!("duplicate connector id '{}' in registry", config.id);
            }
            let idx = stored.len();
            index_by_id.insert(config.id.clone(), idx);
            stored.push(ConnectorEntry { config, connector });
        }
        Ok(Self {
            entries: stored,
            index_by_id,
            init_failed_count,
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn entries(&self) -> &[ConnectorEntry] {
        &self.entries
    }

    /// 同步预订阅全部已启动连接器的事件流，消除连接器启动后与路由消费前之间的启动窗口丢消息竞态。
    pub fn subscribe_all(&self) -> Vec<(ConnectorEntry, broadcast::Receiver<ImInboundEvent>)> {
        self.entries
            .iter()
            .cloned()
            .map(|entry| {
                let rx = entry.connector.subscribe();
                (entry, rx)
            })
            .collect()
    }

    /// 采集所有已启用连接器的当前状态快照（包含初始化失败的实例，计为 `ConnectorState::Down`）。
    pub fn snapshot_states(&self) -> Vec<ConnectorState> {
        let mut states = Vec::with_capacity(self.entries.len() + self.init_failed_count);
        for entry in &self.entries {
            states.push(*entry.connector.connection_state().borrow());
        }
        for _ in 0..self.init_failed_count {
            states.push(ConnectorState::Down);
        }
        states
    }

    /// 受控工具出站入口（fail-closed）：强制要求连接器存在、`writable == true` 且目标 `chat_id`
    /// 命中非空的 `allowed_chats` 白名单，避免提示词注入导致向未授权群或会话外发消息。
    pub async fn send_outbound(
        &self,
        connector_id: &str,
        chat_id: &str,
        text: &str,
    ) -> Result<ConnectorPlatform> {
        let connector_id = connector_id.trim();
        let chat_id = chat_id.trim();
        if connector_id.is_empty() {
            anyhow::bail!("connector must not be empty");
        }
        if chat_id.is_empty() {
            anyhow::bail!("chat_id must not be empty");
        }
        if text.trim().is_empty() {
            anyhow::bail!("message text must not be empty");
        }

        let Some(&idx) = self.index_by_id.get(connector_id) else {
            anyhow::bail!(
                "IM connector '{}' is not registered or enabled",
                connector_id
            );
        };
        let entry = &self.entries[idx];
        if !entry.config.writable {
            anyhow::bail!(
                "IM connector '{}' is not writable (writable = false)",
                connector_id
            );
        }
        if entry.config.allowed_chats.is_empty()
            || !entry
                .config
                .allowed_chats
                .iter()
                .any(|allowed| allowed == chat_id)
        {
            anyhow::bail!(
                "chat_id '{}' is not allowed for outbound sending on IM connector '{}'",
                chat_id,
                connector_id
            );
        }

        entry.connector.send_text(chat_id, text).await?;
        Ok(entry.connector.platform())
    }

    /// 并发关闭全部连接器，避免单连接器停机卡顿放大为串行 `N * timeout`。
    pub async fn shutdown_all(&self) {
        let shutdowns = self.entries.iter().map(|entry| async move {
            if wait_with_timeout(entry.connector.shutdown(), REGISTRY_SHUTDOWN_GUARD_TIMEOUT)
                .await
                .is_none()
            {
                warn!(
                    connector_id = %entry.config.id,
                    timeout_secs = REGISTRY_SHUTDOWN_GUARD_TIMEOUT.as_secs(),
                    "Timed out while shutting down IM connector"
                );
            }
        });
        join_all(shutdowns).await;
    }
}

/// 按配置非阻塞启动所有启用的 IM 连接器，并实施实例级故障隔离：
/// 单个连接器初始化失败仅记录错误并记入降级状态，不影响同批其余健康连接器或 TeamSpeak 主会话。
pub fn start_connectors(
    configs: &[ImConnectorConfig],
    shutdown: CancellationToken,
) -> Option<Arc<ConnectorRegistry>> {
    let enabled: Vec<&ImConnectorConfig> = configs.iter().filter(|cfg| cfg.enabled).collect();
    if enabled.is_empty() {
        return None;
    }

    let mut entries: Vec<(ImConnectorConfig, Arc<dyn ImConnector>)> =
        Vec::with_capacity(enabled.len());
    let mut init_failed_count = 0usize;

    for cfg in enabled {
        let started: Result<Arc<dyn ImConnector>> = match cfg.platform {
            ConnectorPlatform::Telegram => {
                telegram::TelegramConnector::start(cfg, shutdown.child_token())
                    .map(|c| c as Arc<dyn ImConnector>)
            }
            ConnectorPlatform::Satori => {
                satori::SatoriConnector::start(cfg, shutdown.child_token())
                    .map(|c| c as Arc<dyn ImConnector>)
            }
            ConnectorPlatform::Feishu => Err(anyhow!(
                "IM connector '{}' uses platform 'feishu' which is not yet supported",
                cfg.id
            )),
        };

        match started {
            Ok(connector) => {
                info!(
                    connector_id = %cfg.id,
                    platform = %cfg.platform,
                    writable = cfg.writable,
                    "IM connector started"
                );
                entries.push((cfg.clone(), connector));
            }
            Err(error) => {
                error!(
                    connector_id = %cfg.id,
                    platform = %cfg.platform,
                    error = %error,
                    "IM connector failed to initialize; isolating failure from other connectors and TeamSpeak"
                );
                init_failed_count += 1;
            }
        }
    }

    match ConnectorRegistry::new_with_failed_count(entries, init_failed_count) {
        Ok(registry) => Some(Arc::new(registry)),
        Err(error) => {
            error!(error = %error, "Failed to assemble IM connector registry");
            None
        }
    }
}

/// 流式读取上游 HTTP 响应体并施加上限保护，超限时按 `truncate` 决定报错或截断返回。
pub(crate) async fn read_bounded_body(
    mut response: reqwest::Response,
    max_bytes: usize,
    truncate: bool,
    secret: &str,
) -> Result<String> {
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        anyhow!(
            "HTTP body read failed: {}",
            redact_secret(&err.to_string(), secret)
        )
    })? {
        let remaining = max_bytes.saturating_sub(buf.len());
        if chunk.len() > remaining {
            if truncate {
                buf.extend_from_slice(&chunk[..remaining]);
                break;
            }
            anyhow::bail!("HTTP response body exceeded {} bytes limit", max_bytes);
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 按 UTF-16 代码单元上限安全切分文本（兼容 Telegram 4096 UTF-16 限制与多字节 emoji）。
/// 优先在后半段的换行或空白处断开，并过滤纯空白分片以避免上游拒发空消息。
pub(crate) fn split_text_utf16(text: &str, max_utf16_units: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let limit = max_utf16_units.max(2);
    if text.encode_utf16().count() <= limit {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut start = 0usize;
    let total_len = text.len();

    while start < total_len {
        let slice = &text[start..];
        let mut units = 0usize;
        let mut split_at = slice.len();
        let mut last_newline: Option<(usize, usize)> = None;
        let mut last_whitespace: Option<(usize, usize)> = None;
        let prefer_after = limit / 2;

        for (idx, ch) in slice.char_indices() {
            let ch_units = ch.len_utf16();
            if units + ch_units > limit {
                if idx > 0 && ch == '\n' {
                    last_newline = Some((idx, ch.len_utf8()));
                } else if idx > 0 && ch.is_whitespace() {
                    last_whitespace = Some((idx, ch.len_utf8()));
                }
                split_at = if idx == 0 { ch.len_utf8() } else { idx };
                break;
            }
            units += ch_units;
            if units >= prefer_after {
                if ch == '\n' {
                    last_newline = Some((idx, ch.len_utf8()));
                } else if ch.is_whitespace() {
                    last_whitespace = Some((idx, ch.len_utf8()));
                }
            }
        }

        if split_at == slice.len() {
            if !slice.trim().is_empty() {
                chunks.push(slice.to_string());
            }
            break;
        }

        if let Some((break_idx, sep_len)) = last_newline.or(last_whitespace) {
            if break_idx > 0 {
                let piece = &slice[..break_idx];
                if !piece.trim().is_empty() {
                    chunks.push(piece.to_string());
                }
                start += break_idx + sep_len;
                continue;
            }
        }

        let piece = &slice[..split_at];
        if !piece.trim().is_empty() {
            chunks.push(piece.to_string());
        }
        start += split_at;
    }

    chunks
}

/// 从错误文案中抹除敏感凭据（例如 Telegram URL 中的 bot token 或 Satori Bearer token）。
pub(crate) fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    text.replace(secret, "[REDACTED]")
}

/// 先脱敏再按字符上限截断上游 HTTP 错误体，防止敏感凭据跨截断边界时残留明文前缀。
pub(crate) fn redact_and_bound_error_body(body: &str, secret: &str, max_chars: usize) -> String {
    let redacted = redact_secret(body, secret);
    bound_error_body(&redacted, max_chars)
}

/// 有界截断上游 HTTP 错误体，防止日志与工具错误被超大响应撑爆。
fn bound_error_body(body: &str, max_chars: usize) -> String {
    let trimmed = body.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let prefix: String = trimmed.chars().take(max_chars).collect();
    format!("{prefix}…")
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::sync::Mutex;

    pub(crate) struct MockConnector {
        id: String,
        platform: ConnectorPlatform,
        state_tx: watch::Sender<ConnectorState>,
        event_tx: Mutex<Option<broadcast::Sender<ImInboundEvent>>>,
        sent: Mutex<Vec<(String, String)>>,
    }

    impl MockConnector {
        pub(crate) fn new(id: &str, platform: ConnectorPlatform, state: ConnectorState) -> Self {
            let (state_tx, _) = watch::channel(state);
            let (event_tx, _) = broadcast::channel(32);
            Self {
                id: id.to_string(),
                platform,
                state_tx,
                event_tx: Mutex::new(Some(event_tx)),
                sent: Mutex::new(Vec::new()),
            }
        }

        pub(crate) fn sent_messages(&self) -> Vec<(String, String)> {
            self.sent.lock().unwrap().clone()
        }

        pub(crate) fn close_events(&self) {
            self.state_tx.send_replace(ConnectorState::Down);
            let _ = self.event_tx.lock().unwrap().take();
        }
    }

    #[async_trait]
    impl ImConnector for MockConnector {
        fn id(&self) -> &str {
            &self.id
        }

        fn platform(&self) -> ConnectorPlatform {
            self.platform
        }

        fn connection_state(&self) -> watch::Receiver<ConnectorState> {
            self.state_tx.subscribe()
        }

        fn subscribe(&self) -> broadcast::Receiver<ImInboundEvent> {
            match self.event_tx.lock().unwrap().as_ref() {
                Some(tx) => tx.subscribe(),
                None => {
                    let (tx, rx) = broadcast::channel(1);
                    drop(tx);
                    rx
                }
            }
        }

        async fn send_text(&self, chat_id: &str, text: &str) -> Result<()> {
            self.sent
                .lock()
                .unwrap()
                .push((chat_id.to_string(), text.to_string()));
            Ok(())
        }

        async fn shutdown(&self) {
            self.close_events();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::MockConnector;
    use super::*;

    #[tokio::test]
    async fn registry_enforces_fail_closed_writable_and_allowed_chats() {
        let ro_mock = Arc::new(MockConnector::new(
            "tg-ro",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let mut ro_cfg = ImConnectorConfig::test_telegram("tg-ro");
        ro_cfg.writable = false;
        ro_cfg.allowed_chats = vec!["-1001".to_string()];

        let rw_empty_mock = Arc::new(MockConnector::new(
            "tg-empty",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let mut rw_empty_cfg = ImConnectorConfig::test_telegram("tg-empty");
        rw_empty_cfg.writable = true;
        rw_empty_cfg.allowed_chats = vec![];

        let rw_mock = Arc::new(MockConnector::new(
            "sat-rw",
            ConnectorPlatform::Satori,
            ConnectorState::Connected,
        ));
        let mut rw_cfg = ImConnectorConfig::test_satori("sat-rw");
        rw_cfg.writable = true;
        rw_cfg.allowed_chats = vec!["group-a".to_string()];

        let registry = ConnectorRegistry::new(vec![
            (ro_cfg, ro_mock.clone()),
            (rw_empty_cfg, rw_empty_mock.clone()),
            (rw_cfg, rw_mock.clone()),
        ])
        .unwrap();

        // 1. writable = false 必须拒绝，即便 chat_id 在白名单中
        let err = registry
            .send_outbound("tg-ro", "-1001", "hello")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not writable"));
        assert!(ro_mock.sent_messages().is_empty());

        // 2. writable = true 但 allowed_chats 为空必须 fail-closed 拒绝
        let err = registry
            .send_outbound("tg-empty", "-1001", "hello")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        assert!(rw_empty_mock.sent_messages().is_empty());

        // 3. chat_id 不在白名单内必须拒绝
        let err = registry
            .send_outbound("sat-rw", "group-evil", "exfil")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not allowed"));
        assert!(rw_mock.sent_messages().is_empty());

        // 4. 未知连接器必须拒绝
        let err = registry
            .send_outbound("unknown", "group-a", "hello")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not registered"));

        // 5. writable = true 且 chat_id 命中白名单时放行
        let platform = registry
            .send_outbound("sat-rw", "group-a", "hello")
            .await
            .unwrap();
        assert_eq!(platform, ConnectorPlatform::Satori);
        assert_eq!(
            rw_mock.sent_messages(),
            vec![("group-a".to_string(), "hello".to_string())]
        );
    }

    #[tokio::test]
    async fn start_connectors_isolates_single_connector_init_failure() {
        let mut ok_tg = ImConnectorConfig::test_telegram("tg-ok");
        ok_tg.enabled = true;
        ok_tg.bot_token = "123:tok".to_string();
        ok_tg.api_base_url = "http://127.0.0.1:1".to_string();

        let mut bad_satori = ImConnectorConfig::test_satori("sat-bad");
        bad_satori.enabled = true;
        bad_satori.endpoint = "not-a-url".to_string();
        bad_satori.token = "tok".to_string();

        let shutdown = CancellationToken::new();
        let registry = start_connectors(&[ok_tg, bad_satori], shutdown.clone())
            .expect("healthy connector must still start when a sibling fails initialization");

        assert_eq!(registry.len(), 1);
        assert_eq!(registry.entries()[0].config.id, "tg-ok");
        // 状态快照包含失败实例的 Down，使 UI 正确反映降级而非全部消失
        let states = registry.snapshot_states();
        assert_eq!(states.len(), 2);
        assert_eq!(states[1], ConnectorState::Down);

        registry.shutdown_all().await;
    }

    #[test]
    fn split_text_utf16_respects_surrogate_pairs_prefers_newlines_and_skips_blank_chunks() {
        // 每个 😀 占 2 个 UTF-16 代码单元
        let emojis = "😀😀😀😀😀";
        let chunks = split_text_utf16(emojis, 4);
        assert_eq!(chunks, vec!["😀😀", "😀😀", "😀"]);
        assert!(chunks.iter().all(|c| c.encode_utf16().count() <= 4));

        let multi_line = "line1\nline2\nline3";
        let chunks = split_text_utf16(multi_line, 11);
        assert_eq!(chunks, vec!["line1\nline2", "line3"]);

        // 边界后只剩空白时不产生会触发 Telegram 400 的纯空白分片
        let trailing_ws = format!("{}\n    ", "a".repeat(10));
        let chunks = split_text_utf16(&trailing_ws, 10);
        assert_eq!(chunks, vec!["a".repeat(10)]);

        assert!(split_text_utf16("", 10).is_empty());
        assert!(split_text_utf16("   \n\t  ", 10).is_empty());
    }

    #[test]
    fn redact_secret_removes_all_occurrences() {
        let secret = "123456:ABCDEF-secret";
        let raw = format!(
            "error sending request for url (https://api.telegram.org/bot{secret}/getUpdates)"
        );
        let cleaned = redact_secret(&raw, secret);
        assert!(!cleaned.contains(secret));
        assert!(cleaned.contains("[REDACTED]"));
    }

    #[test]
    fn redact_and_bound_error_body_never_leaks_partial_secret_at_truncation_boundary() {
        let secret = "123456:SUPER-SECRET-TOKEN";
        // 让密文恰好横跨 300 字符截断边界
        let prefix = "x".repeat(295);
        let raw = format!("{prefix}{secret}/sendMessage");
        let safe = redact_and_bound_error_body(&raw, secret, 300);
        assert!(
            !safe.contains("123456"),
            "partial secret prefix leaked across truncation boundary: {safe}"
        );
        assert!(safe.chars().count() <= 301);
    }

    #[tokio::test]
    async fn abort_handle_on_drop_aborts_pending_task() {
        let handle = tokio::spawn(std::future::pending::<()>());
        let abort_check = handle.abort_handle();
        let guard = AbortHandleOnDrop::new(handle);
        drop(guard);
        tokio::task::yield_now().await;
        assert!(abort_check.is_finished());
    }
}
