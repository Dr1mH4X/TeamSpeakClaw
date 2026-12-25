use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::adapter::im::{
    read_bounded_body, redact_and_bound_error_body, redact_secret, split_text_utf16,
    AbortHandleOnDrop, ChatKind, ConnectorPlatform, ConnectorState, ImConnector, ImInboundEvent,
    CONNECTOR_SHUTDOWN_TIMEOUT, MAX_IM_HTTP_RESPONSE_BYTES,
};
use crate::adapter::lifecycle::{run_retry_loop, AttemptOutcome, ReconnectState};
use crate::adapter::reconnect::join_or_abort;
use crate::config::ImConnectorConfig;

/// Telegram Bot API `sendMessage` 单条文本上限（UTF-16 代码单元）。
const TELEGRAM_MAX_UTF16_UNITS: usize = 4096;
const DEFAULT_POLL_TIMEOUT_SECS: u64 = 25;
const POLL_HTTP_OVERHEAD: Duration = Duration::from_secs(10);
const SEND_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_API_ERROR_BODY_CHARS: usize = 300;
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

#[derive(Debug, Deserialize)]
struct TgResponse<T> {
    ok: bool,
    result: Option<T>,
    description: Option<String>,
    error_code: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
struct TgUser {
    id: i64,
    #[serde(default)]
    is_bot: bool,
    #[serde(default)]
    first_name: String,
    last_name: Option<String>,
    username: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TgChat {
    id: i64,
    #[serde(rename = "type")]
    chat_type: String,
}

#[derive(Debug, Deserialize)]
struct TgMessageEntity {
    #[serde(rename = "type")]
    entity_type: String,
    offset: usize,
    length: usize,
}

#[derive(Debug, Deserialize)]
struct TgReplyMessage {
    from: Option<TgUser>,
}

#[derive(Debug, Deserialize)]
struct TgMessage {
    from: Option<TgUser>,
    chat: TgChat,
    text: Option<String>,
    #[serde(default)]
    entities: Vec<TgMessageEntity>,
    reply_to_message: Option<Box<TgReplyMessage>>,
}

#[derive(Debug, Deserialize)]
struct TgUpdate {
    update_id: i64,
    message: Option<TgMessage>,
}

#[derive(Debug, Serialize)]
struct GetUpdatesRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<i64>,
    timeout: u64,
    allowed_updates: [&'static str; 1],
}

#[derive(Debug, Serialize)]
struct SendMessageRequest<'a> {
    chat_id: &'a str,
    text: &'a str,
}

#[derive(Clone)]
struct TelegramClient {
    connector_id: String,
    api_base_url: String,
    bot_token: String,
    http: reqwest::Client,
}

impl TelegramClient {
    fn method_url(&self, method: &str) -> String {
        format!("{}/bot{}/{}", self.api_base_url, self.bot_token, method)
    }

    async fn post_json<Req: Serialize, Resp: for<'de> Deserialize<'de>>(
        &self,
        method: &str,
        body: Option<&Req>,
        timeout: Duration,
    ) -> Result<Resp> {
        let url = self.method_url(method);
        let mut req = self.http.post(&url).timeout(timeout);
        if let Some(payload) = body {
            req = req.json(payload);
        }

        let response = req.send().await.map_err(|err| {
            anyhow!(
                "Telegram {} request failed: {}",
                method,
                redact_secret(&err.to_string(), &self.bot_token)
            )
        })?;
        let status = response.status();
        if !status.is_success() {
            let raw_body = read_bounded_body(response, MAX_ERROR_BODY_BYTES, true, &self.bot_token)
                .await
                .unwrap_or_default();
            let safe_body =
                redact_and_bound_error_body(&raw_body, &self.bot_token, MAX_API_ERROR_BODY_CHARS);
            anyhow::bail!(
                "Telegram {} HTTP {}: {}",
                method,
                status.as_u16(),
                safe_body
            );
        }

        let raw_body =
            read_bounded_body(response, MAX_IM_HTTP_RESPONSE_BYTES, false, &self.bot_token).await?;

        let envelope: TgResponse<Resp> = serde_json::from_str(&raw_body).map_err(|err| {
            anyhow!(
                "Telegram {} response JSON parse failed: {}",
                method,
                redact_secret(&err.to_string(), &self.bot_token)
            )
        })?;

        if !envelope.ok {
            let code = envelope.error_code.unwrap_or_default();
            let desc = envelope
                .description
                .as_deref()
                .map(|d| redact_and_bound_error_body(d, &self.bot_token, MAX_API_ERROR_BODY_CHARS))
                .unwrap_or_else(|| "unknown error".to_string());
            anyhow::bail!("Telegram {} API error ({}): {}", method, code, desc);
        }

        envelope
            .result
            .ok_or_else(|| anyhow!("Telegram {} returned ok=true without result", method))
    }

