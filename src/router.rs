mod im_router;
mod trigger;
mod ts_router;
mod turn;
mod unified;
mod voice_feedback;
mod voice_router;
mod voice_turns;

pub use im_router::ImRouter;
pub use trigger::{resolve_ts_inbound, strip_trigger_prefix};
pub use ts_router::EventRouter;
pub use unified::{ReplyPolicy, UnifiedInboundEvent};
pub use voice_router::{VoiceRouter, VoiceRouterHandles};

pub(crate) use turn::{
    ts_caller_admission_uid, ts_caller_clid_uid, ts_caller_session_uid, TurnError, TurnInput,
    TurnPermit, TurnRequest, TurnSession, TurnSink,
};

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::adapter::headless::TsAdapter;
use crate::adapter::im::{ConnectorEntry, ConnectorRegistry, ImInboundEvent};
use crate::adapter::reconnect::join_or_abort;
use crate::config::AppConfig;
use crate::llm::LlmEngine;
use crate::memory::{MemoryStore, PlatformKey};
use crate::permission::PermissionGate;
use crate::tools::{ToolRegistry, VoiceAudioHandles};
use crate::ui::Ui;

const IM_ROUTER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouterExit {
    Shutdown,
    TeamSpeakDisconnected,
}

#[derive(Clone)]
pub(crate) struct RouterContext {
    pub(crate) config: Arc<AppConfig>,
    pub(crate) gate: Arc<PermissionGate>,
    pub(crate) llm: Arc<LlmEngine>,
    pub(crate) registry: Arc<ToolRegistry>,
    pub(crate) voice_audio: VoiceAudioHandles,
    pub(crate) memory: Option<Arc<MemoryStore>>,
    pub(crate) ui: Ui,
}

impl RouterContext {
    pub(crate) fn new(
        config: Arc<AppConfig>,
        gate: Arc<PermissionGate>,
        llm: Arc<LlmEngine>,
        registry: Arc<ToolRegistry>,
        voice_audio: VoiceAudioHandles,
        memory: Option<Arc<MemoryStore>>,
        ui: Ui,
    ) -> Self {
        Self {
            config,
            gate,
            llm,
            registry,
            voice_audio,
            memory,
            ui,
        }
    }
}

/// 组装回合可选运行期附加字段：启用定时提醒时注入本地当前时间，启用记忆存储时渲染热记忆段落。
pub(crate) async fn build_turn_extras(
    config: &AppConfig,
    memory: Option<&Arc<MemoryStore>>,
    caller_key: Option<&PlatformKey>,
) -> (Option<String>, Option<String>) {
    let local_now = config
        .schedule
        .enabled
        .then(crate::prompt::context::format_local_now);
    let hot_memory = match memory {
        Some(store) => {
            let rendered = store.render_hot_context(caller_key).await;
            (!rendered.is_empty()).then_some(rendered)
        }
        None => None,
    };
    (local_now, hot_memory)
}

/// 启动阶段预订阅完成的 IM 路由输入句柄，保证连接器事件流在主路由就绪前不丢失且停机令牌归属当前会话。
pub(crate) struct ImRouterHandles {
    pub(crate) connectors: Arc<ConnectorRegistry>,
    pub(crate) subscriptions: Vec<(ConnectorEntry, broadcast::Receiver<ImInboundEvent>)>,
    pub(crate) shutdown: CancellationToken,
}

pub(crate) async fn run_routers(
    context: RouterContext,
    adapter: Arc<TsAdapter>,
    ts_router: EventRouter,
    im: Option<ImRouterHandles>,
    shutdown: CancellationToken,
) -> Result<RouterExit> {
    let RouterContext {
        config,
        gate,
        llm,
        registry,
        voice_audio: _,
        memory,
        ui,
    } = context;
    let im_connector_count = im.as_ref().map_or(0, |handles| handles.connectors.len());
    if im_connector_count == 0 {
        info!("No IM connectors enabled, running in TeamSpeak-only mode");
    }

    let ts_router_run = ts_router.run();
    tokio::pin!(ts_router_run);
    let bot_clid = adapter.get_bot_clid();
    let bot_ctx = match wait_for_ready_or_router(
        describe_bot(&adapter, bot_clid, im_connector_count),
        ts_router_run.as_mut(),
        &shutdown,
    )
    .await
    {
        ReadyWait::Ready(context) => context,
        ReadyWait::Router(result) => return map_ts_router_result(result),
        ReadyWait::Shutdown => return Ok(RouterExit::Shutdown),
    };
    info!("{bot_ctx}");
    ui.listening("receiving messages");

    // IM 路由在独立子任务运行，其内部连接器异常或通道关闭绝不中断 TeamSpeak 主会话。
    let (im_shutdown, im_handle) = match im {
        Some(im) => {
            let im_router_shutdown = im.shutdown.child_token();
            let im_router = ImRouter::new(
                config,
                im.connectors,
                gate,
                llm,
                registry,
                Some(adapter),
                ui,
            )
            .with_memory(memory);
            let child_shutdown = im_router_shutdown.clone();
            let subscriptions = im.subscriptions;
            let handle = tokio::spawn(async move {
                im_router
                    .run_with_subscriptions(subscriptions, child_shutdown)
                    .await;
            });
            (im_router_shutdown, Some(handle))
        }
        None => (shutdown.child_token(), None),
    };

    run_ts_with_isolated_im(ts_router_run, im_handle, im_shutdown, shutdown).await
}

