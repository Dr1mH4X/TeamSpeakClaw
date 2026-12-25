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
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::adapter::headless::TsAdapter;
use crate::adapter::im::ConnectorRegistry;
use crate::adapter::reconnect::join_or_abort;
use crate::config::AppConfig;
use crate::llm::LlmEngine;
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
    pub(crate) ui: Ui,
}

impl RouterContext {
    pub(crate) fn new(
        config: Arc<AppConfig>,
        gate: Arc<PermissionGate>,
        llm: Arc<LlmEngine>,
        registry: Arc<ToolRegistry>,
        voice_audio: VoiceAudioHandles,
        ui: Ui,
    ) -> Self {
        Self {
            config,
            gate,
            llm,
            registry,
            voice_audio,
            ui,
        }
    }
}

pub(crate) async fn run_routers(
    context: RouterContext,
    adapter: Arc<TsAdapter>,
    ts_router: EventRouter,
    connectors: Option<Arc<ConnectorRegistry>>,
    shutdown: CancellationToken,
) -> Result<RouterExit> {
    let RouterContext {
        config,
        gate,
        llm,
        registry,
        voice_audio: _,
        ui,
    } = context;
    let im_connector_count = connectors.as_ref().map_or(0, |reg| reg.len());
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
    let im_shutdown = shutdown.child_token();
    let im_handle: Option<JoinHandle<()>> = connectors.map(|connectors| {
        let im_router = ImRouter::new(config, connectors, gate, llm, registry, Some(adapter), ui);
        let child_shutdown = im_shutdown.clone();
        tokio::spawn(async move {
            im_router.run(child_shutdown).await;
        })
    });

    run_ts_with_isolated_im(ts_router_run, im_handle, im_shutdown, shutdown).await
}

/// 驱动 TeamSpeak 主路由并隔离可选 IM 路由任务：IM 任务提前结束不会中断 TS 会话，
/// 仅当 TS 会话退出或根取消令牌触发时才统一收尾 IM 路由任务。
async fn run_ts_with_isolated_im<TsFuture>(
    ts_router_run: TsFuture,
    mut im_handle: Option<JoinHandle<()>>,
    im_shutdown: CancellationToken,
    shutdown: CancellationToken,
) -> Result<RouterExit>
where
    TsFuture: Future<Output = Result<()>>,
{
    tokio::pin!(ts_router_run);
    let outcome = tokio::select! {
        biased;
        _ = shutdown.cancelled() => Ok(RouterExit::Shutdown),
        res = &mut ts_router_run => map_ts_router_result(res),
    };

    im_shutdown.cancel();
    if let Some(ref mut handle) = im_handle {
        if let Err(err) = join_or_abort(handle, "IM router", IM_ROUTER_SHUTDOWN_TIMEOUT).await {
            warn!("Failed to stop IM router cleanly: {err}");
        }
    }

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
        let mut router = Box::pin(async {});

        let outcome =
            wait_for_ready_or_router(pending::<()>(), router.as_mut(), &CancellationToken::new())
                .await;

        assert!(matches!(outcome, ReadyWait::Router(())));
    }

    #[tokio::test]
    async fn shutdown_interrupts_stalled_ready_query() {
        let mut router = Box::pin(pending::<()>());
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
}