    async fn get_me(&self) -> Result<TgUser> {
        self.post_json::<(), TgUser>("getMe", None, SEND_HTTP_TIMEOUT)
            .await
    }

    async fn get_updates(
        &self,
        offset: Option<i64>,
        poll_timeout_secs: u64,
    ) -> Result<Vec<TgUpdate>> {
        let req = GetUpdatesRequest {
            offset,
            timeout: poll_timeout_secs,
            allowed_updates: ["message"],
        };
        let http_timeout = Duration::from_secs(poll_timeout_secs) + POLL_HTTP_OVERHEAD;
        self.post_json("getUpdates", Some(&req), http_timeout).await
    }

    async fn send_message_chunk(&self, chat_id: &str, chunk: &str) -> Result<()> {
        let req = SendMessageRequest {
            chat_id,
            text: chunk,
        };
        let _: serde_json::Value = self
            .post_json("sendMessage", Some(&req), SEND_HTTP_TIMEOUT)
            .await?;
        Ok(())
    }
}

/// 基于 `reqwest` Long Polling 的 Telegram Bot 连接器。
pub struct TelegramConnector {
    client: TelegramClient,
    event_tx: StdMutex<Option<broadcast::Sender<ImInboundEvent>>>,
    state_tx: watch::Sender<ConnectorState>,
    shutdown: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl TelegramConnector {
    pub fn start(config: &ImConnectorConfig, shutdown: CancellationToken) -> Result<Arc<Self>> {
        Self::start_with_poll_timeout(config, shutdown, DEFAULT_POLL_TIMEOUT_SECS)
    }

    fn start_with_poll_timeout(
        config: &ImConnectorConfig,
        shutdown: CancellationToken,
        poll_timeout_secs: u64,
    ) -> Result<Arc<Self>> {
        let http = reqwest::Client::builder()
            .build()
            .map_err(|err| anyhow!("Failed to initialize Telegram HTTP client: {err}"))?;
        let api_base_url = config.api_base_url.trim().trim_end_matches('/').to_string();
        let client = TelegramClient {
            connector_id: config.id.clone(),
            api_base_url,
            bot_token: config.bot_token.trim().to_string(),
            http,
        };
        let (event_tx, _) = broadcast::channel::<ImInboundEvent>(256);
        let (state_tx, _) = watch::channel(ConnectorState::Connecting);

        let loop_client = client.clone();
        let loop_events = event_tx.clone();
        let loop_state = state_tx.clone();
        let loop_shutdown = shutdown.clone();
        let task = tokio::spawn(async move {
            run_polling_loop(
                loop_client,
                loop_events,
                loop_state,
                loop_shutdown,
                poll_timeout_secs,
            )
            .await;
        });

        Ok(Arc::new(Self {
            client,
            event_tx: StdMutex::new(Some(event_tx)),
            state_tx,
            shutdown,
            task: Mutex::new(Some(task)),
        }))
    }
}

#[async_trait]
impl ImConnector for TelegramConnector {
    fn id(&self) -> &str {
        &self.client.connector_id
    }

    fn platform(&self) -> ConnectorPlatform {
        ConnectorPlatform::Telegram
    }

