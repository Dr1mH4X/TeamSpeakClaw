use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde_json::json;
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::config::{config_dir, AppConfig};
use crate::permission::{PermissionGate, TsGroupCatalog};

/// 身份升级最大安全等级
const IDENTITY_MAX_LEVEL: i32 = 29;
/// 每次重试提升的等级步长
const IDENTITY_UPGRADE_STEP: i32 = 5;
/// 判定"服务端要求更高身份等级"前允许的连续握手超时次数
const HANDSHAKE_TIMEOUTS_BEFORE_IDENTITY_UPGRADE: u32 = 3;
/// 握手超时后重连前的等待时间
const HANDSHAKE_RETRY_DELAY: Duration = Duration::from_secs(1);
/// 握手完成后等待欢迎流（channellistfinished）的最长时间
const VIEW_READY_TIMEOUT: Duration = Duration::from_secs(10);

fn next_identity_level(current_level: i32) -> Option<i32> {
    (current_level < IDENTITY_MAX_LEVEL)
        .then(|| (current_level + IDENTITY_UPGRADE_STEP).min(IDENTITY_MAX_LEVEL))
}

/// 握手超时后是否按"身份等级不足"处理。
///
/// 服务端要求的身份等级高于本地密钥时表现为握手超时，但网络抖动、服务端丢包
/// 也是同样的表现。挖矿升级代价高且会写回 identity 文件，所以只有连续超时才升级。
fn should_upgrade_identity(consecutive_handshake_timeouts: u32) -> bool {
    consecutive_handshake_timeouts >= HANDSHAKE_TIMEOUTS_BEFORE_IDENTITY_UPGRADE
}

fn write_identity_file(path: &std::path::Path, serialized: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("identity path has no parent: {}", path.display()))?;
    std::fs::create_dir_all(parent).map_err(|error| {
        anyhow!(
            "create identity directory {} failed: {error}",
            parent.display()
        )
    })?;
    std::fs::write(path, serialized)
        .map_err(|error| anyhow!("write identity file {} failed: {error}", path.display()))
}

fn is_insufficient_permissions_error(err: &tsclient_rs::Error) -> bool {
    matches!(
        err.error_code(),
        Some(
            tsclient_rs::ErrorCode::PermissionsClientInsufficient
                | tsclient_rs::ErrorCode::PermissionsInsufficientGroupPower
                | tsclient_rs::ErrorCode::PermissionsInsufficientPermissionPower
                | tsclient_rs::ErrorCode::Permissions
        )
    )
}

fn is_connection_fatal_error(err: &tsclient_rs::Error) -> bool {
    matches!(
        err,
        tsclient_rs::Error::NotConnected
            | tsclient_rs::Error::Removed(_)
            | tsclient_rs::Error::ConnectionTimeout
            | tsclient_rs::Error::ConnectionStalled
    )
}

#[derive(Debug, thiserror::Error)]
#[error("{op} failed: {source}")]
struct TsOpError {
    op: &'static str,
    #[source]
    source: tsclient_rs::Error,
}

fn server_error_failed_permission(err: &tsclient_rs::Error) -> (Option<u32>, Option<&str>) {
    match err {
        tsclient_rs::Error::ServerError {
            failed_permission_id,
            failed_permission,
            ..
        } => (*failed_permission_id, failed_permission.as_deref()),
        _ => (None, None),
    }
}

/// 判断错误链中是否包含 `tsclient-rs` 判定为永久拒绝的错误（如密码错误、封禁、非法地址、服务器踢出）。
pub(crate) fn is_permanent_ts_error(error: &anyhow::Error) -> bool {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<tsclient_rs::Error>())
        .is_some_and(|ts_err| !tsclient_rs::default_client_should_retry(ts_err))
}

/// 检查 TS 错误，如果是权限问题或被服务端踢出/封禁则额外提示用户；
/// 保留原始 `tsclient_rs::Error` 供上层按 `default_client_should_retry` 区分临时故障与永久拒绝。
fn check_ts_error(err: tsclient_rs::Error, op: &'static str) -> anyhow::Error {
    if is_insufficient_permissions_error(&err) {
        let (failed_permission_id, failed_permission) = server_error_failed_permission(&err);
        error!(
            ?failed_permission_id,
            ?failed_permission,
            "{op} failed: insufficient permissions. Grant the bot Server Admin permissions"
        );
    } else if let tsclient_rs::Error::Removed(ref removed) = err {
        warn!(
            reason_id = removed.reason_id,
            invoker_name = %removed.invoker_name,
            ban_duration_ms = ?removed.ban_duration_ms,
            reason_msg = %removed.reason_msg,
            "{op} failed because the bot was removed from the server"
        );
    }
    anyhow::Error::from(TsOpError { op, source: err })
}

fn build_ban_client_options(time_secs: u64, reason: &str) -> Result<tsclient_rs::BanClientOptions> {
    let duration_ms = if time_secs == 0 {
        None
    } else {
        Some(
            time_secs
                .checked_mul(1_000)
                .ok_or_else(|| anyhow!("TeamSpeak ban duration out of range: {time_secs}s"))?,
        )
    };
    let reason = (!reason.is_empty()).then(|| reason.to_string());
    Ok(tsclient_rs::BanClientOptions {
        duration_ms,
        reason,
    })
}

/// 原子抢占指定 `session` 的恢复所有权，保证同一 session 最多执行一次会话态恢复。
fn claim_session_setup(last_setup_session: &AtomicU64, session: u64) -> bool {
    if session == 0 {
        return false;
    }
    let mut prev = last_setup_session.load(Ordering::Acquire);
    loop {
        if session <= prev {
            return false;
        }
        match last_setup_session.compare_exchange_weak(
            prev,
            session,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(actual) => prev = actual,
        }
    }
}

/// 在会话态恢复失败时释放对 `failed_session` 的抢占标记，允许同一 session 再次恢复；
/// 若期间已被更高 session 覆盖，则保持原值不倒退。
fn release_failed_session_setup(last_setup_session: &AtomicU64, failed_session: u64) {
    if failed_session == 0 {
        return;
    }
    let _ = last_setup_session.compare_exchange(
        failed_session,
        failed_session.saturating_sub(1),
        Ordering::AcqRel,
        Ordering::Acquire,
    );
}

/// 在独立任务中按 `session` 幂等派发恢复任务，不阻塞事件派发线程。
fn spawn_session_setup_if_needed<F, Fut>(
    current_session: u64,
    last_setup_session: &AtomicU64,
    run: F,
) -> Option<tokio::task::JoinHandle<()>>
where
    F: FnOnce(u64) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    if !claim_session_setup(last_setup_session, current_session) {
        return None;
    }
    Some(tokio::spawn(async move {
        run(current_session).await;
    }))
}

/// 按 TeamSpeak / FlSpeak 路径转义规则拆分频道路径（剥离可选前导 `/`）：
/// `\\` 还原为 `\`，`\/` 还原为 `/`，未转义的 `/` 分隔层级。
fn parse_channel_path(input: &str) -> Vec<String> {
    let stripped = input.strip_prefix('/').unwrap_or(input);
    if stripped.is_empty() {
        return Vec::new();
    }
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut chars = stripped.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('\\') => current.push('\\'),
                Some('/') => current.push('/'),
                Some(other) => {
                    current.push('\\');
                    current.push(other);
                }
                None => current.push('\\'),
            },
            '/' => segments.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    segments.push(current);
    segments
}

/// 沿 `parent_id` 向上回溯构建从根频道到目标频道的名称链；遇环或缺失父节点安全终止。
fn channel_path_segments<'a>(
    channel: &'a tsclient_rs::ChannelInfo,
    by_id: &std::collections::HashMap<u64, &'a tsclient_rs::ChannelInfo>,
) -> Vec<&'a str> {
    let mut segments = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut current = Some(channel);
    while let Some(ch) = current {
        if !visited.insert(ch.id) {
            break;
        }
        segments.push(ch.name.as_str());
        if ch.parent_id == 0 {
            break;
        }
        current = by_id.get(&ch.parent_id).copied();
    }
    segments.reverse();
    segments
}

fn select_channel_match(target: &str, matches: &[&tsclient_rs::ChannelInfo]) -> Option<u64> {
    let first = *matches.first()?;
    if matches.len() > 1 {
        warn!(
            target = %target,
            matches = matches.len(),
            selected_channel_id = first.id,
            "multiple channels match configured target; selecting first match (use a Parent/Child path or numeric channel ID to disambiguate)"
        );
    }
    Some(first.id)
}

/// 解析默认频道配置，支持数字频道 ID、频道名或 `Parent/Child` 路径（按优先级匹配并在需要时大小写不敏感回退）。
/// 配置为空、已在目标频道或未找到目标频道时返回 `None`。
fn resolve_target_channel(
    configured: &str,
    channels: &[tsclient_rs::ChannelInfo],
    current_cid: u64,
) -> Option<u64> {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. 数字频道 ID（非空列表未命中 ID 时继续回退到名称/路径匹配，兼容纯数字命名的频道）
    if let Ok(cid) = trimmed.parse::<u64>() {
        if channels.is_empty() || channels.iter().any(|c| c.id == cid) {
            return (cid != current_cid).then_some(cid);
        }
    }

    // 2. 精确频道名匹配（保留配置值首尾空格，兼容带前后空格的 TeamSpeak 频道名）
    let exact_name_matches: Vec<&tsclient_rs::ChannelInfo> =
        channels.iter().filter(|c| c.name == configured).collect();
    if let Some(cid) = select_channel_match(configured, &exact_name_matches) {
        return (cid != current_cid).then_some(cid);
    }

    // 3. 精确层级路径匹配（Parent/Child，兼容 FlSpeak 的 \\ 与 \/ 转义）
    let by_id: std::collections::HashMap<u64, &tsclient_rs::ChannelInfo> =
        channels.iter().map(|c| (c.id, c)).collect();
    let channel_paths: Vec<(&tsclient_rs::ChannelInfo, Vec<&str>)> = channels
        .iter()
        .map(|c| (c, channel_path_segments(c, &by_id)))
        .collect();

    let parsed_segments = parse_channel_path(configured);
    if !parsed_segments.is_empty() {
        let exact_path_matches: Vec<&tsclient_rs::ChannelInfo> = channel_paths
            .iter()
            .filter(|(_, segs)| {
                segs.len() == parsed_segments.len()
                    && segs
                        .iter()
                        .zip(parsed_segments.iter())
                        .all(|(a, b)| *a == b.as_str())
            })
            .map(|(ch, _)| *ch)
            .collect();
        if let Some(cid) = select_channel_match(configured, &exact_path_matches) {
            return (cid != current_cid).then_some(cid);
        }
    }

    // 4. 大小写不敏感回退（先频道名，再层级路径）
    let target_lower = configured.to_lowercase();
    let ci_name_matches: Vec<&tsclient_rs::ChannelInfo> = channels
        .iter()
        .filter(|c| c.name.to_lowercase() == target_lower)
        .collect();
    if let Some(cid) = select_channel_match(configured, &ci_name_matches) {
        return (cid != current_cid).then_some(cid);
    }

    if !parsed_segments.is_empty() {
        let parsed_lower: Vec<String> = parsed_segments.iter().map(|s| s.to_lowercase()).collect();
        let ci_path_matches: Vec<&tsclient_rs::ChannelInfo> = channel_paths
            .iter()
            .filter(|(_, segs)| {
                segs.len() == parsed_lower.len()
                    && segs
                        .iter()
                        .zip(parsed_lower.iter())
                        .all(|(a, b)| a.to_lowercase() == *b)
            })
            .map(|(ch, _)| *ch)
            .collect();
        if let Some(cid) = select_channel_match(configured, &ci_path_matches) {
            return (cid != current_cid).then_some(cid);
        }
    }

    warn!(
        target = %configured,
        "configured channel not found; staying in current channel"
    );
    None
}