/// 保护独立 IM 路由任务：即使外层 `run_routers` future 在 headless 故障等路径被 `select!` 提前丢弃，
/// 也会立即取消其令牌并 `abort()` 后台任务，防止僵尸 `ImRouter` 跨重连泄漏。
struct ImTaskGuard {
    shutdown: CancellationToken,
    handle: Option<JoinHandle<()>>,
}

impl ImTaskGuard {
    fn new(shutdown: CancellationToken, handle: Option<JoinHandle<()>>) -> Self {
        Self { shutdown, handle }
    }

    async fn finish(mut self) {
        self.shutdown.cancel();
        if let Some(mut handle) = self.handle.take() {
            if let Err(err) =
                join_or_abort(&mut handle, "IM router", IM_ROUTER_SHUTDOWN_TIMEOUT).await
            {
                warn!("Failed to stop IM router cleanly: {err}");
            }
        }
    }
}

impl Drop for ImTaskGuard {
    fn drop(&mut self) {
        self.shutdown.cancel();
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

/// 驱动 TeamSpeak 主路由并隔离可选 IM 路由任务：IM 任务提前结束不会中断 TS 会话，
/// 仅当 TS 会话退出或根取消令牌触发时才统一收尾 IM 路由任务。
async fn run_ts_with_isolated_im<TsFuture>(
    ts_router_run: TsFuture,
    im_handle: Option<JoinHandle<()>>,
    im_shutdown: CancellationToken,
    shutdown: CancellationToken,
) -> Result<RouterExit>
where
    TsFuture: Future<Output = Result<()>>,
{
    let im_guard = ImTaskGuard::new(im_shutdown, im_handle);
    tokio::pin!(ts_router_run);
    let outcome = tokio::select! {
        biased;
        _ = shutdown.cancelled() => Ok(RouterExit::Shutdown),
        res = &mut ts_router_run => map_ts_router_result(res),
    };

    im_guard.finish().await;

    outcome
}

enum ReadyWait<T, R> {
    Ready(T),
    Router(R),
    Shutdown,
}

async fn wait_for_ready_or_router<ReadyFuture, RouterFuture>(
    ready: ReadyFuture,
    mut router: Pin<&mut RouterFuture>,
    shutdown: &CancellationToken,
) -> ReadyWait<ReadyFuture::Output, RouterFuture::Output>
where
    ReadyFuture: Future,
    RouterFuture: Future,
{
    tokio::pin!(ready);
    tokio::select! {
        biased;
        _ = shutdown.cancelled() => ReadyWait::Shutdown,
        result = router.as_mut() => ReadyWait::Router(result),
        result = &mut ready => ReadyWait::Ready(result),
    }
}

async fn describe_bot(adapter: &TsAdapter, bot_clid: u32, im_connector_count: usize) -> String {
    let event_sources = if im_connector_count > 0 {
        format!("TeamSpeak + {im_connector_count} IM connector(s)")
    } else {
        "TeamSpeak".to_string()
    };

    match adapter.list_clients().await {
        Ok(clients) => {
            if let Some(bot) = clients
                .iter()
                .find(|client| u32::try_from(client.id).ok() == Some(bot_clid))
            {
                format!(
                    "Bot ready: {}({})[{}]. Listening for {event_sources} events.",
                    bot.nickname, bot.id, bot.channel_id
                )
            } else {
                format!("Bot ready (clid={bot_clid}). Listening for {event_sources} events.")
            }
        }
        Err(_) => format!("Bot ready (clid={bot_clid}). Listening for {event_sources} events."),
    }
}

fn map_ts_router_result(res: Result<()>) -> Result<RouterExit> {
    match res {
        Ok(()) => {
            warn!("TeamSpeak connection lost");
            Ok(RouterExit::TeamSpeakDisconnected)
        }
        Err(e) => {
            error!("TS Event router exited with error: {}", e);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::pending;

    #[test]
    fn disconnected_router_has_explicit_exit_reason() {
        assert_eq!(
            map_ts_router_result(Ok(())).unwrap(),
            RouterExit::TeamSpeakDisconnected
        );
    }

    #[tokio::test]
    async fn router_exit_interrupts_stalled_ready_query() {
        let mut router = std::pin::pin!(async {});

        let outcome =
            wait_for_ready_or_router(pending::<()>(), router.as_mut(), &CancellationToken::new())
                .await;

        assert!(matches!(outcome, ReadyWait::Router(())));
    }

    #[tokio::test]
    async fn shutdown_interrupts_stalled_ready_query() {
        let mut router = std::pin::pin!(pending::<()>());
        let shutdown = CancellationToken::new();
        shutdown.cancel();

        let outcome = wait_for_ready_or_router(pending::<()>(), router.as_mut(), &shutdown).await;

        assert!(matches!(outcome, ReadyWait::Shutdown));
    }

    #[tokio::test]
    async fn im_router_exit_or_panic_never_interrupts_teamspeak_session() {
        let shutdown = CancellationToken::new();
        let im_shutdown = shutdown.child_token();

        // 模拟 IM 路由任务异常提前退出（或 panic）
        let failing_im = tokio::spawn(async {
            panic!("simulated IM connector failure");
        });

        let (ts_done_tx, ts_done_rx) = tokio::sync::oneshot::channel::<()>();
        let ts_router = async move {
            let _ = ts_done_rx.await;
            Ok(())
        };

        let mut session = tokio::spawn(run_ts_with_isolated_im(
            ts_router,
            Some(failing_im),
            im_shutdown,
            shutdown.clone(),
        ));

        // 即使 IM 任务已经崩溃退出，TS 会话仍然保持运行
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            !session.is_finished(),
            "IM connector failure must never interrupt TeamSpeak session"
        );

        // 仅当 TS 主动结束时会话才退出
        ts_done_tx.send(()).unwrap();
        let exit = (&mut session).await.unwrap().unwrap();
        assert_eq!(exit, RouterExit::TeamSpeakDisconnected);
    }

    #[tokio::test]
    async fn dropping_isolated_session_cancels_and_aborts_im_router_task() {
        let shutdown = CancellationToken::new();
        let im_shutdown = shutdown.child_token();

        let im_handle = tokio::spawn(pending::<()>());
        let abort_check = im_handle.abort_handle();

        {
            let session_fut = run_ts_with_isolated_im(
                pending::<Result<()>>(),
                Some(im_handle),
                im_shutdown.clone(),
                shutdown.clone(),
            );
            tokio::pin!(session_fut);

            // 模拟外层 select! 因 headless 故障提前放弃路由 future
            tokio::select! {
                biased;
                _ = &mut session_fut => panic!("pending session should not resolve"),
                _ = tokio::task::yield_now() => {}
            }
        }

        tokio::task::yield_now().await;
        assert!(
            im_shutdown.is_cancelled(),
            "dropping isolated session must cancel IM router shutdown token"
        );
        assert!(
            abort_check.is_finished(),
            "dropping isolated session must abort IM router task instead of leaking it"
        );
    }

    #[tokio::test]
    async fn build_turn_extras_gates_time_and_hot_memory_on_feature_flags() {
        let mut config = AppConfig::default();
        let (now_off, mem_off) = build_turn_extras(&config, None, None).await;
        assert!(now_off.is_none());
        assert!(mem_off.is_none());

        config.schedule.enabled = true;
        let dir = std::env::temp_dir().join(format!("tsc-router-extras-{}", uuid::Uuid::new_v4()));
        let store = Arc::new(MemoryStore::open(dir.clone()).await.unwrap());

        // Empty store still yields None for memory while schedule injects Now:
        let (now_on, mem_empty) = build_turn_extras(&config, Some(&store), None).await;
        assert!(now_on.as_deref().is_some_and(|s| s.starts_with("Now: ")));
        assert!(mem_empty.is_none());

        // Populated channel + speaker profile injects hot memory
        store.save_channel("- Friday raid").await.unwrap();
        let key = PlatformKey::for_ts("alice-uid").unwrap();
        store
            .save_profile(Some(&key), "Alice", None, "- Prefers Rust")
            .await
            .unwrap();
        let (now_on, mem_hot) = build_turn_extras(&config, Some(&store), Some(&key)).await;
        assert!(now_on.as_deref().is_some_and(|s| s.starts_with("Now: ")));
        let hot = mem_hot.expect("hot memory must render when populated");
        assert!(hot.contains("Friday raid"), "{hot}");
        assert!(hot.contains("Prefers Rust"), "{hot}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
