pub(crate) mod lifecycle;
pub(crate) mod reconnect;

pub mod headless;
pub mod napcat;

use headless::{wakeword::WakewordModels, TsAdapter, TsEvent};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, warn};

use crate::adapter::lifecycle::{
    retry_after_failure, FailureKind, ReconnectState, RetryAction, SessionCompletion,
};
use crate::adapter::reconnect::wait_with_timeout;
use crate::config::AppConfig;
use crate::llm::LlmEngine;
use crate::permission::PermissionGate;
use crate::router::{EventRouter, RouterContext, RouterExit};
use crate::tools::ToolRegistry;
use crate::ui::Ui;

const COMPONENT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// 连接前的唤醒模型加载：`[headless.wakeword]` 启用时缺文件或模型非法直接返回 Err，
/// 不进入连接与重连循环
fn load_wakeword_models(config: &AppConfig) -> Result<Option<Arc<WakewordModels>>> {
    if !config.headless.wakeword.enabled {
        return Ok(None);
    }
    Ok(Some(headless::wakeword::load_models(
        &config.headless.wakeword,
    )?))
}

/// 一次 TeamSpeak 连接尝试的产物：连接与主订阅就绪，或按类别上报失败。
enum ConnectOutcome {
    /// 连接已建立且主订阅已取出，可以进入会话运行。
    Connected {
        adapter: Arc<TsAdapter>,
        event_rx: broadcast::Receiver<TsEvent>,
        disconnect_rx: watch::Receiver<bool>,
    },
    /// 连接或订阅取出失败，交给唯一的失败决策点。
    Failed {
        kind: FailureKind,
        failure: anyhow::Error,
    },
    /// 等待连接期间根取消令牌触发。
    Shutdown,
}

/// 一次连接尝试：建立 TeamSpeak 连接并取出主订阅。失败只上报事件，不做重试决策。
async fn connect_ts(
    config: Arc<AppConfig>,
    shutdown: &CancellationToken,
    ui: &Ui,
) -> ConnectOutcome {
    ui.ts_connecting();
    let phase = ui.phase("Server", "connecting");
    let connection = tokio::select! {
        biased;
        _ = shutdown.cancelled() => return ConnectOutcome::Shutdown,
        result = TsAdapter::connect(config) => result,
    };

    let adapter = match connection {
        Ok(adapter) => adapter,
        Err(error) => {
            phase.fail(format!("failed · {error}"));
            return ConnectOutcome::Failed {
                kind: FailureKind::Connection,
                failure: error,
            };
        }
    };

    let subscriptions = match adapter.take_main_subscriptions() {
        Ok(subscriptions) => subscriptions,
        Err(error) => {
            // 已建立连接但订阅取出失败：先断开避免泄漏，再走统一重连计数
            warn!("Failed to take TS subscriptions: {error}");
            disconnect_adapter(&adapter).await;
            phase.fail(format!("subscription failed · {error}"));
            return ConnectOutcome::Failed {
                kind: FailureKind::Subscription,
                failure: error,
            };
        }
    };

    let (event_rx, disconnect_rx) = subscriptions;
    ui.ts_connected();
    phase.ok(format!("connected · clid {}", adapter.get_bot_clid()));
    ConnectOutcome::Connected {
        adapter,
        event_rx,
        disconnect_rx,
    }
}

fn format_terminal_disconnect_error(cause: Option<tsclient_rs::Error>) -> anyhow::Error {
    match cause {
        Some(err) => anyhow::anyhow!("TeamSpeak session terminated permanently: {err}"),
        None => anyhow::anyhow!("TeamSpeak session terminated permanently"),
    }
}