async fn sync_ts_group_catalog(
    client: &tsclient_rs::Client,
    session: u64,
    gate: &PermissionGate,
) -> Result<()> {
    if client.session() != session {
        return Ok(());
    }

    let mut server_groups = client.server_groups();
    if server_groups.is_empty() {
        match tsclient_rs::list_server_groups(client).await {
            Ok(listed) => server_groups = listed,
            Err(e) => {
                if client.session() != session {
                    return Ok(());
                }
                if is_connection_fatal_error(&e) {
                    return Err(check_ts_error(e, "list_server_groups"));
                }
                let (failed_permission_id, failed_permission) = server_error_failed_permission(&e);
                warn!(
                    session,
                    code = ?e.server_error_code(),
                    ?failed_permission_id,
                    ?failed_permission,
                    error = %e,
                    "list_server_groups failed; server group name resolution unavailable for this session"
                );
            }
        }
    }

    if client.session() != session {
        return Ok(());
    }

    let mut channel_groups = client.channel_groups();
    if channel_groups.is_empty() {
        match tsclient_rs::list_channel_groups(client).await {
            Ok(listed) => channel_groups = listed,
            Err(e) => {
                if client.session() != session {
                    return Ok(());
                }
                if is_connection_fatal_error(&e) {
                    return Err(check_ts_error(e, "list_channel_groups"));
                }
                let (failed_permission_id, failed_permission) = server_error_failed_permission(&e);
                warn!(
                    session,
                    code = ?e.server_error_code(),
                    ?failed_permission_id,
                    ?failed_permission,
                    error = %e,
                    "list_channel_groups failed; channel group name resolution unavailable for this session"
                );
            }
        }
    }

    if client.session() != session || client.status() != tsclient_rs::ClientStatus::Connected {
        return Ok(());
    }

    let default_channel_admin_group_id = client
        .server_info()
        .as_ref()
        .and_then(|info| info.default_channel_admin_group)
        .and_then(|id| u32::try_from(id).ok())
        .filter(|&id| id > 0);

    let catalog = TsGroupCatalog::from_ts_groups(
        &server_groups,
        &channel_groups,
        default_channel_admin_group_id,
    );
    gate.sync_ts_groups_for_session(session, catalog);
    Ok(())
}

async fn execute_session_setup(
    client: &tsclient_rs::Client,
    session: u64,
    config: &AppConfig,
    gate: &PermissionGate,
    all_channels_subscribed: &AtomicBool,
) -> Result<()> {
    if client.session() != session {
        return Ok(());
    }

    // ① 订阅全服频道以获得跨频道实时视野；2568/3331 等非断连错误降级回退 clientlist RPC
    match tsclient_rs::subscribe_all_channels(client).await {
        Ok(()) => {
            if client.session() != session {
                return Ok(());
            }
            if client.status() == tsclient_rs::ClientStatus::Connected {
                all_channels_subscribed.store(true, Ordering::Release);
                debug!(session, "Subscribed to all TeamSpeak channels");
            }
        }
        Err(e) => {
            all_channels_subscribed.store(false, Ordering::Release);
            if client.session() != session {
                return Ok(());
            }
            if is_connection_fatal_error(&e) {
                return Err(check_ts_error(e, "subscribe_all_channels"));
            }
            let (failed_permission_id, failed_permission) = server_error_failed_permission(&e);
            warn!(
                session,
                code = ?e.server_error_code(),
                ?failed_permission_id,
                ?failed_permission,
                error = %e,
                "subscribe_all_channels failed; falling back to clientlist RPC for cross-channel queries"
            );
        }
    }

    if client.session() != session {
        return Ok(());
    }

    // ② 同步当前会话的服务器组、频道组与默认频道管理员组至 PermissionGate
    sync_ts_group_catalog(client, session, gate).await?;

    if client.session() != session {
        return Ok(());
    }

    // ③ 按语音功能配置（STT/TTS/omni/回放）强类型同步静音与硬件状态
    {
        let flags = super::voice_mute_flags(config);
        let props = tsclient_rs::ClientUpdateProperties {
            input_muted: Some(flags.input_muted),
            input_hardware: Some(flags.input_hardware_on),
            output_muted: Some(flags.output_muted),
            output_hardware: Some(flags.output_hardware_on),
            ..Default::default()
        };
        if let Err(e) = tsclient_rs::update_client(client, &props).await {
            if client.session() != session {
                return Ok(());
            }
            if is_connection_fatal_error(&e) {
                return Err(check_ts_error(e, "update_client"));
            }
            warn!(session, error = %e, "set mute/hardware state failed");
        }
    }

    if client.session() != session {
        return Ok(());
    }

    // ④ 若配置了默认频道且当前不在目标频道，基于 ViewStore 频道列表解析目标并使用明文密码移动（tsclient-rs 内部统一哈希）
    let current_cid = client.self_client().map_or(0, |me| me.channel_id);
    let channels = client.channels();
    if let Some(cid_u64) =
        resolve_target_channel(&config.headless.channel_id, &channels, current_cid)
    {
        let clid = client.client_id();
        if clid > 0 {
            if let Err(e) =
                tsclient_rs::client_move(client, clid, cid_u64, &config.headless.channel_password)
                    .await
            {
                if client.session() == session {
                    warn!(session, channel_id = cid_u64, error = %e, "join channel failed");
                }
            }
        }
    }

    Ok(())
}

/// 幂等恢复指定会话的订阅、ACL 组目录、静音/硬件状态与默认频道（供首次建连与 SDK 原地重连共用）。
async fn apply_session_setup(
    client: &tsclient_rs::Client,
    config: &AppConfig,
    gate: &PermissionGate,
    all_channels_subscribed: &AtomicBool,
    last_setup_session: &AtomicU64,
) -> Result<()> {
    let session = client.session();
    if !claim_session_setup(last_setup_session, session) {
        return Ok(());
    }
    let result =
        execute_session_setup(client, session, config, gate, all_channels_subscribed).await;
    if result.is_err() {
        release_failed_session_setup(last_setup_session, session);
    }
    result
}

fn maybe_spawn_session_setup(
    client: Arc<tsclient_rs::Client>,
    config: Arc<AppConfig>,
    gate: Arc<PermissionGate>,
    all_channels_subscribed: Arc<AtomicBool>,
    last_setup_session: Arc<AtomicU64>,
) {
    let current_session = client.session();
    let setup_session = Arc::clone(&last_setup_session);
    spawn_session_setup_if_needed(
        current_session,
        &last_setup_session,
        move |session| async move {
            info!(
                session,
                bot_clid = client.client_id(),
                bot_uid = %client.uid(),
                "TeamSpeak reconnected; restoring session state"
            );
            if let Err(error) =
                execute_session_setup(&client, session, &config, &gate, &all_channels_subscribed)
                    .await
            {
                release_failed_session_setup(&setup_session, session);
                warn!(
                    session,
                    error = %error,
                    "TeamSpeak reconnect session setup aborted"
                );
            }
        },
    );
}

/// 记录被踢/封禁告警；频道踢（4）保持在线，服务器踢（5）与封禁（6）的断线信号统一收敛给
/// 紧随其后的 `DisconnectedEvent { will_reconnect: false }` 单次触发。
fn handle_kicked_event(ev: &tsclient_rs::KickedEvent) {
    match tsclient_rs::Reason::from_code(ev.reason_id) {
        Some(tsclient_rs::Reason::KickChannel) => {
            warn!(
                reason_id = ev.reason_id,
                invoker_name = %ev.invoker_name,
                reason_msg = %ev.reason_msg,
                "TeamSpeak bot was kicked from channel; keeping session alive"
            );
        }
        Some(tsclient_rs::Reason::KickServerBan) => {
            warn!(
                reason_id = ev.reason_id,
                invoker_name = %ev.invoker_name,
                ban_duration_ms = ?ev.ban_duration_ms,
                reason_msg = %ev.reason_msg,
                "TeamSpeak server banned the bot; awaiting terminal Disconnected event"
            );
        }
        Some(tsclient_rs::Reason::KickServer) => {
            warn!(
                reason_id = ev.reason_id,
                invoker_name = %ev.invoker_name,
                reason_msg = %ev.reason_msg,
                "TeamSpeak server kicked the bot; awaiting terminal Disconnected event"
            );
        }
        _ => {
            warn!(
                reason_id = ev.reason_id,
                invoker_name = %ev.invoker_name,
                ban_duration_ms = ?ev.ban_duration_ms,
                reason_msg = %ev.reason_msg,
                "TeamSpeak kick notification received"
            );
        }
    }
}

struct EventHandlerHandles {
    tx: broadcast::Sender<TsEvent>,
    disconnect_tx: watch::Sender<bool>,
    closing: Arc<AtomicBool>,
    all_channels_subscribed: Arc<AtomicBool>,
    last_setup_session: Arc<AtomicU64>,
    gate: Arc<PermissionGate>,
    terminal_disconnect_error: Arc<Mutex<Option<tsclient_rs::Error>>>,
}

fn handle_disconnected_event(
    ev: &tsclient_rs::DisconnectedEvent,
    session: u64,
    handles: &EventHandlerHandles,
) {
    handles
        .all_channels_subscribed
        .store(false, Ordering::Release);
    handles.gate.clear_ts_groups_for_session(session);

    if ev.will_reconnect {
        if !handles.closing.load(Ordering::Acquire) {
            match ev.error.as_ref() {
                Some(reason) => {
                    warn!(
                        will_reconnect = true,
                        reason = %reason,
                        "TeamSpeak connection dropped; SDK is reconnecting in-place"
                    );
                }
                None => {
                    warn!(
                        will_reconnect = true,
                        "TeamSpeak connection dropped; SDK is reconnecting in-place"
                    );
                }
            }
        }
        return;
    }

    // 本进程主动关闭（正常退出或握手失败后的清理）不算掉线，不报警。
    if !handles.closing.load(Ordering::Acquire) {
        *handles.terminal_disconnect_error.lock() = ev.error.clone();
        match ev.error.as_ref() {
            Some(tsclient_rs::Error::Removed(removed)) => {
                warn!(
                    reason_id = removed.reason_id,
                    reason_msg = %removed.reason_msg,
                    invoker_name = %removed.invoker_name,
                    ban_duration_ms = ?removed.ban_duration_ms,
                    will_reconnect = false,
                    reason = %removed,
                    "TeamSpeak server removed the bot; session terminated permanently"
                );
            }
            Some(reason) => {
                warn!(
                    will_reconnect = false,
                    reason = %reason,
                    "TeamSpeak connection dropped permanently by the client library"
                );
            }
            None => {
                warn!(
                    will_reconnect = false,
                    "TeamSpeak connection ended permanently without an error detail"
                );
            }
        }
    }
    let _ = handles.tx.send(TsEvent::Disconnected);
    handles.disconnect_tx.send_replace(true);
}