    fn connection_state(&self) -> watch::Receiver<ConnectorState> {
        self.state_tx.subscribe()
    }

    fn subscribe(&self) -> broadcast::Receiver<ImInboundEvent> {
        let guard = self
            .event_tx
            .lock()
            .expect("telegram event_tx lock poisoned");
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
            anyhow::bail!("Telegram chat_id must not be empty");
        }
        let chunks = split_text_utf16(text, TELEGRAM_MAX_UTF16_UNITS);
        if chunks.is_empty() {
            return Ok(());
        }
        for chunk in chunks {
            self.client.send_message_chunk(chat_id, &chunk).await?;
        }
        Ok(())
    }

    async fn shutdown(&self) {
        self.shutdown.cancel();
        self.state_tx.send_replace(ConnectorState::Down);
        self.event_tx
            .lock()
            .expect("telegram event_tx lock poisoned")
            .take();
        let handle = self.task.lock().await.take();
        if let Some(handle) = handle {
            let mut guard = AbortHandleOnDrop::new(handle);
            if let Some(task) = guard.handle_mut() {
                if let Err(err) =
                    join_or_abort(task, "Telegram connector", CONNECTOR_SHUTDOWN_TIMEOUT).await
                {
                    warn!(
                        connector_id = %self.client.connector_id,
                        error = %err,
                        "Telegram polling task failed during shutdown"
                    );
                }
            }
            guard.disarm();
        }
    }
}

impl Drop for TelegramConnector {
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

async fn run_polling_loop(
    client: TelegramClient,
    event_tx: broadcast::Sender<ImInboundEvent>,
    state_tx: watch::Sender<ConnectorState>,
    shutdown: CancellationToken,
    poll_timeout_secs: u64,
) {
    let mut retry = ReconnectState::default();
    // 预标记会话已建立：IM 连接器自愈重连无次数上限，耗尽分支不可达。
    retry.record_session_started();

    let state = Arc::new(StdMutex::new((None::<TgUser>, None::<i64>)));
    let client = Arc::new(client);

    let loop_result = run_retry_loop(
        &mut retry,
        &shutdown,
        || {
            let client = client.clone();
            let event_tx = event_tx.clone();
            let state_tx = state_tx.clone();
            let shutdown = shutdown.clone();
            let state = state.clone();
            async move {
                run_polling_attempt(
                    &client,
                    &event_tx,
                    &state_tx,
                    &shutdown,
                    &state,
                    poll_timeout_secs,
                )
                .await
            }
        },
        |attempt, delay| {
            warn!(
                connector_id = %client.connector_id,
                attempt,
                delay_secs = delay.as_secs(),
                "Telegram connector retrying after failure"
            );
        },
    )
    .await;

    if let Err(error) = loop_result {
        unreachable!("Telegram retry loop exhausted unexpectedly: {error}");
    }
    state_tx.send_replace(ConnectorState::Down);
}

async fn run_polling_attempt(
    client: &TelegramClient,
    event_tx: &broadcast::Sender<ImInboundEvent>,
    state_tx: &watch::Sender<ConnectorState>,
    shutdown: &CancellationToken,
    state: &StdMutex<(Option<TgUser>, Option<i64>)>,
    poll_timeout_secs: u64,
) -> AttemptOutcome {
    let mut session_started = false;

    let mut bot_user = state
        .lock()
        .expect("telegram state lock poisoned")
        .0
        .clone();
    if bot_user.is_none() {
        let outcome = tokio::select! {
            biased;
            _ = shutdown.cancelled() => return AttemptOutcome::Cancelled,
            res = client.get_me() => res,
        };
        match outcome {
            Ok(user) => {
                info!(
                    connector_id = %client.connector_id,
                    bot_id = user.id,
                    bot_username = user.username.as_deref().unwrap_or(""),
                    "Telegram connector connected"
                );
                state.lock().expect("telegram state lock poisoned").0 = Some(user.clone());
                bot_user = Some(user);
                state_tx.send_replace(ConnectorState::Connected);
                session_started = true;
            }
            Err(error) => {
                state_tx.send_replace(ConnectorState::Reconnecting);
                warn!(
                    connector_id = %client.connector_id,
                    error = %error,
                    "Telegram getMe failed"
                );
                return AttemptOutcome::Failed {
                    error,
                    session_started: false,
                };
            }
        }
    }

    let Some(bot_user) = bot_user else {
        unreachable!("Telegram bot identity must be initialized before polling");
    };

    loop {
        let next_offset = state.lock().expect("telegram state lock poisoned").1;
        let updates = tokio::select! {
            biased;
            _ = shutdown.cancelled() => return AttemptOutcome::Cancelled,
            res = client.get_updates(next_offset, poll_timeout_secs) => res,
        };

        match updates {
            Ok(updates) => {
                session_started = true;
                if *state_tx.borrow() != ConnectorState::Connected {
                    state_tx.send_replace(ConnectorState::Connected);
                    info!(connector_id = %client.connector_id, "Telegram connector reconnected");
                }
                for update in updates {
                    state.lock().expect("telegram state lock poisoned").1 =
                        Some(update.update_id.saturating_add(1));
                    if let Some(event) = parse_telegram_update(
                        &client.connector_id,
                        bot_user.id,
                        bot_user.username.as_deref(),
                        update,
                    ) {
                        if let Err(err) = event_tx.send(event) {
                            debug!(
                                connector_id = %client.connector_id,
                                error = %err,
                                "No subscribers for Telegram inbound event"
                            );
                        }
                    }
                }
            }
            Err(error) => {
                if shutdown.is_cancelled() {
                    return AttemptOutcome::Cancelled;
                }
                state_tx.send_replace(ConnectorState::Reconnecting);
                warn!(
                    connector_id = %client.connector_id,
                    error = %error,
                    "Telegram getUpdates failed"
                );
                return AttemptOutcome::Failed {
                    error,
                    session_started,
                };
            }
        }
    }
}

fn format_tg_sender_name(user: &TgUser) -> String {
    let first = user.first_name.trim();
    let last = user.last_name.as_deref().unwrap_or("").trim();
    match (first.is_empty(), last.is_empty()) {
        (false, false) => format!("{first} {last}"),
        (false, true) => first.to_string(),
        (true, false) => last.to_string(),
        (true, true) => user
            .username
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .map(|u| u.trim().to_string())
            .unwrap_or_else(|| user.id.to_string()),
    }
}

/// 按 UTF-16 offset/length 截取字符串切片（Telegram entities 使用 UTF-16 偏移）。
fn slice_utf16(text: &str, utf16_offset: usize, utf16_len: usize) -> Option<&str> {
    let target_end = utf16_offset.checked_add(utf16_len)?;
    let mut cur_utf16 = 0usize;
    let mut byte_start: Option<usize> = None;
    let mut byte_end: Option<usize> = None;

    for (byte_idx, ch) in text.char_indices() {
        if cur_utf16 == utf16_offset {
            byte_start = Some(byte_idx);
        }
        cur_utf16 += ch.len_utf16();
        if cur_utf16 == target_end {
            byte_end = Some(byte_idx + ch.len_utf8());
            break;
        }
        if cur_utf16 > target_end {
            return None;
        }
    }
    if utf16_len == 0 && cur_utf16 == utf16_offset {
        return Some("");
    }
    Some(&text[byte_start?..byte_end?])
}

fn is_mention_boundary(ch: char) -> bool {
    !(ch.is_ascii_alphanumeric() || ch == '_')
}

fn text_mentions_username(text: &str, username: &str) -> bool {
    let needle = format!("@{}", username.to_ascii_lowercase());
    let lower = text.to_ascii_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find(&needle) {
        let start = search_from + rel;
        let end = start + needle.len();
        let left_ok = lower[..start]
            .chars()
            .next_back()
            .is_none_or(is_mention_boundary);
        let right_ok = lower[end..].chars().next().is_none_or(is_mention_boundary);
        if left_ok && right_ok {
            return true;
        }
        search_from = end;
    }
    false
}

fn strip_leading_bot_mention(text: &str, bot_username: Option<&str>) -> String {
    let trimmed = text.trim();
    let Some(username) = bot_username.filter(|u| !u.is_empty()) else {
        return trimmed.to_string();
    };
    let expected = format!("@{}", username.to_ascii_lowercase());
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with(&expected) {
        return trimmed.to_string();
    }
    let after = &trimmed[expected.len()..];
    if after
        .chars()
        .next()
        .is_some_and(|ch| !is_mention_boundary(ch))
    {
        return trimmed.to_string();
    }
    after
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, ',' | ':' | '，' | '：'))
        .to_string()
}