pub async fn run(
    config: Arc<AppConfig>,
    gate: Arc<PermissionGate>,
    registry: Arc<ToolRegistry>,
    llm: Arc<LlmEngine>,
    shutdown: CancellationToken,
    voice_audio: crate::tools::VoiceAudioHandles,
    ui: Ui,
) -> Result<()> {
    let wakeword_models = if config.headless.wakeword.enabled {
        let phase = ui.phase("wakeword", "loading");
        match load_wakeword_models(&config) {
            Ok(models) => {
                drop(phase);
                models
            }
            Err(error) => {
                phase.fail(format!("failed · {error}"));
                return Err(error);
            }
        }
    } else {
        load_wakeword_models(&config)?
    };

    let mut reconnect = ReconnectState::default();
    let context = RouterContext::new(config, gate, llm, registry, voice_audio.clone(), ui.clone());

    loop {
        // 连接阶段的失败与运行阶段的结果都汇成 (类别, 失败原因)，
        // 由唯一的决策点完成记账、日志与等待。
        let (kind, failure) = match connect_ts(context.config.clone(), &shutdown, &ui).await {
            ConnectOutcome::Shutdown => return Ok(()),
            ConnectOutcome::Failed { kind, failure } => {
                if headless::is_permanent_ts_error(&failure) {
                    error!(
                        "TeamSpeak connection rejected permanently; exiting without retry: {failure}"
                    );
                    return Err(failure);
                }
                ui.reconnect_started();
                (kind, failure)
            }
            ConnectOutcome::Connected {
                adapter,
                event_rx,
                disconnect_rx,
            } => {
                let adapter_ref = Arc::clone(&adapter);
                let session = run_connected_session(
                    context.clone(),
                    adapter,
                    event_rx,
                    disconnect_rx,
                    shutdown.clone(),
                    voice_audio.clone(),
                    wakeword_models.clone(),
                )
                .await;

                let SessionCompletion {
                    entered_running,
                    result,
                } = session;
                if entered_running {
                    reconnect.record_session_started();
                }

                match result {
                    Ok(RouterExit::Shutdown) => return Ok(()),
                    Ok(RouterExit::TeamSpeakDisconnected) => {
                        if shutdown.is_cancelled() {
                            return Ok(());
                        }
                        let reason = format_terminal_disconnect_error(
                            adapter_ref.terminal_disconnect_error(),
                        );
                        error!("{reason}; exiting without outer reconnect");
                        return Err(reason);
                    }
                    Err(error) => {
                        if headless::is_permanent_ts_error(&error) {
                            error!(
                                "TeamSpeak session hit permanent failure; exiting without retry: {error}"
                            );
                            return Err(error);
                        }
                        if !shutdown.is_cancelled() {
                            ui.reconnect_started();
                        }
                        if entered_running {
                            warn!("Running session failed: {error}; reconnecting");
                            (FailureKind::Running, error)
                        } else {
                            warn!("Session initialization failed: {error}; retrying");
                            (FailureKind::Initialization, error)
                        }
                    }
                }
            }
        };

        match retry_after_failure(&mut reconnect, kind, failure, &shutdown).await {
            Ok(RetryAction::ContinueLoop) => {}
            Ok(RetryAction::Shutdown) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

async fn run_connected_session(
    context: RouterContext,
    adapter: Arc<TsAdapter>,
    event_rx: broadcast::Receiver<TsEvent>,
    mut disconnect_rx: watch::Receiver<bool>,
    shutdown: CancellationToken,
    voice_audio: crate::tools::VoiceAudioHandles,
    wakeword_models: Option<Arc<WakewordModels>>,
) -> SessionCompletion {
    let ui = context.ui.clone();
    let napcat_enabled = context.config.napcat.enabled;
    if napcat_enabled {
        ui.nc_connecting();
    } else {
        ui.nc_disabled();
    }
    let mut nc_phase = napcat_enabled.then(|| ui.phase("NapCat", "connecting"));
    let napcat_shutdown = shutdown.child_token();
    let nc_adapter = match wait_for_initialization(
        napcat::ws::connect_if_enabled(context.config.clone(), napcat_shutdown.clone()),
        &mut disconnect_rx,
        &shutdown,
    )
    .await
    {
        Ok(InitializationWait::Completed(Ok(adapter))) => {
            if let Some(nc_adapter) = &adapter {
                ui.nc_connected();
                if let Some(phase) = nc_phase.take() {
                    phase.ok(format!("connected · QQ {}", nc_adapter.get_self_id()));
                }
            } else {
                ui.nc_disabled();
                if let Some(phase) = nc_phase.take() {
                    phase.ok("disabled");
                }
            }
            adapter
        }
        Ok(InitializationWait::Completed(Err(error))) => {
            ui.nc_down();
            if let Some(phase) = nc_phase.take() {
                phase.fail(format!("failed · {error}"));
            }
            napcat_shutdown.cancel();
            disconnect_adapter(&adapter).await;
            return SessionCompletion::initialization(Err(error));
        }
        Ok(InitializationWait::Shutdown) => {
            napcat_shutdown.cancel();
            disconnect_adapter(&adapter).await;
            return SessionCompletion::initialization(Ok(RouterExit::Shutdown));
        }
        Ok(InitializationWait::Disconnected) => {
            ui.nc_down();
            if let Some(phase) = nc_phase.take() {
                phase.fail("disconnected");
            }
            napcat_shutdown.cancel();
            disconnect_adapter(&adapter).await;
            return SessionCompletion::initialization(Ok(RouterExit::TeamSpeakDisconnected));
        }
        Err(error) => {
            ui.nc_down();
            if let Some(phase) = nc_phase.take() {
                phase.fail(format!("failed · {error}"));
            }
            napcat_shutdown.cancel();
            disconnect_adapter(&adapter).await;
            return SessionCompletion::initialization(Err(error));
        }
    };

    let voice_bridge_state = lifecycle::BridgeReadiness::default();
    let ts_router = EventRouter::new_with_clients(
        context.clone(),
        adapter.clone(),
        event_rx,
        disconnect_rx,
        nc_adapter.clone(),
        voice_bridge_state.clone(),
    );

    let voice_enabled = headless::voice_features_enabled(&context.config);
    if voice_enabled {
        ui.voice_connecting();
    } else {
        ui.voice_disabled();
    }
    let mut voice_phase = voice_enabled.then(|| ui.phase("voice", "starting"));
    let mut status_tasks: Vec<JoinHandle<()>> = Vec::new();
    if voice_enabled {
        status_tasks.push(tokio::spawn(observe_voice_bridge(
            ui.clone(),
            voice_bridge_state.clone(),
        )));
    }
    if let Some(nc_adapter) = &nc_adapter {
        status_tasks.push(tokio::spawn(observe_napcat_connection(
            ui.clone(),
            nc_adapter.connection_state(),
        )));
    }
    let headless_runtime = match headless::Runtime::start(
        context.config.clone(),
        context.gate.clone(),
        context.llm.clone(),
        context.registry.clone(),
        headless::HeadlessStartHandles {
            ts_adapter: adapter.clone(),
            bridge_state: voice_bridge_state,
            voice_audio,
            wakeword_models,
            ui: ui.clone(),
        },
    )
    .await
    {
        Ok(runtime) => {
            if let Some(phase) = voice_phase.take() {
                drop(phase);
            }
            runtime
        }
        Err(error) => {
            stop_status_tasks(&mut status_tasks).await;
            ui.voice_down();
            if let Some(phase) = voice_phase.take() {
                phase.fail(format!("failed · {error}"));
            }
            error!("Headless runtime failed to start: {error}");
            napcat_shutdown.cancel();
            disconnect_adapter(&adapter).await;
            return SessionCompletion::initialization(Err(error));
        }
    };

    // 路由期间同时观察 NapCat supervisor 与 headless 组件的异常退出
    let nc_supervisor_status = nc_adapter
        .as_ref()
        .map(|adapter| adapter.supervisor_status());
    let routers = crate::router::run_routers(
        context,
        adapter.clone(),
        ts_router,
        nc_adapter.clone(),
        shutdown,
    );
    tokio::pin!(routers);

    let result = tokio::select! {
        biased;
        result = &mut routers => result,
        nc_exit = wait_nc_supervisor_failure(nc_supervisor_status) => {
            warn!("NapCat supervisor exited unexpectedly ({nc_exit:?}); ending session to trigger reconnection");
            Err(anyhow::anyhow!("NapCat supervisor exited unexpectedly ({nc_exit:?})"))
        }
        component = wait_headless_failure(headless_runtime.failure_receiver()) => {
            error!("Headless component {component} failed; ending session to trigger reconnection");
            Err(anyhow::anyhow!("headless component {component} failed"))
        }
    };

    stop_status_tasks(&mut status_tasks).await;
    shutdown_napcat(nc_adapter.as_deref(), &napcat_shutdown).await;
    headless_runtime.shutdown().await;
    disconnect_adapter(&adapter).await;
    if napcat_enabled {
        ui.nc_down();
    } else {
        ui.nc_disabled();
    }
    if voice_enabled {
        ui.voice_down();
    } else {
        ui.voice_disabled();
    }

    SessionCompletion::running(result)
}

async fn observe_voice_bridge(ui: Ui, readiness: lifecycle::BridgeReadiness) {
    let mut ready = readiness.ready_receiver();
    loop {
        if *ready.borrow_and_update() {
            ui.voice_connected();
        } else if readiness.has_been_ready() {
            ui.voice_down();
        }
        if ready.changed().await.is_err() {
            break;
        }
    }
}

async fn observe_napcat_connection(
    ui: Ui,
    mut state: watch::Receiver<napcat::NapCatConnectionState>,
) {
    loop {
        match *state.borrow_and_update() {
            napcat::NapCatConnectionState::Connected => ui.nc_connected(),
            napcat::NapCatConnectionState::Reconnecting => ui.nc_reconnecting(),
            napcat::NapCatConnectionState::Down => ui.nc_down(),
        }
        if state.changed().await.is_err() {
            break;
        }
    }
}

async fn stop_status_tasks(tasks: &mut Vec<JoinHandle<()>>) {
    for task in tasks.drain(..) {
        task.abort();
        let _ = task.await;
    }
}

/// 等待 NapCat supervisor 异常退出信号；NapCat 禁用时永不触发
async fn wait_nc_supervisor_failure(
    status: Option<watch::Receiver<Option<napcat::ConnectionExit>>>,
) -> napcat::ConnectionExit {
    let Some(mut status) = status else {
        return std::future::pending::<napcat::ConnectionExit>().await;
    };
    loop {
        if let Some(exit) = *status.borrow() {
            return exit;
        }
        match status.changed().await {
            Ok(()) => {}
            // 通道关闭（sender 随 adapter 销毁）视为异常退出，fail-closed
            Err(_) => return napcat::ConnectionExit::Disconnected,
        }
    }
}

/// 等待 headless 组件失败信号；正常状态或通道关闭视为无失败
async fn wait_headless_failure(mut status: watch::Receiver<Option<&'static str>>) -> &'static str {
    loop {
        if let Some(component) = *status.borrow() {
            return component;
        }
        match status.changed().await {
            Ok(()) => {}
            Err(_) => return "headless runtime",
        }
    }
}

enum InitializationWait<T> {
    Completed(T),
    Shutdown,
    Disconnected,
}

async fn wait_for_initialization<F, T>(
    future: F,
    disconnect_rx: &mut watch::Receiver<bool>,
    shutdown: &CancellationToken,
) -> Result<InitializationWait<T>>
where
    F: Future<Output = T>,
{
    tokio::pin!(future);

    loop {
        if *disconnect_rx.borrow() {
            return Ok(InitializationWait::Disconnected);
        }

        tokio::select! {
            biased;
            _ = shutdown.cancelled() => return Ok(InitializationWait::Shutdown),
            changed = disconnect_rx.changed() => {
                changed.map_err(|_| anyhow::anyhow!("TS connection state stream closed during initialization"))?;
                if *disconnect_rx.borrow_and_update() {
                    return Ok(InitializationWait::Disconnected);
                }
            }
            output = &mut future => return Ok(InitializationWait::Completed(output)),
        }
    }
}

async fn shutdown_napcat(adapter: Option<&napcat::NapCatAdapter>, shutdown: &CancellationToken) {
    shutdown.cancel();
    let Some(adapter) = adapter else {
        return;
    };

    if wait_with_timeout(adapter.shutdown(), COMPONENT_SHUTDOWN_TIMEOUT)
        .await
        .is_none()
    {
        warn!(
            timeout_secs = COMPONENT_SHUTDOWN_TIMEOUT.as_secs(),
            "Timed out while shutting down NapCat adapter"
        );
    }
}

async fn disconnect_adapter(adapter: &TsAdapter) {
    match wait_with_timeout(adapter.quit(), COMPONENT_SHUTDOWN_TIMEOUT).await {
        Some(Ok(())) => {}
        Some(Err(error)) => {
            error!("Failed to send quit command: {error}");
        }
        None => {
            warn!(
                timeout_secs = COMPONENT_SHUTDOWN_TIMEOUT.as_secs(),
                "Timed out while disconnecting TeamSpeak adapter"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        format_terminal_disconnect_error, load_wakeword_models, wait_for_initialization,
        wait_headless_failure, wait_nc_supervisor_failure, wait_with_timeout, InitializationWait,
    };
    use crate::adapter::napcat::ConnectionExit;
    use crate::config::AppConfig;
    use std::future::pending;
    use std::time::Duration;
    use tokio::sync::watch;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn initialization_observes_disconnect_before_first_poll() {
        let (disconnect_tx, mut disconnect_rx) = watch::channel(false);
        disconnect_tx.send_replace(true);

        let outcome = wait_for_initialization(
            pending::<()>(),
            &mut disconnect_rx,
            &CancellationToken::new(),
        )
        .await
        .unwrap();

        assert!(matches!(outcome, InitializationWait::Disconnected));
    }

    #[tokio::test]
    async fn initialization_observes_root_shutdown() {
        let (_disconnect_tx, mut disconnect_rx) = watch::channel(false);
        let shutdown = CancellationToken::new();
        shutdown.cancel();

        let outcome = wait_for_initialization(pending::<()>(), &mut disconnect_rx, &shutdown)
            .await
            .unwrap();

        assert!(matches!(outcome, InitializationWait::Shutdown));
    }

    #[test]
    fn wakeword_models_are_skipped_when_disabled() {
        let config = AppConfig::default();

        assert!(load_wakeword_models(&config).unwrap().is_none());
    }

    #[tokio::test]
    async fn timed_wait_stops_a_stalled_quit() {
        let outcome = wait_with_timeout(pending::<()>(), Duration::from_millis(1)).await;

        assert!(outcome.is_none());
    }

    #[tokio::test]
    async fn nc_supervisor_abnormal_signal_wakes_observation() {
        let (tx, rx) = watch::channel(None);
        tx.send(Some(ConnectionExit::Disconnected)).unwrap();

        let exit = wait_nc_supervisor_failure(Some(rx)).await;

        assert_eq!(exit, ConnectionExit::Disconnected);
    }

    #[tokio::test]
    async fn nc_supervisor_clean_shutdown_never_wakes_observation() {
        let (tx, rx) = watch::channel(None);
        let observation = tokio::spawn(wait_nc_supervisor_failure(Some(rx)));

        tx.send(None).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;

        assert!(!observation.is_finished());
        observation.abort();
    }

    #[tokio::test]
    async fn nc_supervisor_observation_is_inert_when_napcat_disabled() {
        let observation = tokio::spawn(wait_nc_supervisor_failure(None));

        tokio::time::sleep(Duration::from_millis(20)).await;

        assert!(!observation.is_finished());
        observation.abort();
    }

    #[tokio::test]
    async fn headless_component_failure_wakes_observation() {
        let (tx, rx) = watch::channel(None);
        tx.send(Some("headless service")).unwrap();

        let component = wait_headless_failure(rx).await;

        assert_eq!(component, "headless service");
    }

    #[test]
    fn terminal_disconnect_error_includes_cause_when_present() {
        let with_cause = format_terminal_disconnect_error(Some(tsclient_rs::Error::Removed(
            tsclient_rs::RemovedError::new(5, "bye".into(), "Mod".into(), None),
        )));
        assert!(with_cause
            .to_string()
            .contains("TeamSpeak session terminated permanently"));
        assert!(with_cause.to_string().contains("kicked from server"));

        let without_cause = format_terminal_disconnect_error(None);
        assert_eq!(
            without_cause.to_string(),
            "TeamSpeak session terminated permanently"
        );
    }
}