fn checked_client_id(clid: u32) -> Result<i32> {
    i32::try_from(clid).map_err(|_| anyhow!("TeamSpeak client ID out of range: {clid}"))
}

/// 将频道组 ID（u64）安全转换为 u32。
pub(crate) fn checked_channel_group_id(cgid: u64) -> Result<u32> {
    u32::try_from(cgid).map_err(|_| anyhow!("TeamSpeak channel group ID out of range: {cgid}"))
}

/// 将强类型服务器组 ID（u64）安全转换为 u32，忽略越界项。
pub(crate) fn convert_server_groups(groups: Option<&[u64]>) -> Vec<u32> {
    groups
        .into_iter()
        .flatten()
        .filter_map(|&g| u32::try_from(g).ok())
        .collect()
}

fn parse_client_channel_group_id(info: &std::collections::HashMap<String, String>) -> Result<u32> {
    let value = info
        .get("client_channel_group_id")
        .ok_or_else(|| anyhow!("clientinfo missing client_channel_group_id"))?;
    value
        .parse()
        .map_err(|error| anyhow!("invalid client_channel_group_id '{value}': {error}"))
}

/// clientinfo 里的 `client_unique_identifier`：与列表快照交叉校验 clid 是否已被复用。
/// 空值与缺字段同等对待——它无法证明这份快照属于哪个人
fn parse_client_uid(info: &std::collections::HashMap<String, String>) -> Result<String> {
    info.get("client_unique_identifier")
        .filter(|uid| !uid.is_empty())
        .cloned()
        .ok_or_else(|| anyhow!("clientinfo missing client_unique_identifier"))
}

/// RBAC 鉴权与会话标识所需的调用者身份快照（同一来源保证原子一致）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CallerAuthSnapshot {
    pub(crate) uid: String,
    pub(crate) server_groups: Vec<u32>,
    pub(crate) channel_group_id: u32,
}

/// 从单份 ViewStore `ClientInfo` 快照完成 UID 交叉校验与组 ID 提取；
/// 缺字段时返回 `None` 交由 `getClientInfo` RPC 回退。
pub(crate) fn caller_auth_from_view(
    client: &tsclient_rs::ClientInfo,
    expected_uid: &str,
) -> Option<Result<CallerAuthSnapshot>> {
    let uid = client.uid.as_deref().filter(|u| !u.is_empty())?;
    if !expected_uid.is_empty() && expected_uid != uid {
        return Some(Err(anyhow!(
            "caller {} identity changed while queued",
            client.id
        )));
    }
    let channel_group_id = client.channel_group_id?;
    let server_groups = client.server_groups.as_deref()?;
    let channel_group_id = match checked_channel_group_id(channel_group_id) {
        Ok(id) => id,
        Err(err) => return Some(Err(err)),
    };
    Some(Ok(CallerAuthSnapshot {
        uid: uid.to_string(),
        server_groups: convert_server_groups(Some(server_groups)),
        channel_group_id,
    }))
}

/// 解析 `clientinfo` 返回的 `"client_servergroups"` 逗号分隔列表：
/// 缺少该键返回 `Ok(None)`；存在且为空串 `""` 时合法解析为空 `Vec`。
fn parse_client_server_groups(
    info: &std::collections::HashMap<String, String>,
) -> Result<Option<Vec<u32>>> {
    let Some(raw) = info.get("client_servergroups") else {
        return Ok(None);
    };
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<u32>()
                .map_err(|error| anyhow!("invalid client_servergroups entry '{s}': {error}"))
        })
        .collect::<Result<Vec<u32>>>()
        .map(Some)
}

fn target_auth_from_view(client: &tsclient_rs::ClientInfo) -> Option<Result<CallerAuthSnapshot>> {
    caller_auth_from_view(client, "")
}

fn target_auth_from_clientinfo(
    info: &std::collections::HashMap<String, String>,
) -> Result<CallerAuthSnapshot> {
    let uid = parse_client_uid(info)?;
    let server_groups = parse_client_server_groups(info)?
        .ok_or_else(|| anyhow!("clientinfo missing client_servergroups"))?;
    let channel_group_id = parse_client_channel_group_id(info)?;
    Ok(CallerAuthSnapshot {
        uid,
        server_groups,
        channel_group_id,
    })
}

async fn resolve_target_auth_with<F, Fut>(
    cached: Option<&tsclient_rs::ClientInfo>,
    fetch_client_info: F,
) -> Result<CallerAuthSnapshot>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<std::collections::HashMap<String, String>>>,
{
    if let Some(result) = cached.and_then(target_auth_from_view) {
        return result;
    }
    let info = fetch_client_info().await?;
    target_auth_from_clientinfo(&info)
}

fn caller_auth_from_clientinfo(
    info: &std::collections::HashMap<String, String>,
    clid: u32,
    expected_uid: &str,
    fallback_groups: &[u32],
) -> Result<CallerAuthSnapshot> {
    let uid = parse_client_uid(info)?;
    if !expected_uid.is_empty() && expected_uid != uid {
        anyhow::bail!("caller {clid} identity changed while queued");
    }
    let channel_group_id = parse_client_channel_group_id(info)?;
    let server_groups =
        parse_client_server_groups(info)?.unwrap_or_else(|| fallback_groups.to_vec());
    Ok(CallerAuthSnapshot {
        uid,
        server_groups,
        channel_group_id,
    })
}

/// 封装 tsclient-rs::Client，提供管理命令和事件订阅。
/// 共享的 `Arc<Client>` 可通过 `get_client()` 给 voice 模块使用。
pub struct TsAdapter {
    client: Arc<tsclient_rs::Client>,
    gate: Arc<PermissionGate>,
    event_tx: broadcast::Sender<TsEvent>,
    /// 全服频道订阅是否处于有效状态（跨原地重连共享）；为真且 ViewStore 处于 Live 时走零 IO 快照，否则回退 clientlist RPC。
    all_channels_subscribed: Arc<AtomicBool>,
    /// 不可恢复断线（`will_reconnect == false`）的错误详情，供外层日志与退出原因使用。
    terminal_disconnect_error: Arc<Mutex<Option<tsclient_rs::Error>>>,
    /// 本进程是否主动关闭了这条连接（正常退出或握手失败后的清理）。
    /// 用来把"我们自己关的"与"服务端/网络断的"区分开，后者才是需要报警的掉线。
    closing: Arc<AtomicBool>,
    main_subscriptions: Mutex<Option<MainSubscriptions>>,
}

pub(crate) struct MainSubscriptions {
    pub(crate) events: broadcast::Receiver<TsEvent>,
    pub(crate) disconnected: watch::Receiver<bool>,
}

pub(crate) fn format_client_summary(c: &tsclient_rs::ClientInfo) -> serde_json::Value {
    json!({
        "name": c.nickname,
        "clid": c.id,
        "channel_id": c.channel_id,
        "away": c.away,
        "input_muted": c.input_muted,
        "output_muted": c.output_muted,
        "channel_commander": c.channel_commander,
    })
}

/// 停机取消或建连失败时的客户端清理超时：防止半初始化连接的断开流程卡死。
const CLIENT_DISCONNECT_TIMEOUT: Duration = Duration::from_secs(5);

async fn shutdown_connecting_client(client: &tsclient_rs::Client, closing: &AtomicBool) {
    closing.store(true, Ordering::Release);
    let _ = crate::adapter::reconnect::wait_with_timeout(
        client.disconnect(),
        CLIENT_DISCONNECT_TIMEOUT,
    )
    .await;
}

impl TsAdapter {
    pub async fn connect(
        config: Arc<AppConfig>,
        gate: Arc<PermissionGate>,
        shutdown: &CancellationToken,
    ) -> Result<Option<Arc<Self>>> {
        let identity_file = config_dir().join("identity.json");
        Self::connect_with_identity_path(config, gate, &identity_file, shutdown).await
    }