fn parse_telegram_update(
    connector_id: &str,
    bot_id: i64,
    bot_username: Option<&str>,
    update: TgUpdate,
) -> Option<ImInboundEvent> {
    let message = update.message?;
    let from = message.from?;
    if from.is_bot || from.id == bot_id {
        return None;
    }
    let raw_text = message.text?;
    if raw_text.trim().is_empty() {
        return None;
    }

    let chat_kind = match message.chat.chat_type.as_str() {
        "private" => ChatKind::Private,
        "group" | "supergroup" => ChatKind::Group,
        _ => return None,
    };

    let bot_username = bot_username.map(str::trim).filter(|u| !u.is_empty());

    let replied_to_bot = message
        .reply_to_message
        .as_deref()
        .and_then(|reply| reply.from.as_ref())
        .is_some_and(|reply_user| reply_user.id == bot_id);

    let mentioned_in_entities = bot_username.is_some_and(|username| {
        let expected = format!("@{username}");
        message.entities.iter().any(|entity| {
            entity.entity_type == "mention"
                && slice_utf16(&raw_text, entity.offset, entity.length)
                    .is_some_and(|token| token.eq_ignore_ascii_case(&expected))
        })
    });
    let mentioned_in_text =
        bot_username.is_some_and(|username| text_mentions_username(&raw_text, username));

    let addressed = chat_kind == ChatKind::Private
        || replied_to_bot
        || mentioned_in_entities
        || mentioned_in_text;
    let cleaned_text =
        if chat_kind == ChatKind::Group && (mentioned_in_entities || mentioned_in_text) {
            strip_leading_bot_mention(&raw_text, bot_username)
        } else {
            raw_text.trim().to_string()
        };
    if cleaned_text.is_empty() {
        return None;
    }

    Some(ImInboundEvent {
        connector_id: connector_id.to_string(),
        platform: ConnectorPlatform::Telegram,
        chat_kind,
        chat_id: message.chat.id.to_string(),
        sender_id: from.id.to_string(),
        sender_name: format_tg_sender_name(&from),
        text: cleaned_text,
        addressed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_private_group_mention_reply_and_ignores_bots_or_empty_mention() {
        // 1. 私聊直接 addressed=true
        let dm: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 10,
            "message": {
                "from": { "id": 1001, "is_bot": false, "first_name": "Alice", "last_name": "Chen" },
                "chat": { "id": 1001, "type": "private" },
                "text": "hello"
            }
        }))
        .unwrap();
        let ev = parse_telegram_update("tg-main", 999, Some("tsclaw_bot"), dm).unwrap();
        assert_eq!(ev.chat_kind, ChatKind::Private);
        assert_eq!(ev.chat_id, "1001");
        assert_eq!(ev.sender_id, "1001");
        assert_eq!(ev.sender_name, "Alice Chen");
        assert_eq!(ev.text, "hello");
        assert!(ev.addressed);

        // 2. 群聊 @bot 命中 UTF-16 entity 并剥离前导 @mention
        let group_mention: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 11,
            "message": {
                "from": { "id": 2002, "is_bot": false, "first_name": "Bob" },
                "chat": { "id": -100999, "type": "supergroup" },
                "text": "@TSClaw_Bot, play music",
                "entities": [{ "type": "mention", "offset": 0, "length": 11 }]
            }
        }))
        .unwrap();
        let ev = parse_telegram_update("tg-main", 999, Some("tsclaw_bot"), group_mention).unwrap();
        assert_eq!(ev.chat_kind, ChatKind::Group);
        assert_eq!(ev.chat_id, "-100999");
        assert_eq!(ev.text, "play music");
        assert!(ev.addressed);

        // 3. 仅 @bot 无正文时直接过滤，不发出空文本事件
        let bare_mention: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 110,
            "message": {
                "from": { "id": 2002, "is_bot": false, "first_name": "Bob" },
                "chat": { "id": -100999, "type": "group" },
                "text": "@tsclaw_bot   ",
                "entities": [{ "type": "mention", "offset": 0, "length": 11 }]
            }
        }))
        .unwrap();
        assert!(parse_telegram_update("tg-main", 999, Some("tsclaw_bot"), bare_mention).is_none());

        // 4. 空 bot_username 不会把孤立 '@' 误判为 addressed
        let empty_username: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 111,
            "message": {
                "from": { "id": 2002, "is_bot": false, "first_name": "Bob" },
                "chat": { "id": -100999, "type": "group" },
                "text": "meet @ noon"
            }
        }))
        .unwrap();
        let ev = parse_telegram_update("tg-main", 999, Some(""), empty_username).unwrap();
        assert!(!ev.addressed);

        // 5. 含 emoji 的 UTF-16 偏移 mention（😀 占 2 个 UTF-16 单元）
        let emoji_mention: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 12,
            "message": {
                "from": { "id": 2002, "is_bot": false, "first_name": "Bob" },
                "chat": { "id": -100999, "type": "group" },
                "text": "😀 @tsclaw_bot hi",
                "entities": [{ "type": "mention", "offset": 3, "length": 11 }]
            }
        }))
        .unwrap();
        let ev = parse_telegram_update("tg-main", 999, Some("tsclaw_bot"), emoji_mention).unwrap();
        assert!(ev.addressed);

        // 6. 回复机器人消息视为 addressed=true
        let reply: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 13,
            "message": {
                "from": { "id": 2002, "is_bot": false, "first_name": "Bob" },
                "chat": { "id": -100999, "type": "group" },
                "text": "follow up",
                "reply_to_message": {
                    "from": { "id": 999, "is_bot": true, "first_name": "Bot" }
                }
            }
        }))
        .unwrap();
        let ev = parse_telegram_update("tg-main", 999, Some("tsclaw_bot"), reply).unwrap();
        assert!(ev.addressed);

        // 7. 群聊未 @bot 且非回复 -> addressed=false；相似前缀 @tsclaw_bot2 不误判
        let unaddressed: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 14,
            "message": {
                "from": { "id": 2002, "is_bot": false, "first_name": "Bob" },
                "chat": { "id": -100999, "type": "group" },
                "text": "@tsclaw_bot2 hello"
            }
        }))
        .unwrap();
        let ev = parse_telegram_update("tg-main", 999, Some("tsclaw_bot"), unaddressed).unwrap();
        assert!(!ev.addressed);

        // 8. 忽略机器人自身或其他 bot 消息
        let from_bot: TgUpdate = serde_json::from_value(serde_json::json!({
            "update_id": 15,
            "message": {
                "from": { "id": 999, "is_bot": true, "first_name": "Bot" },
                "chat": { "id": -100999, "type": "group" },
                "text": "echo"
            }
        }))
        .unwrap();
        assert!(parse_telegram_update("tg-main", 999, Some("tsclaw_bot"), from_bot).is_none());
    }

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> (String, String) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let mut header_end = None;
        let mut content_length = 0usize;
        loop {
            let n = stream.read(&mut tmp).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if header_end.is_none() {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&buf[..pos]);
                    for line in headers.lines() {
                        if let Some((name, val)) = line.split_once(':') {
                            if name.eq_ignore_ascii_case("content-length") {
                                content_length = val.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                }
            }
            if let Some(end) = header_end {
                if buf.len() >= end + content_length {
                    break;
                }
            }
        }
        let end = header_end.unwrap_or(buf.len());
        let header_str = String::from_utf8_lossy(&buf[..end]).to_string();
        let body_str = String::from_utf8_lossy(&buf[end..]).to_string();
        (header_str, body_str)
    }

    #[tokio::test]
    async fn polling_connector_receives_updates_sends_chunks_and_redacts_token_on_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let poll_count = Arc::new(AtomicUsize::new(0));
        let sent_bodies: Arc<std::sync::Mutex<Vec<serde_json::Value>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));

        let server_polls = poll_count.clone();
        let server_sent = sent_bodies.clone();
        let server_shutdown = CancellationToken::new();
        let server_cancel = server_shutdown.clone();

        let server = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    _ = server_cancel.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut stream, _)) = accepted else {
                    break;
                };
                let (headers, body) = read_http_request(&mut stream).await;
                let first_line = headers.lines().next().unwrap_or("");
                let resp_json = if first_line.contains("/getMe ") {
                    r#"{"ok":true,"result":{"id":777,"is_bot":true,"first_name":"TSClaw","username":"tsclaw_bot"}}"#
                        .to_string()
                } else if first_line.contains("/getUpdates ") {
                    let count = server_polls.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        r#"{"ok":true,"result":[{"update_id":100,"message":{"from":{"id":42,"is_bot":false,"first_name":"Alice"},"chat":{"id":42,"type":"private"},"text":"ping"}}]}"#.to_string()
                    } else {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        r#"{"ok":true,"result":[]}"#.to_string()
                    }
                } else if first_line.contains("/sendMessage ") {
                    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
                    server_sent.lock().unwrap().push(parsed);
                    r#"{"ok":true,"result":{"message_id":1}}"#.to_string()
                } else {
                    r#"{"ok":false,"error_code":404,"description":"not found"}"#.to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_json.len(),
                    resp_json
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });

        let secret_token = "987654:SUPER-SECRET-TOKEN";
        let mut cfg = ImConnectorConfig::test_telegram("tg-test");
        cfg.enabled = true;
        cfg.bot_token = secret_token.to_string();
        cfg.api_base_url = format!("http://{addr}");

        let shutdown = CancellationToken::new();
        let connector =
            TelegramConnector::start_with_poll_timeout(&cfg, shutdown.clone(), 1).unwrap();
        let mut rx = connector.subscribe();
        let mut state_rx = connector.connection_state();

        let event = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("must receive update")
            .unwrap();
        assert_eq!(event.connector_id, "tg-test");
        assert_eq!(event.platform, ConnectorPlatform::Telegram);
        assert_eq!(event.chat_id, "42");
        assert_eq!(event.sender_id, "42");
        assert_eq!(event.text, "ping");
        assert!(event.addressed);

        if *state_rx.borrow() != ConnectorState::Connected {
            tokio::time::timeout(Duration::from_secs(2), state_rx.changed())
                .await
                .unwrap()
                .unwrap();
        }
        assert_eq!(*state_rx.borrow(), ConnectorState::Connected);

        let long_text = "a".repeat(TELEGRAM_MAX_UTF16_UNITS + 10);
        connector.send_text("42", &long_text).await.unwrap();
        let recorded = sent_bodies.lock().unwrap().clone();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0]["chat_id"], "42");
        assert_eq!(recorded[1]["chat_id"], "42");

        connector.shutdown().await;
        assert_eq!(*connector.connection_state().borrow(), ConnectorState::Down);

        server_shutdown.cancel();
        let _ = server.await;
        let err = connector.send_text("42", "after-stop").await.unwrap_err();
        assert!(
            !err.to_string().contains(secret_token),
            "error must not leak bot_token: {err}"
        );
    }

    #[tokio::test]
    async fn polling_attempt_reports_reconnecting_resets_backoff_and_recovers_with_offset() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let poll_attempts = Arc::new(AtomicUsize::new(0));
        let seen_offsets: Arc<StdMutex<Vec<Option<i64>>>> = Arc::new(StdMutex::new(Vec::new()));
        let server_attempts = poll_attempts.clone();
        let server_offsets = seen_offsets.clone();
        let server_cancel = CancellationToken::new();
        let cancel_clone = server_cancel.clone();

        let server = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    _ = cancel_clone.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut stream, _)) = accepted else {
                    break;
                };
                let (headers, body) = read_http_request(&mut stream).await;
                let first_line = headers.lines().next().unwrap_or("");
                let (status, resp_json) = if first_line.contains("/getMe ") {
                    (
                        "200 OK",
                        r#"{"ok":true,"result":{"id":777,"is_bot":true,"first_name":"TSClaw","username":"tsclaw_bot"}}"#,
                    )
                } else if first_line.contains("/getUpdates ") {
                    let req: serde_json::Value = serde_json::from_str(&body).unwrap();
                    server_offsets
                        .lock()
                        .unwrap()
                        .push(req.get("offset").and_then(serde_json::Value::as_i64));
                    let n = server_attempts.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        (
                            "200 OK",
                            r#"{"ok":true,"result":[{"update_id":200,"message":{"from":{"id":42,"is_bot":false,"first_name":"Alice"},"chat":{"id":42,"type":"private"},"text":"first"}}]}"#,
                        )
                    } else if n == 1 {
                        ("502 Bad Gateway", "upstream gateway error")
                    } else if n == 2 {
                        (
                            "200 OK",
                            r#"{"ok":true,"result":[{"update_id":201,"message":{"from":{"id":42,"is_bot":false,"first_name":"Alice"},"chat":{"id":42,"type":"private"},"text":"recovered"}}]}"#,
                        )
                    } else {
                        ("502 Bad Gateway", "stop second attempt")
                    }
                } else {
                    ("404 Not Found", "")
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_json}",
                    resp_json.len(),
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });

        let client = TelegramClient {
            connector_id: "tg-retry".to_string(),
            api_base_url: format!("http://{addr}"),
            bot_token: "123:retry-tok".to_string(),
            http: reqwest::Client::new(),
        };
        let (event_tx, mut rx) = broadcast::channel(16);
        let (state_tx, state_rx) = watch::channel(ConnectorState::Connecting);
        let shutdown = CancellationToken::new();
        let state = StdMutex::new((None::<TgUser>, None::<i64>));

        // 第 1 轮尝试：getMe + 收到 update_id=200 后遇到 502，应切入 Reconnecting 并标记 session_started=true
        let first_outcome =
            run_polling_attempt(&client, &event_tx, &state_tx, &shutdown, &state, 1).await;
        assert!(matches!(
            first_outcome,
            AttemptOutcome::Failed {
                session_started: true,
                ..
            }
        ));
        assert_eq!(*state_rx.borrow(), ConnectorState::Reconnecting);
        assert_eq!(rx.recv().await.unwrap().text, "first");

        // 第 2 轮尝试：携带 offset=201 恢复 Connected 并收到 update_id=201
        let second_outcome =
            run_polling_attempt(&client, &event_tx, &state_tx, &shutdown, &state, 1).await;
        assert!(matches!(
            second_outcome,
            AttemptOutcome::Failed {
                session_started: true,
                ..
            }
        ));
        assert_eq!(rx.recv().await.unwrap().text, "recovered");
        assert_eq!(
            *seen_offsets.lock().unwrap(),
            vec![None, Some(201), Some(201), Some(202)]
        );

        server_cancel.cancel();
        let _ = server.await;
    }

    #[tokio::test]
    async fn telegram_shutdown_closes_subscriber_event_channel() {
        let mut cfg = ImConnectorConfig::test_telegram("tg-close");
        cfg.enabled = true;
        cfg.bot_token = "123:tok".to_string();
        cfg.api_base_url = "http://127.0.0.1:1".to_string();

        let connector =
            TelegramConnector::start_with_poll_timeout(&cfg, CancellationToken::new(), 1).unwrap();
        let mut rx = connector.subscribe();

        connector.shutdown().await;
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .expect("subscriber must observe closure promptly"),
            Err(broadcast::error::RecvError::Closed)
        ));
    }
}