    async fn connect_with_identity_path(
        config: Arc<AppConfig>,
        gate: Arc<PermissionGate>,
        identity_file: &std::path::Path,
        shutdown: &CancellationToken,
    ) -> Result<Option<Arc<Self>>> {
        if shutdown.is_cancelled() {
            return Ok(None);
        }

        let hc = &config.headless;
        let host = &hc.server_address;
        let port = hc.server_port;
        let nickname = &config.bot.nickname;

        let mut identity = Self::load_or_create_identity(identity_file, 8)?;
        let addr = format!("{host}:{port}");

        let make_opts = || tsclient_rs::ClientOptions {
            // max_attempts: 0 表示无次数上限，should_retry: None 使用 SDK 默认 default_client_should_retry
            reconnect: Some(tsclient_rs::ReconnectOptions {
                max_attempts: 0,
                ..Default::default()
            }),
            server_password: if hc.server_password.is_empty() {
                None
            } else {
                Some(hc.server_password.clone())
            },
            ..Default::default()
        };

        let mut current_level = identity.security_level();
        const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(8);
        let mut handshake_timeouts = 0u32;

        loop {
            if shutdown.is_cancelled() {
                return Ok(None);
            }

            let opts = make_opts();
            let mut client =
                tsclient_rs::Client::new(identity.clone(), addr.clone(), nickname.clone(), opts);

            let (event_tx, event_rx) = broadcast::channel::<TsEvent>(256);
            let (disconnect_tx, disconnect_rx) = watch::channel(false);
            let all_channels_subscribed = Arc::new(AtomicBool::new(false));
            let last_setup_session = Arc::new(AtomicU64::new(0));
            let terminal_disconnect_error = Arc::new(Mutex::new(None));
            // 握手完成前先置为 true，避免超时取消或握手失败触发重复的掉线告警。
            let closing = Arc::new(AtomicBool::new(true));
            super::open_protocol::attach_open_protocol(&client, &config);
            Self::register_event_handlers(
                &client,
                EventHandlerHandles {
                    tx: event_tx.clone(),
                    disconnect_tx,
                    closing: Arc::clone(&closing),
                    all_channels_subscribed: Arc::clone(&all_channels_subscribed),
                    last_setup_session: Arc::clone(&last_setup_session),
                    gate: Arc::clone(&gate),
                    terminal_disconnect_error: Arc::clone(&terminal_disconnect_error),
                },
            );

            let connect_attempt = tokio::select! {
                biased;
                _ = shutdown.cancelled() => None,
                res = tokio::time::timeout(HANDSHAKE_TIMEOUT, client.connect()) => Some(res),
            };
            let Some(connect_res) = connect_attempt else {
                shutdown_connecting_client(&client, &closing).await;
                return Ok(None);
            };

            match connect_res {
                Ok(Ok(())) => {
                    closing.store(false, Ordering::Release);
                    let clid = client.client_id();
                    let bot_clid = match u32::try_from(clid) {
                        Ok(id) => id,
                        Err(_) => {
                            shutdown_connecting_client(&client, &closing).await;
                            return Err(anyhow!("invalid TeamSpeak bot client ID: {clid}"));
                        }
                    };
                    debug!(
                        bot_clid,
                        bot_uid = %client.uid(),
                        session = client.session(),
                        "TeamSpeak handshake completed"
                    );

                    // 等待欢迎流（channellistfinished）完成，确保 ViewStore 进入 Live 状态
                    let view_ready = tokio::select! {
                        biased;
                        _ = shutdown.cancelled() => None,
                        res = tokio::time::timeout(VIEW_READY_TIMEOUT, client.wait_view_ready(None)) => Some(res),
                    };
                    let Some(view_ready_res) = view_ready else {
                        shutdown_connecting_client(&client, &closing).await;
                        return Ok(None);
                    };
                    match view_ready_res {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => {
                            shutdown_connecting_client(&client, &closing).await;
                            if shutdown.is_cancelled() {
                                return Ok(None);
                            }
                            return Err(check_ts_error(e, "wait_view_ready"));
                        }
                        Err(_) => {
                            shutdown_connecting_client(&client, &closing).await;
                            return Err(anyhow!(
                                "wait_view_ready timed out after {VIEW_READY_TIMEOUT:?}"
                            ));
                        }
                    }

                    let client = Arc::new(client);

                    // 首次建连直接同步执行一次会话态恢复（记录 last_setup_session），避免与 on_view_ready 竞态重复
                    let setup = tokio::select! {
                        biased;
                        _ = shutdown.cancelled() => None,
                        res = apply_session_setup(
                            &client,
                            &config,
                            &gate,
                            &all_channels_subscribed,
                            &last_setup_session,
                        ) => Some(res),
                    };
                    let Some(setup_res) = setup else {
                        shutdown_connecting_client(&client, &closing).await;
                        return Ok(None);
                    };
                    if let Err(err) = setup_res {
                        shutdown_connecting_client(&client, &closing).await;
                        if shutdown.is_cancelled() {
                            return Ok(None);
                        }
                        return Err(err);
                    }
                    if shutdown.is_cancelled() {
                        shutdown_connecting_client(&client, &closing).await;
                        return Ok(None);
                    }

                    // 注册原地重连视图就绪回调：仅在新 session 到达时通过独立任务异步恢复，绝不阻塞事件队列
                    Self::register_view_ready_handler(
                        &client,
                        Arc::clone(&config),
                        Arc::clone(&gate),
                        Arc::clone(&closing),
                        Arc::clone(&all_channels_subscribed),
                        Arc::clone(&last_setup_session),
                    );
                    if !closing.load(Ordering::Acquire)
                        && client.view_status() == tsclient_rs::ViewStatus::Live
                    {
                        maybe_spawn_session_setup(
                            Arc::clone(&client),
                            Arc::clone(&config),
                            Arc::clone(&gate),
                            Arc::clone(&all_channels_subscribed),
                            Arc::clone(&last_setup_session),
                        );
                    }

                    let adapter = Arc::new(Self {
                        client,
                        gate,
                        event_tx,
                        all_channels_subscribed,
                        terminal_disconnect_error,
                        closing,
                        main_subscriptions: Mutex::new(Some(MainSubscriptions {
                            events: event_rx,
                            disconnected: disconnect_rx,
                        })),
                    });

                    return Ok(Some(adapter));
                }
                Ok(Err(tsclient_rs::Error::ConnectionTimeout)) | Err(_) => {
                    shutdown_connecting_client(&client, &closing).await;
                    if shutdown.is_cancelled() {
                        return Ok(None);
                    }
                    handshake_timeouts += 1;
                    if !should_upgrade_identity(handshake_timeouts) {
                        warn!(
                            "Handshake timed out after {HANDSHAKE_TIMEOUT:?} at identity level {current_level}; reconnecting"
                        );
                        let slept = tokio::select! {
                            biased;
                            _ = shutdown.cancelled() => false,
                            _ = tokio::time::sleep(HANDSHAKE_RETRY_DELAY) => true,
                        };
                        if !slept {
                            return Ok(None);
                        }
                        continue;
                    }
                    warn!(
                        "Handshake timed out {handshake_timeouts} times in a row at identity level {current_level}; assuming the server requires a higher identity level"
                    );
                    handshake_timeouts = 0;
                    let upgraded = tokio::select! {
                        biased;
                        _ = shutdown.cancelled() => None,
                        res = Self::upgrade_identity_and_save(
                            &mut identity,
                            current_level,
                            identity_file,
                        ) => Some(res),
                    };
                    let Some(upgraded_res) = upgraded else {
                        return Ok(None);
                    };
                    current_level = upgraded_res?;
                }
                Ok(Err(e)) => {
                    shutdown_connecting_client(&client, &closing).await;
                    if shutdown.is_cancelled() {
                        return Ok(None);
                    }
                    return Err(check_ts_error(e, "tsclient connect"));
                }
            }
        }
    }

    fn register_view_ready_handler(
        client: &Arc<tsclient_rs::Client>,
        config: Arc<AppConfig>,
        gate: Arc<PermissionGate>,
        closing: Arc<AtomicBool>,
        all_channels_subscribed: Arc<AtomicBool>,
        last_setup_session: Arc<AtomicU64>,
    ) {
        let weak_client = Arc::downgrade(client);
        client.on_view_ready(Arc::new(move |event: tsclient_rs::Event| {
            if !matches!(event, tsclient_rs::Event::ViewReady(_)) {
                return;
            }
            if closing.load(Ordering::Acquire) {
                return;
            }
            let Some(client) = weak_client.upgrade() else {
                return;
            };
            maybe_spawn_session_setup(
                client,
                Arc::clone(&config),
                Arc::clone(&gate),
                Arc::clone(&all_channels_subscribed),
                Arc::clone(&last_setup_session),
            );
        }));
    }

    fn register_event_handlers(client: &tsclient_rs::Client, handles: EventHandlerHandles) {
        {
            let tx = handles.tx.clone();
            client.on_text_message(Arc::new(move |event: tsclient_rs::Event| {
                if let tsclient_rs::Event::TextMessage(ref msg) = event {
                    let target_mode = match msg.target_mode {
                        1 => TextMessageTarget::Private,
                        2 => TextMessageTarget::Channel,
                        3 => TextMessageTarget::Server,
                        mode => {
                            warn!(
                                target_mode = mode,
                                "ignoring text message with unknown target mode"
                            );
                            return;
                        }
                    };
                    let Ok(invoker_id) = u32::try_from(msg.invoker_id) else {
                        warn!(
                            invoker_id = msg.invoker_id,
                            "ignoring text message with invalid invoker id"
                        );
                        return;
                    };
                    let _ = tx.send(TsEvent::TextMessage(TextMessageEvent {
                        target_mode,
                        invoker_name: msg.invoker_name.clone(),
                        invoker_uid: msg.invoker_uid.clone(),
                        invoker_id,
                        invoker_groups: convert_server_groups(msg.invoker_groups.as_deref()),
                        message: msg.message.clone(),
                    }));
                }
            }));
        }

        {
            client.on_kicked(Arc::new(move |event: tsclient_rs::Event| {
                if let tsclient_rs::Event::Kicked(ref ev) = event {
                    handle_kicked_event(ev);
                }
            }));
            client.on_disconnected(Arc::new(move |event: tsclient_rs::Event| {
                if let tsclient_rs::Event::Disconnected(ref ev) = event {
                    handle_disconnected_event(
                        ev,
                        handles.last_setup_session.load(Ordering::Acquire),
                        &handles,
                    );
                }
            }));
        }
    }

    async fn upgrade_identity_and_save(
        identity: &mut tsclient_rs::Identity,
        current_level: i32,
        identity_file: &std::path::Path,
    ) -> Result<i32> {
        let next_level = next_identity_level(current_level).ok_or_else(|| {
            anyhow!(
                "handshake kept timing out at identity level {current_level}, which is already the maximum ({IDENTITY_MAX_LEVEL}); raise IDENTITY_MAX_LEVEL if the server really requires more, otherwise the server is not answering the handshake (check address, port and firewall)"
            )
        })?;

        info!("Upgrading identity to level {next_level} (this may take a few minutes)...");
        identity
            .upgrade_to_level(next_level, None)
            .await
            .map_err(|e| anyhow!("identity upgrade failed: {e}"))?;

        let s = identity.export();
        write_identity_file(identity_file, &s)?;
        info!("Identity upgraded to level {next_level}");
        Ok(next_level)
    }

    /// 获取共享的 Client（voice 模块使用）
    pub fn get_client(&self) -> &Arc<tsclient_rs::Client> {
        &self.client
    }

    fn load_or_create_identity(
        path: &std::path::Path,
        level: u32,
    ) -> Result<tsclient_rs::Identity> {
        if path.exists() {
            let s = std::fs::read_to_string(path)
                .map_err(|e| anyhow!("read identity file failed: {e}"))?;
            let s = s.trim();
            if !s.is_empty() {
                if let Ok(id) = tsclient_rs::identity_from_string(s) {
                    info!("Loaded existing identity");
                    return Ok(id);
                }
            }
        }
        let identity = tsclient_rs::generate_identity(level as i32);
        let s = identity.export();
        write_identity_file(path, &s)?;
        info!("Generated new identity at level {level}");
        Ok(identity)
    }

    pub fn get_bot_clid(&self) -> u32 {
        u32::try_from(self.client.client_id()).unwrap_or(0)
    }

    /// 返回不可恢复断线（`will_reconnect == false`）的错误详情（若有）。
    pub(crate) fn terminal_disconnect_error(&self) -> Option<tsclient_rs::Error> {
        self.terminal_disconnect_error.lock().clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TsEvent> {
        self.event_tx.subscribe()
    }

    /// 取出连接前创建的主订阅；每个适配器连接只能交给一个主路由。
    pub(crate) fn take_main_subscriptions(
        &self,
    ) -> Result<(broadcast::Receiver<TsEvent>, watch::Receiver<bool>)> {
        let subscriptions = self
            .main_subscriptions
            .lock()
            .take()
            .ok_or_else(|| anyhow!("TS main subscriptions already taken"))?;
        Ok((subscriptions.events, subscriptions.disconnected))
    }

    pub async fn send_text_message(&self, target_mode: u8, target: u32, msg: &str) -> Result<()> {
        super::text_util::send_text_message(&self.client, target_mode, target, msg).await
    }

    pub async fn poke(&self, clid: u32, msg: &str) -> Result<()> {
        tsclient_rs::poke(&self.client, checked_client_id(clid)?, msg)
            .await
            .map_err(|e| check_ts_error(e, "poke"))
    }

    pub async fn kick(&self, clid: u32, reason: &str) -> Result<()> {
        tsclient_rs::client_kick(
            &self.client,
            checked_client_id(clid)?,
            tsclient_rs::KickReason::Server,
            reason,
        )
        .await
        .map_err(|e| check_ts_error(e, "client_kick"))
    }

    pub async fn ban(&self, clid: u32, time_secs: u64, reason: &str) -> Result<()> {
        let options = build_ban_client_options(time_secs, reason)?;
        let ban_ids = tsclient_rs::ban_client(&self.client, checked_client_id(clid)?, &options)
            .await
            .map_err(|e| check_ts_error(e, "ban_client"))?;
        if !ban_ids.is_empty() {
            debug!(clid, ?ban_ids, "Created TeamSpeak ban rules");
        }
        Ok(())
    }

    pub async fn move_client(&self, clid: u32, channel_id: u32) -> Result<()> {
        tsclient_rs::client_move(
            &self.client,
            checked_client_id(clid)?,
            u64::from(channel_id),
            "",
        )
        .await
        .map_err(|e| check_ts_error(e, "client_move"))
    }

    /// 从本地实时 ViewStore 读取指定 clid 的客户端快照（零 IO）；仅在视图处于 Live 时返回。
    pub fn cached_client(&self, clid: u32) -> Option<tsclient_rs::ClientInfo> {
        if self.client.view_status() != tsclient_rs::ViewStatus::Live {
            return None;
        }
        let clid_i32 = i32::try_from(clid).ok()?;
        self.client.client(clid_i32)
    }

    pub async fn list_channels(&self) -> Result<Vec<tsclient_rs::ChannelInfo>> {
        if self.client.view_status() == tsclient_rs::ViewStatus::Live {
            return Ok(self.client.channels());
        }
        tsclient_rs::list_channels(
            &self.client,
            tsclient_rs::ChannelListOptions {
                topic: true,
                flags: true,
                voice: true,
                limits: true,
                icon: true,
                ..Default::default()
            },
        )
        .await
        .map_err(|e| check_ts_error(e, "list_channels"))
    }

    pub async fn list_clients(&self) -> Result<Vec<tsclient_rs::ClientInfo>> {
        if self.all_channels_subscribed.load(Ordering::Acquire)
            && self.client.view_status() == tsclient_rs::ViewStatus::Live
        {
            return Ok(self.client.clients());
        }
        tsclient_rs::list_clients(
            &self.client,
            tsclient_rs::ClientListOptions {
                uid: true,
                away: true,
                voice: true,
                groups: true,
                info: true,
                ..Default::default()
            },
        )
        .await
        .map_err(|e| check_ts_error(e, "list_clients"))
    }

    /// 在线客户端摘要 JSON（LLM 上下文用）与调用者所在频道 ID（同一快照）。
    /// 查询失败返回空串与 0。
    pub async fn list_clients_json(&self, caller_clid: u32) -> (String, u64) {
        match self.list_clients().await {
            Ok(clients) => {
                let arr: Vec<serde_json::Value> =
                    clients.iter().map(format_client_summary).collect();
                let caller_channel = clients
                    .iter()
                    .find(|c| u32::try_from(c.id).ok() == Some(caller_clid))
                    .map(|c| c.channel_id)
                    .unwrap_or(0);
                debug!("Fetched {} online clients for LLM context", clients.len());
                (
                    serde_json::to_string(&arr).unwrap_or_default(),
                    caller_channel,
                )
            }
            Err(e) => {
                warn!("Failed to fetch online clients: {e}");
                (String::new(), 0)
            }
        }
    }

    pub async fn get_client_info(
        &self,
        clid: u32,
    ) -> Result<std::collections::HashMap<String, String>> {
        tsclient_rs::get_client_info(&self.client, checked_client_id(clid)?)
            .await
            .map_err(|e| check_ts_error(e, "get_client_info"))
    }

    /// 优先从本地 ViewStore 零 IO 解析文本调用者鉴权信息；
    /// 目标不在本地视图或缺少频道组/UID/服务器组时回退 `getClientInfo` RPC。
    pub(crate) async fn resolve_text_caller_auth(
        &self,
        clid: u32,
        expected_uid: &str,
        event_groups: &[u32],
    ) -> Result<CallerAuthSnapshot> {
        if let Some(client) = self.cached_client(clid) {
            if let Some(result) = caller_auth_from_view(&client, expected_uid) {
                return result;
            }
        }
        let info = self.get_client_info(clid).await?;
        caller_auth_from_clientinfo(&info, clid, expected_uid, event_groups)
    }

    /// 解析管理操作目标的完整身份快照（UID、服务器组、频道组，用于 `[admin]` 目标保护校验）：
    /// 优先从本地实时 `ViewStore` 零 IO 读取；任一字段缺失时回退 `getClientInfo` RPC，
    /// 缺少 UID / 服务器组 / 频道组时均 fail-closed 返回错误。
    pub(crate) async fn resolve_target_auth(&self, clid: u32) -> Result<CallerAuthSnapshot> {
        let cached = self.cached_client(clid);
        resolve_target_auth_with(cached.as_ref(), || self.get_client_info(clid)).await
    }

    /// 一次 clientinfo 同时取频道组与 UID：调用者的身份与频道组必须来自同一份快照，
    /// 分两次查就会在两次查询之间被 clid 复用掺进另一个人的频道组
    pub async fn get_client_channel_group_and_uid(&self, clid: u32) -> Result<(u32, String)> {
        let info = self.get_client_info(clid).await?;
        Ok((
            parse_client_channel_group_id(&info)?,
            parse_client_uid(&info)?,
        ))
    }

    pub async fn quit(&self) -> Result<()> {
        self.closing.store(true, Ordering::Release);
        self.gate.clear_ts_groups_for_session(self.client.session());
        self.client
            .disconnect()
            .await
            .map_err(|e| anyhow!("disconnect failed: {e}"))
    }

    #[cfg(test)]
    pub(crate) fn for_test(client: Arc<tsclient_rs::Client>) -> Arc<Self> {
        let (event_tx, event_rx) = broadcast::channel(16);
        let (_disconnect_tx, disconnect_rx) = watch::channel(false);
        Arc::new(Self {
            client,
            gate: Arc::new(PermissionGate::new(crate::config::AclConfig::default())),
            event_tx,
            all_channels_subscribed: Arc::new(AtomicBool::new(false)),
            terminal_disconnect_error: Arc::new(Mutex::new(None)),
            closing: Arc::new(AtomicBool::new(false)),
            main_subscriptions: Mutex::new(Some(MainSubscriptions {
                events: event_rx,
                disconnected: disconnect_rx,
            })),
        })
    }
}

#[derive(Debug, Clone)]
pub enum TsEvent {
    TextMessage(TextMessageEvent),
    Disconnected,
}

#[derive(Debug, Clone)]
pub struct TextMessageEvent {
    pub target_mode: TextMessageTarget,
    pub invoker_name: String,
    pub invoker_uid: String,
    pub invoker_id: u32,
    pub invoker_groups: Vec<u32>,
    pub message: String,
}

#[cfg(test)]
pub(crate) fn test_client_info(
    id: i32,
    nickname: &str,
    uid: Option<&str>,
    channel_id: u64,
) -> tsclient_rs::ClientInfo {
    tsclient_rs::ClientInfo {
        id,
        nickname: nickname.to_string(),
        uid: uid.map(str::to_string),
        channel_id,
        ..Default::default()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TextMessageTarget {
    Private,
    Channel,
    Server,
}

#[cfg(test)]
mod tests {
    use super::{
        build_ban_client_options, caller_auth_from_clientinfo, caller_auth_from_view,
        check_ts_error, checked_channel_group_id, claim_session_setup, convert_server_groups,
        format_client_summary, handle_disconnected_event, handle_kicked_event,
        is_connection_fatal_error, is_insufficient_permissions_error, is_permanent_ts_error,
        next_identity_level, parse_client_channel_group_id, parse_client_server_groups,
        parse_client_uid, release_failed_session_setup, resolve_target_auth_with,
        resolve_target_channel, server_error_failed_permission, should_upgrade_identity,
        spawn_session_setup_if_needed, target_auth_from_clientinfo, target_auth_from_view,
        test_client_info, write_identity_file, CallerAuthSnapshot, EventHandlerHandles, TsEvent,
    };
    use crate::config::AclConfig;
    use crate::permission::{CallerIdentity, PermissionGate, TsGroupCatalog, TsGroupEntry};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::sync::{broadcast, watch};
    use tokio_util::sync::CancellationToken;
    use uuid::Uuid;

    #[test]
    fn parses_nonzero_client_channel_group_id() {
        let info = HashMap::from([("client_channel_group_id".to_string(), "42".to_string())]);

        assert_eq!(parse_client_channel_group_id(&info).unwrap(), 42);
    }

    #[test]
    fn rejects_missing_client_channel_group_id() {
        assert!(parse_client_channel_group_id(&HashMap::new()).is_err());
    }

    #[test]
    fn rejects_invalid_client_channel_group_id() {
        let info = HashMap::from([("client_channel_group_id".to_string(), "invalid".to_string())]);

        assert!(parse_client_channel_group_id(&info).is_err());
    }

    #[test]
    fn parses_client_uid_from_clientinfo() {
        let info = HashMap::from([(
            "client_unique_identifier".to_string(),
            "alice-uid".to_string(),
        )]);

        assert_eq!(parse_client_uid(&info).unwrap(), "alice-uid");
    }

    /// 空 UID 证明不了这份快照属于谁，与缺字段同等处理
    #[test]
    fn rejects_missing_or_empty_client_uid() {
        assert!(parse_client_uid(&HashMap::new()).is_err());
        let empty = HashMap::from([("client_unique_identifier".to_string(), String::new())]);

        assert!(parse_client_uid(&empty).is_err());
    }

    #[test]
    fn identity_upgrade_uses_regular_step() {
        assert_eq!(next_identity_level(8), Some(13));
    }

    #[test]
    fn format_client_summary_includes_all_status_fields() {
        let client = tsclient_rs::ClientInfo {
            server_groups: Some(vec![6]),
            away: Some(true),
            away_message: Some("brb".to_string()),
            input_muted: Some(true),
            output_muted: Some(false),
            channel_commander: Some(true),
            ..test_client_info(7, "Alice", Some("alice_uid"), 3)
        };

        let summary = format_client_summary(&client);
        assert_eq!(summary["name"], "Alice");
        assert_eq!(summary["clid"], 7);
        assert_eq!(summary["channel_id"], 3);
        assert_eq!(summary["away"], true);
        assert!(summary.get("away_message").is_none());
        assert_eq!(summary["input_muted"], true);
        assert_eq!(summary["output_muted"], false);
        assert_eq!(summary["channel_commander"], true);

        let default_client = tsclient_rs::ClientInfo {
            server_groups: Some(vec![]),
            ..test_client_info(8, "Bob", Some("bob_uid"), 1)
        };
        let summary_def = format_client_summary(&default_client);
        assert_eq!(summary_def.get("away"), Some(&serde_json::Value::Null));
        assert!(summary_def.get("away_message").is_none());
        assert_eq!(
            summary_def.get("input_muted"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            summary_def.get("output_muted"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            summary_def.get("channel_commander"),
            Some(&serde_json::Value::Null)
        );
    }

    #[test]
    fn convert_server_groups_filters_out_of_range_ids() {
        assert_eq!(convert_server_groups(None), Vec::<u32>::new());
        assert_eq!(
            convert_server_groups(Some(&[6, u64::from(u32::MAX) + 1, 9])),
            vec![6, 9]
        );
    }

    #[test]
    fn checked_channel_group_id_rejects_overflow() {
        assert_eq!(checked_channel_group_id(42).unwrap(), 42);
        assert!(checked_channel_group_id(u64::from(u32::MAX) + 1).is_err());
    }

    #[test]
    fn error_classifiers_recognize_permission_and_removed_errors() {
        let insuff = tsclient_rs::Error::ServerError {
            id: "2568".to_string(),
            server_message: "insufficient client permissions".to_string(),
            extra_message: None,
            failed_permission_id: Some(134),
            failed_permission: Some("b_client_ban_create".to_string()),
        };
        assert!(is_insufficient_permissions_error(&insuff));
        assert_eq!(
            server_error_failed_permission(&insuff),
            (Some(134), Some("b_client_ban_create"))
        );

        let perm_generic = tsclient_rs::Error::ServerError {
            id: "2572".to_string(),
            server_message: "permissions".to_string(),
            extra_message: None,
            failed_permission_id: None,
            failed_permission: None,
        };
        assert!(is_insufficient_permissions_error(&perm_generic));

        let group_mod = tsclient_rs::Error::ServerError {
            id: "2569".to_string(),
            server_message: "insufficient group modify power".to_string(),
            extra_message: None,
            failed_permission_id: Some(173),
            failed_permission: None,
        };
        assert!(is_insufficient_permissions_error(&group_mod));
        assert_eq!(
            server_error_failed_permission(&group_mod),
            (Some(173), None)
        );

        let other = tsclient_rs::Error::ServerError {
            id: "512".to_string(),
            server_message: "invalid clientID".to_string(),
            extra_message: None,
            failed_permission_id: None,
            failed_permission: None,
        };
        assert!(!is_insufficient_permissions_error(&other));

        let removed = tsclient_rs::Error::Removed(tsclient_rs::RemovedError::new(
            6,
            "spam".into(),
            "Admin".into(),
            Some(60_000),
        ));
        assert!(is_connection_fatal_error(&removed));
        assert!(is_connection_fatal_error(&tsclient_rs::Error::NotConnected));
        assert!(!is_connection_fatal_error(&insuff));
        assert_eq!(server_error_failed_permission(&removed), (None, None));
        let wrapped = check_ts_error(removed, "list_clients");
        assert!(wrapped.to_string().contains("list_clients failed"));
        assert!(wrapped.to_string().contains("banned from server"));
        assert!(is_permanent_ts_error(&wrapped));

        let bad_pw = check_ts_error(
            tsclient_rs::Error::ServerError {
                id: "1028".to_string(),
                server_message: "invalid server password".to_string(),
                extra_message: None,
                failed_permission_id: None,
                failed_permission: None,
            },
            "tsclient connect",
        );
        assert!(is_permanent_ts_error(&bad_pw));

        let invalid_addr = check_ts_error(
            tsclient_rs::Error::InvalidAddress(tsclient_rs::InvalidAddressError::new(
                "127.0.0.1:0",
                "invalid port",
            )),
            "tsclient connect",
        );
        assert!(is_permanent_ts_error(&invalid_addr));

        let transient = check_ts_error(tsclient_rs::Error::ConnectionTimeout, "tsclient connect");
        assert!(!is_permanent_ts_error(&transient));

        let server_stopped = check_ts_error(
            tsclient_rs::Error::Removed(tsclient_rs::RemovedError::new(
                7,
                "server stopped".into(),
                String::new(),
                None,
            )),
            "tsclient connect",
        );
        assert!(!is_permanent_ts_error(&server_stopped));
    }

    #[test]
    fn ban_client_options_converts_seconds_and_rejects_overflow() {
        let perm = build_ban_client_options(0, "").unwrap();
        assert_eq!(perm.duration_ms, None);
        assert_eq!(perm.reason, None);

        let timed = build_ban_client_options(30, "spam").unwrap();
        assert_eq!(timed.duration_ms, Some(30_000));
        assert_eq!(timed.reason.as_deref(), Some("spam"));

        assert!(build_ban_client_options(u64::MAX, "overflow").is_err());
    }

    fn test_channel(id: u64, parent_id: u64, name: &str) -> tsclient_rs::ChannelInfo {
        tsclient_rs::ChannelInfo {
            id,
            parent_id,
            name: name.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn resolve_target_channel_handles_empty_whitespace_and_numeric_ids() {
        let channels = vec![test_channel(1, 0, "Default"), test_channel(42, 0, "Voice")];

        assert_eq!(resolve_target_channel("", &channels, 1), None);
        assert_eq!(resolve_target_channel("   \t\n ", &channels, 1), None);

        assert_eq!(resolve_target_channel("42", &channels, 1), Some(42));
        assert_eq!(resolve_target_channel(" 42 ", &channels, 1), Some(42));
        assert_eq!(resolve_target_channel("42", &channels, 42), None);

        // 频道列表为空时数字 ID 直接透传，非数字无法解析返回 None
        assert_eq!(resolve_target_channel("42", &[], 1), Some(42));
        assert_eq!(resolve_target_channel("42", &[], 42), None);
        assert_eq!(resolve_target_channel("42", &[], 0), Some(42));
        assert_eq!(resolve_target_channel("Voice", &[], 1), None);
    }

    #[test]
    fn resolve_target_channel_falls_back_to_numeric_channel_name_when_id_absent() {
        let channels = vec![
            test_channel(1, 0, "Default"),
            test_channel(10, 0, "404"),
            test_channel(20, 1, "2026"),
        ];

        assert_eq!(resolve_target_channel("404", &channels, 1), Some(10));
        assert_eq!(resolve_target_channel("404", &channels, 10), None);
        assert_eq!(
            resolve_target_channel("Default/2026", &channels, 1),
            Some(20)
        );
        // 若数字 ID 存在，数字 ID 优先于同名频道
        let with_id_collision = vec![
            test_channel(10, 0, "404"),
            test_channel(404, 0, "Actual404"),
        ];
        assert_eq!(
            resolve_target_channel("404", &with_id_collision, 1),
            Some(404)
        );
    }

    #[test]
    fn resolve_target_channel_matches_exact_single_and_nested_names() {
        let channels = vec![
            test_channel(1, 0, "Default"),
            test_channel(2, 0, "Voice"),
            test_channel(3, 2, "Gaming"),
        ];

        assert_eq!(resolve_target_channel("Voice", &channels, 1), Some(2));
        assert_eq!(resolve_target_channel("Gaming", &channels, 1), Some(3));
        assert_eq!(resolve_target_channel("Gaming", &channels, 3), None);
    }

    #[test]
    fn resolve_target_channel_preserves_leading_and_trailing_whitespace_in_names_and_paths() {
        let channels = vec![
            test_channel(1, 0, "Default"),
            test_channel(2, 0, "  Voice"),
            test_channel(3, 0, "Lobby "),
            test_channel(4, 3, " Child "),
        ];

        assert_eq!(resolve_target_channel("  Voice", &channels, 1), Some(2));
        assert_eq!(resolve_target_channel("  voice", &channels, 1), Some(2));
        assert_eq!(resolve_target_channel("Lobby ", &channels, 1), Some(3));
        assert_eq!(
            resolve_target_channel("Lobby / Child ", &channels, 1),
            Some(4)
        );
        assert_eq!(
            resolve_target_channel("/Lobby / child ", &channels, 1),
            Some(4)
        );
        // 缺少真实首尾空格时不应误匹配带空格的频道名
        assert_eq!(resolve_target_channel("Voice", &channels, 1), None);
    }

    #[test]
    fn resolve_target_channel_disambiguates_duplicate_names_and_warns_when_ambiguous() {
        use tracing_subscriber::layer::SubscriberExt;

        let channels = vec![
            test_channel(1, 0, "Lobby"),
            test_channel(2, 0, "Voice"),
            test_channel(3, 2, "Lobby"),
            test_channel(4, 0, "Music"),
            test_channel(5, 4, "Lobby"),
        ];

        // 完整路径精确消歧（含根路径前导 `/`）
        assert_eq!(resolve_target_channel("/Lobby", &channels, 99), Some(1));
        assert_eq!(resolve_target_channel("Voice/Lobby", &channels, 1), Some(3));
        assert_eq!(resolve_target_channel("Music/Lobby", &channels, 1), Some(5));

        // 重名且未提供路径时记录告警并选中服务端先序首个匹配
        let messages = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(WarnEvents(Arc::clone(&messages)));
        let _guard = tracing::subscriber::set_default(subscriber);

        assert_eq!(resolve_target_channel("Lobby", &channels, 99), Some(1));
        let captured = messages.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert!(
            captured[0].contains("Parent/Child"),
            "expected ambiguity hint in warn, got: {}",
            captured[0]
        );
    }

    #[test]
    fn resolve_target_channel_supports_flspeak_escapes_and_leading_slash() {
        let channels = vec![
            test_channel(1, 0, "Voice"),
            test_channel(2, 1, "Squad/1"),
            test_channel(3, 0, "Root"),
            test_channel(4, 3, r"A\B"),
            test_channel(5, 1, "Lobby"),
            test_channel(6, 0, r"Esc\Root/1"),
            test_channel(7, 3, r"Trail\"),
            test_channel(8, 7, "Leaf"),
        ];

        assert_eq!(
            resolve_target_channel(r"Voice/Squad\/1", &channels, 1),
            Some(2)
        );
        assert_eq!(resolve_target_channel(r"Root/A\\B", &channels, 1), Some(4));
        assert_eq!(
            resolve_target_channel("/Voice/Lobby", &channels, 1),
            Some(5)
        );
        assert_eq!(
            resolve_target_channel(r"Esc\\Root\/1", &channels, 1),
            Some(6)
        );
        assert_eq!(
            resolve_target_channel(r"Root/Trail\\/Leaf", &channels, 1),
            Some(8)
        );
    }

    #[test]
    fn resolve_target_channel_supports_case_insensitive_fallback_and_warns_on_missing() {
        use tracing_subscriber::layer::SubscriberExt;

        let channels = vec![
            test_channel(1, 0, "Voice"),
            test_channel(2, 1, "Squad/1"),
            test_channel(3, 0, "Über"),
            test_channel(4, 3, "Café"),
        ];

        assert_eq!(resolve_target_channel("voice", &channels, 99), Some(1));
        assert_eq!(
            resolve_target_channel(r"VOICE/squad\/1", &channels, 1),
            Some(2)
        );
        assert_eq!(resolve_target_channel("über/café", &channels, 1), Some(4));
        assert_eq!(resolve_target_channel("café", &channels, 1), Some(4));

        let messages = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(WarnEvents(Arc::clone(&messages)));
        let _guard = tracing::subscriber::set_default(subscriber);

        assert_eq!(resolve_target_channel("NoSuchChannel", &channels, 1), None);
        assert_eq!(resolve_target_channel("/", &channels, 1), None);
        assert_eq!(resolve_target_channel("999", &channels, 1), None);

        let captured = messages.lock().unwrap();
        assert_eq!(captured.len(), 3);
        assert!(captured
            .iter()
            .all(|msg| msg.contains("configured channel not found")));
    }

    #[test]
    fn resolve_target_channel_handles_malformed_parent_cycles_safely() {
        let channels = vec![
            test_channel(1, 1, "SelfLoop"),
            test_channel(2, 3, "LoopA"),
            test_channel(3, 2, "LoopB"),
            test_channel(4, 3, "ChildOfLoop"),
            test_channel(5, 999, "Orphan"),
        ];

        assert_eq!(resolve_target_channel("SelfLoop", &channels, 99), Some(1));
        assert_eq!(
            resolve_target_channel("LoopA/LoopB/ChildOfLoop", &channels, 99),
            Some(4)
        );
        assert_eq!(resolve_target_channel("/Orphan", &channels, 99), Some(5));
        assert_eq!(resolve_target_channel("Missing/Path", &channels, 99), None);
    }

    #[derive(Clone, Default)]
    struct WarnEvents(Arc<Mutex<Vec<String>>>);

    struct WarnMessageVisitor(Option<String>);

    impl tracing::field::Visit for WarnMessageVisitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = Some(format!("{value:?}"));
            }
        }

        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            if field.name() == "message" {
                self.0 = Some(value.to_string());
            }
        }
    }

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for WarnEvents {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            if *event.metadata().level() == tracing::Level::WARN {
                let mut visitor = WarnMessageVisitor(None);
                event.record(&mut visitor);
                if let Some(msg) = visitor.0 {
                    self.0.lock().unwrap().push(msg);
                }
            }
        }
    }

    #[test]
    fn kicked_event_only_logs_and_defers_disconnect_to_terminal_disconnected_event() {
        use tracing_subscriber::layer::SubscriberExt;

        let messages = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(WarnEvents(Arc::clone(&messages)));
        let _guard = tracing::subscriber::set_default(subscriber);

        for reason_id in [4, 5, 6] {
            let ev = tsclient_rs::KickedEvent {
                reason_id,
                reason_msg: "bye".to_string(),
                invoker_id: 1,
                invoker_name: "Admin".to_string(),
                invoker_uid: "admin-uid".to_string(),
                ban_duration_ms: (reason_id == 6).then_some(60_000),
            };
            handle_kicked_event(&ev);
        }

        let captured = messages.lock().unwrap();
        assert_eq!(captured.len(), 3);
        assert!(
            captured[0].contains("keeping session alive"),
            "unexpected channel kick warn: {}",
            captured[0]
        );
        assert!(
            captured[1].contains("server kicked"),
            "unexpected server kick warn: {}",
            captured[1]
        );
        assert!(
            captured[2].contains("server banned"),
            "unexpected server ban warn: {}",
            captured[2]
        );
    }

    #[test]
    fn disconnected_event_splits_will_reconnect_and_terminal_disconnect() {
        let (tx, mut rx) = broadcast::channel::<TsEvent>(4);
        let (disconnect_tx, disconnect_rx) = watch::channel(false);
        let closing = AtomicBool::new(false);
        let all_channels_subscribed = AtomicBool::new(true);
        let terminal_error = parking_lot::Mutex::new(None);
        let gate = PermissionGate::new(AclConfig::default());
        let catalog = TsGroupCatalog {
            server_groups: vec![TsGroupEntry {
                id: 6,
                name: "Server Admin".to_string(),
                group_type: tsclient_rs::GroupType::Regular as i32,
            }],
            channel_groups: Vec::new(),
            default_channel_admin_group_id: None,
        };
        let admin_caller = CallerIdentity::TeamSpeak {
            uid: "admin-uid",
            server_groups: &[6],
            channel_group_id: 0,
        };
        let handles = EventHandlerHandles {
            tx,
            disconnect_tx,
            closing: Arc::new(closing),
            all_channels_subscribed: Arc::new(all_channels_subscribed),
            last_setup_session: Arc::new(AtomicU64::new(0)),
            gate: Arc::new(gate),
            terminal_disconnect_error: Arc::new(terminal_error),
        };
        handles.gate.sync_ts_groups_for_session(1, catalog.clone());
        assert!(handles.gate.has_admin_override(admin_caller));

        // will_reconnect == true：重置 all_channels_subscribed 并清空组目录，但不广播断线也不置位 disconnect_tx
        let transient = tsclient_rs::DisconnectedEvent {
            error: Some(tsclient_rs::Error::ConnectionTimeout),
            will_reconnect: true,
        };
        handle_disconnected_event(&transient, 1, &handles);
        assert!(!handles.all_channels_subscribed.load(Ordering::Acquire));
        assert!(!handles.gate.has_admin_override(admin_caller));
        // 竞态迟到的 session 1 同步必须被丢弃
        assert!(!handles.gate.sync_ts_groups_for_session(1, catalog.clone()));
        assert!(!handles.gate.has_admin_override(admin_caller));
        assert!(!*disconnect_rx.borrow());
        assert!(rx.try_recv().is_err());
        assert!(handles.terminal_disconnect_error.lock().is_none());

        // will_reconnect == false：重置 all_channels_subscribed、清空组目录、记录终端错误并触发断线信号
        handles
            .all_channels_subscribed
            .store(true, Ordering::Release);
        assert!(handles.gate.sync_ts_groups_for_session(2, catalog));
        assert!(handles.gate.has_admin_override(admin_caller));
        let terminal = tsclient_rs::DisconnectedEvent {
            error: Some(tsclient_rs::Error::Removed(tsclient_rs::RemovedError::new(
                6,
                "spam".into(),
                "Admin".into(),
                Some(60_000),
            ))),
            will_reconnect: false,
        };
        handle_disconnected_event(&terminal, 2, &handles);
        assert!(!handles.all_channels_subscribed.load(Ordering::Acquire));
        assert!(!handles.gate.has_admin_override(admin_caller));
        assert!(*disconnect_rx.borrow());
        assert!(matches!(rx.try_recv(), Ok(TsEvent::Disconnected)));
        assert!(matches!(
            *handles.terminal_disconnect_error.lock(),
            Some(tsclient_rs::Error::Removed(_))
        ));
    }

    #[tokio::test]
    async fn session_setup_runs_idempotently_once_per_incrementing_session() {
        let last_setup_session = AtomicU64::new(0);
        assert!(!claim_session_setup(&last_setup_session, 0));
        // 首次建连占用 session=1
        assert!(claim_session_setup(&last_setup_session, 1));
        // 同 session 的重复 ViewReady 不再重复派发
        assert!(!claim_session_setup(&last_setup_session, 1));

        let runs = Arc::new(AtomicUsize::new(0));
        let seen_sessions = Arc::new(Mutex::new(Vec::new()));

        let spawn_for = |session: u64| {
            let runs = Arc::clone(&runs);
            let seen_sessions = Arc::clone(&seen_sessions);
            spawn_session_setup_if_needed(session, &last_setup_session, move |s| async move {
                runs.fetch_add(1, Ordering::SeqCst);
                seen_sessions.lock().unwrap().push(s);
            })
        };

        // session=1 重复回调：忽略
        assert!(spawn_for(1).is_none());

        // 原地重连进入 session=2：多次触发仅异步执行一次
        let h2 = spawn_for(2).expect("session 2 must trigger async setup once");
        assert!(spawn_for(2).is_none());
        h2.await.unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1);

        // 再次重连进入 session=3：再次执行一次
        let h3 = spawn_for(3).expect("session 3 must trigger async setup once");
        h3.await.unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        assert_eq!(*seen_sessions.lock().unwrap(), vec![2, 3]);
    }

    #[tokio::test]
    async fn session_setup_latch_stays_idempotent_in_flight_and_releases_on_error() {
        let last_setup_session = Arc::new(AtomicU64::new(0));
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let release_inflight = Arc::new(tokio::sync::Notify::new());

        // session=2 在飞期间保持幂等，同 session 并发抢占必须被拒绝
        let latch = Arc::clone(&last_setup_session);
        let notify = Arc::clone(&release_inflight);
        let h2 = spawn_session_setup_if_needed(2, &last_setup_session, move |session| async move {
            let _ = started_tx.send(());
            notify.notified().await;
            release_failed_session_setup(&latch, session);
        })
        .expect("session 2 should claim setup");
        started_rx.await.unwrap();
        assert!(!claim_session_setup(&last_setup_session, 2));

        // 放行在飞任务并显式模拟失败释放：回退为 session-1，允许同一 session=2 再次恢复
        release_inflight.notify_one();
        h2.await.unwrap();
        assert_eq!(last_setup_session.load(Ordering::Acquire), 1);
        assert!(!claim_session_setup(&last_setup_session, 1));
        assert!(claim_session_setup(&last_setup_session, 2));

        // 若更高 session=3 已抢占，旧 session=2 失败释放不得倒退原子值
        assert!(claim_session_setup(&last_setup_session, 3));
        release_failed_session_setup(&last_setup_session, 2);
        assert_eq!(last_setup_session.load(Ordering::Acquire), 3);
        assert!(!claim_session_setup(&last_setup_session, 2));
        assert!(!claim_session_setup(&last_setup_session, 3));
    }

    #[test]
    fn caller_auth_from_view_resolves_complete_snapshot_and_checks_uid() {
        let complete = tsclient_rs::ClientInfo {
            server_groups: Some(vec![6, 9]),
            channel_group_id: Some(42),
            ..test_client_info(7, "Alice", Some("alice-uid"), 3)
        };
        assert_eq!(
            caller_auth_from_view(&complete, "alice-uid")
                .expect("complete view entry should resolve")
                .unwrap(),
            CallerAuthSnapshot {
                uid: "alice-uid".to_string(),
                server_groups: vec![6, 9],
                channel_group_id: 42,
            }
        );

        assert!(caller_auth_from_view(&complete, "different-uid")
            .expect("uid mismatch must fail fast")
            .is_err());

        let missing_cgid = tsclient_rs::ClientInfo {
            server_groups: Some(vec![6]),
            channel_group_id: None,
            ..test_client_info(7, "Alice", Some("alice-uid"), 3)
        };
        assert!(caller_auth_from_view(&missing_cgid, "alice-uid").is_none());

        let missing_groups = tsclient_rs::ClientInfo {
            server_groups: None,
            channel_group_id: Some(42),
            ..test_client_info(7, "Alice", Some("alice-uid"), 3)
        };
        assert!(caller_auth_from_view(&missing_groups, "alice-uid").is_none());
    }

    #[test]
    fn caller_auth_from_clientinfo_parses_groups_and_rejects_uid_mismatch() {
        let info = HashMap::from([
            (
                "client_unique_identifier".to_string(),
                "alice-uid".to_string(),
            ),
            ("client_channel_group_id".to_string(), "8".to_string()),
            ("client_servergroups".to_string(), "6, 9".to_string()),
        ]);
        assert_eq!(
            caller_auth_from_clientinfo(&info, 7, "alice-uid", &[]).unwrap(),
            CallerAuthSnapshot {
                uid: "alice-uid".to_string(),
                server_groups: vec![6, 9],
                channel_group_id: 8,
            }
        );
        assert!(caller_auth_from_clientinfo(&info, 7, "other-uid", &[]).is_err());

        let without_groups = HashMap::from([
            (
                "client_unique_identifier".to_string(),
                "alice-uid".to_string(),
            ),
            ("client_channel_group_id".to_string(), "8".to_string()),
        ]);
        assert_eq!(
            caller_auth_from_clientinfo(&without_groups, 7, "alice-uid", &[6]).unwrap(),
            CallerAuthSnapshot {
                uid: "alice-uid".to_string(),
                server_groups: vec![6],
                channel_group_id: 8,
            }
        );
    }

    #[tokio::test]
    async fn target_auth_uses_view_snapshot_or_falls_back_fail_closed() {
        // 1. 快照含完整 uid + server_groups + channel_group_id：零 IO 直接命中，不触发 RPC 回退
        let cached_complete = tsclient_rs::ClientInfo {
            server_groups: Some(vec![6, 9]),
            channel_group_id: Some(5),
            ..test_client_info(7, "Admin", Some("admin-uid"), 1)
        };
        let fallback_called = AtomicBool::new(false);
        let auth = resolve_target_auth_with(Some(&cached_complete), || async {
            fallback_called.store(true, Ordering::SeqCst);
            Ok(HashMap::new())
        })
        .await
        .unwrap();
        assert_eq!(
            auth,
            CallerAuthSnapshot {
                uid: "admin-uid".to_string(),
                server_groups: vec![6, 9],
                channel_group_id: 5,
            }
        );
        assert!(!fallback_called.load(Ordering::SeqCst));

        // 2. 快照缺少 channel_group_id 或 server_groups：触发 RPC 回退解析全部三项
        let cached_incomplete = tsclient_rs::ClientInfo {
            server_groups: None,
            channel_group_id: Some(5),
            ..test_client_info(7, "Admin", Some("admin-uid"), 1)
        };
        let fallback_called = AtomicBool::new(false);
        let auth = resolve_target_auth_with(Some(&cached_incomplete), || async {
            fallback_called.store(true, Ordering::SeqCst);
            Ok(HashMap::from([
                (
                    "client_unique_identifier".to_string(),
                    "admin-uid".to_string(),
                ),
                ("client_servergroups".to_string(), "6, 12".to_string()),
                ("client_channel_group_id".to_string(), "5".to_string()),
            ]))
        })
        .await
        .unwrap();
        assert!(fallback_called.load(Ordering::SeqCst));
        assert_eq!(
            auth,
            CallerAuthSnapshot {
                uid: "admin-uid".to_string(),
                server_groups: vec![6, 12],
                channel_group_id: 5,
            }
        );

        // 3. clientinfo 中空串 "" 合法解析为空 Vec
        let empty_groups = HashMap::from([
            (
                "client_unique_identifier".to_string(),
                "guest-uid".to_string(),
            ),
            ("client_servergroups".to_string(), String::new()),
            ("client_channel_group_id".to_string(), "8".to_string()),
        ]);
        assert_eq!(
            target_auth_from_clientinfo(&empty_groups).unwrap(),
            CallerAuthSnapshot {
                uid: "guest-uid".to_string(),
                server_groups: Vec::new(),
                channel_group_id: 8,
            }
        );
        assert_eq!(
            parse_client_server_groups(&empty_groups).unwrap(),
            Some(vec![])
        );

        // 4. clientinfo 缺失任一字段（uid / client_servergroups / client_channel_group_id）时 fail-closed 返回 Err
        assert!(target_auth_from_view(&cached_incomplete).is_none());
        let missing_sg = resolve_target_auth_with(Some(&cached_incomplete), || async {
            Ok(HashMap::from([
                (
                    "client_unique_identifier".to_string(),
                    "admin-uid".to_string(),
                ),
                ("client_channel_group_id".to_string(), "5".to_string()),
            ]))
        })
        .await
        .unwrap_err();
        assert!(missing_sg.to_string().contains("client_servergroups"));

        let missing_uid = target_auth_from_clientinfo(&HashMap::from([
            ("client_servergroups".to_string(), "6".to_string()),
            ("client_channel_group_id".to_string(), "5".to_string()),
        ]))
        .unwrap_err();
        assert!(missing_uid.to_string().contains("client_unique_identifier"));

        let missing_cg = target_auth_from_clientinfo(&HashMap::from([
            (
                "client_unique_identifier".to_string(),
                "admin-uid".to_string(),
            ),
            ("client_servergroups".to_string(), "6".to_string()),
        ]))
        .unwrap_err();
        assert!(missing_cg.to_string().contains("client_channel_group_id"));

        // 5. 本地快照缺失且 RPC 报错时按原错误返回
        let rpc_err =
            resolve_target_auth_with(None, || async { Err(anyhow::anyhow!("invalid clientID")) })
                .await
                .unwrap_err();
        assert!(rpc_err.to_string().contains("invalid clientID"));
    }

    #[test]
    fn identity_upgrade_clamps_to_maximum() {
        assert_eq!(next_identity_level(28), Some(29));
    }

    #[test]
    fn identity_upgrade_stops_at_maximum() {
        assert_eq!(next_identity_level(29), None);
    }

    #[test]
    fn identity_upgrade_waits_for_repeated_handshake_timeouts() {
        assert!(!should_upgrade_identity(1));
        assert!(!should_upgrade_identity(2));
        assert!(should_upgrade_identity(3));
    }

    #[test]
    fn identity_write_creates_parent_and_persists_contents() {
        let root = std::env::temp_dir().join(format!("tsclaw-identity-{}", Uuid::new_v4()));
        let path = root.join("nested").join("identity.json");

        write_identity_file(&path, "identity-data").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "identity-data");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn identity_write_reports_directory_creation_error_with_path() {
        let root = std::env::temp_dir().join(format!("tsclaw-identity-{}", Uuid::new_v4()));
        std::fs::write(&root, "not-a-directory").unwrap();
        let path = root.join("identity.json");

        let error = write_identity_file(&path, "identity-data").unwrap_err();

        assert!(error.to_string().contains(&root.display().to_string()));
        std::fs::remove_file(&root).unwrap();
    }

    #[test]
    fn identity_write_reports_file_error_with_path() {
        let root = std::env::temp_dir().join(format!("tsclaw-identity-{}", Uuid::new_v4()));
        let path = root.join("identity.json");
        std::fs::create_dir_all(&path).unwrap();

        let error = write_identity_file(&path, "identity-data").unwrap_err();

        assert!(error.to_string().contains(&path.display().to_string()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn identity_create_reload_and_upgrade_persist_exported_credentials() {
        let root = std::env::temp_dir().join(format!("tsclaw-id-roundtrip-{}", Uuid::new_v4()));
        let path = root.join("identity.json");

        let created = super::TsAdapter::load_or_create_identity(&path, 0).unwrap();
        let saved_raw = std::fs::read_to_string(&path).unwrap();
        assert!(
            !saved_raw.contains("private key redacted"),
            "identity file must store exported credentials, not Display output"
        );
        let parsed = tsclient_rs::identity_from_string(saved_raw.trim()).unwrap();
        assert_eq!(parsed.public_key(), created.public_key());
        assert_eq!(parsed.offset, created.offset);

        let reloaded = super::TsAdapter::load_or_create_identity(&path, 0).unwrap();
        assert_eq!(reloaded.public_key(), created.public_key());
        assert_eq!(reloaded.offset, created.offset);

        let mut upgraded = reloaded;
        let next_level = super::TsAdapter::upgrade_identity_and_save(&mut upgraded, 0, &path)
            .await
            .unwrap();
        assert_eq!(next_level, 5);
        assert!(upgraded.security_level() >= 5);

        let upgraded_raw = std::fs::read_to_string(&path).unwrap();
        assert!(!upgraded_raw.contains("private key redacted"));
        let reloaded_upgraded = super::TsAdapter::load_or_create_identity(&path, 0).unwrap();
        assert_eq!(reloaded_upgraded.public_key(), created.public_key());
        assert_eq!(reloaded_upgraded.offset, upgraded.offset);
        assert!(reloaded_upgraded.security_level() >= 5);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn check_ts_error_logs_failed_permission_details() {
        use tracing_subscriber::layer::SubscriberExt;

        #[derive(Clone, Default)]
        struct ErrorFields(Arc<Mutex<Vec<String>>>);

        struct FieldCollector(String);

        impl tracing::field::Visit for FieldCollector {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!("{}={:?} ", field.name(), value));
            }

            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                self.0.push_str(&format!("{}={} ", field.name(), value));
            }
        }

        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for ErrorFields {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _ctx: tracing_subscriber::layer::Context<'_, S>,
            ) {
                if *event.metadata().level() == tracing::Level::ERROR {
                    let mut visitor = FieldCollector(String::new());
                    event.record(&mut visitor);
                    self.0.lock().unwrap().push(visitor.0);
                }
            }
        }

        let captured = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(ErrorFields(Arc::clone(&captured)));
        let _guard = tracing::subscriber::set_default(subscriber);

        let err = check_ts_error(
            tsclient_rs::Error::ServerError {
                id: "2568".to_string(),
                server_message: "insufficient client permissions".to_string(),
                extra_message: None,
                failed_permission_id: Some(134),
                failed_permission: Some("b_client_ban_create".to_string()),
            },
            "ban_client",
        );
        assert!(is_permanent_ts_error(&err));

        let logs = captured.lock().unwrap();
        assert_eq!(logs.len(), 1);
        assert!(logs[0].contains("134"), "got: {}", logs[0]);
        assert!(logs[0].contains("b_client_ban_create"), "got: {}", logs[0]);
    }

    #[tokio::test]
    async fn connect_returns_none_immediately_when_shutdown_already_cancelled() {
        let shutdown = CancellationToken::new();
        shutdown.cancel();

        let result = super::TsAdapter::connect(
            std::sync::Arc::new(crate::config::AppConfig::default()),
            Arc::new(PermissionGate::new(AclConfig::default())),
            &shutdown,
        )
        .await
        .unwrap();

        assert!(result.is_none());
    }

    #[tokio::test]
    async fn connect_cancels_cleanly_while_waiting_on_handshake() {
        let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = udp.local_addr().unwrap().port();

        let root = std::env::temp_dir().join(format!("tsclaw-connect-cancel-{}", Uuid::new_v4()));
        let identity_file = root.join("identity.json");
        let mut config = crate::config::AppConfig::default();
        config.headless.server_address = "127.0.0.1".to_string();
        config.headless.server_port = port;
        let config = std::sync::Arc::new(config);
        let gate = Arc::new(PermissionGate::new(AclConfig::default()));

        let shutdown = CancellationToken::new();
        let task_shutdown = shutdown.clone();
        let identity_for_task = identity_file.clone();
        let handle = tokio::spawn(async move {
            super::TsAdapter::connect_with_identity_path(
                config,
                gate,
                &identity_for_task,
                &task_shutdown,
            )
            .await
        });

        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(!handle.is_finished());

        shutdown.cancel();
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), handle)
            .await
            .expect("connect must cancel promptly without waiting for full handshake timeout")
            .unwrap()
            .unwrap();
        assert!(outcome.is_none());

        drop(udp);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
