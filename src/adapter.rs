pub(crate) mod lifecycle;
pub(crate) mod reconnect;

pub mod headless;
pub mod im;

use headless::{wakeword::WakewordModels, TsAdapter, TsEvent};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;
use tracing::{error, warn};

use crate::adapter::im::{ConnectorRegistry, ConnectorState};
use crate::adapter::lifecycle::{
    retry_after_failure, FailureKind, ReconnectState, RetryAction, SessionCompletion,
};
use crate::adapter::reconnect::{join_or_abort, wait_with_timeout};
use crate::config::AppConfig;
use crate::llm::LlmEngine;
use crate::memory::MemoryStore;
use crate::permission::PermissionGate;
use crate::router::{EventRouter, ImRouterHandles, RouterContext, RouterExit};
use crate::schedule::{ScheduleRunnerHandles, ScheduleStore};
use crate::tools::ToolRegistry;
use crate::ui::{ImUiStatus, Ui};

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
    gate: Arc<PermissionGate>,
    shutdown: &CancellationToken,
    ui: &Ui,
) -> ConnectOutcome {
    ui.ts_connecting();
    let phase = ui.phase("Server", "connecting");
    let adapter = match TsAdapter::connect(config, gate, shutdown).await {
        Ok(Some(adapter)) => adapter,
        Ok(None) => return ConnectOutcome::Shutdown,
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

/// `adapter::run` 启动依赖句柄。
pub struct AdapterHandles {
    pub config: Arc<AppConfig>,
    pub gate: Arc<PermissionGate>,
    pub registry: Arc<ToolRegistry>,
    pub llm: Arc<LlmEngine>,
    pub shutdown: CancellationToken,
    pub voice_audio: crate::tools::VoiceAudioHandles,
    pub memory: Option<Arc<MemoryStore>>,
    pub schedule: Option<Arc<ScheduleStore>>,
    pub ui: Ui,
}

struct ConnectedTs {
    adapter: Arc<TsAdapter>,
    event_rx: broadcast::Receiver<TsEvent>,
    disconnect_rx: watch::Receiver<bool>,
}

/// 保护会话级定时提醒后台运行器：会话退出、headless 故障或 future 被丢弃时立即取消并回收任务。
struct ScheduleRunnerGuard {
    shutdown: CancellationToken,
    handle: Option<JoinHandle<()>>,
}

impl ScheduleRunnerGuard {
    fn spawn(
        schedule: Option<Arc<ScheduleStore>>,
        config: Arc<AppConfig>,
        ts_adapter: Arc<TsAdapter>,
        connectors: Option<Arc<ConnectorRegistry>>,
        voice_audio: crate::tools::VoiceAudioHandles,
        parent_shutdown: &CancellationToken,
    ) -> Self {
        let child_shutdown = parent_shutdown.child_token();
        let handle = schedule.map(|store| {
            let runner_shutdown = child_shutdown.clone();
            tokio::spawn(crate::schedule::run(
                ScheduleRunnerHandles {
                    store,
                    config,
                    ts_adapter,
                    connectors,
                    voice_audio,
                },
                runner_shutdown,
            ))
        });
        Self {
            shutdown: child_shutdown,
            handle,
        }
    }

    async fn shutdown(mut self) {
        self.shutdown.cancel();
        if let Some(mut handle) = self.handle.take() {
            if let Err(error) =
                join_or_abort(&mut handle, "schedule runner", COMPONENT_SHUTDOWN_TIMEOUT).await
            {
                warn!("Failed to stop schedule runner cleanly: {error}");
            }
        }
    }
}

impl Drop for ScheduleRunnerGuard {
    fn drop(&mut self) {
        self.shutdown.cancel();
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

pub async fn run(handles: AdapterHandles) -> Result<()> {
    let AdapterHandles {
        config,
        gate,
        registry,
        llm,
        shutdown,
        voice_audio,
        memory,
        schedule,
        ui,
    } = handles;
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
    let context = RouterContext::new(
        config,
        gate,
        llm,
        registry,
        voice_audio.clone(),
        memory,
        ui.clone(),
    );

    loop {
        // 连接阶段的失败与运行阶段的结果都汇成 (类别, 失败原因)，
        // 由唯一的决策点完成记账、日志与等待。
        let (kind, failure) = match connect_ts(
            context.config.clone(),
            context.gate.clone(),
            &shutdown,
            &ui,
        )
        .await
        {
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
                    ConnectedTs {
                        adapter,
                        event_rx,
                        disconnect_rx,
                    },
                    shutdown.clone(),
                    voice_audio.clone(),
                    wakeword_models.clone(),
                    schedule.clone(),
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
    connected: ConnectedTs,
    shutdown: CancellationToken,
    voice_audio: crate::tools::VoiceAudioHandles,
    wakeword_models: Option<Arc<WakewordModels>>,
    schedule: Option<Arc<ScheduleStore>>,
) -> SessionCompletion {
    let ConnectedTs {
        adapter,
        event_rx,
        disconnect_rx,
    } = connected;
    let ui = context.ui.clone();
    let im_shutdown = shutdown.child_token();
    let enabled_im_count = context
        .config
        .im_connectors
        .iter()
        .filter(|cfg| cfg.enabled)
        .count();

    // IM 连接器非阻塞启动且完全故障隔离：单个或全部 IM 连接器初始化/建连失败，
    // 仅在 UI 呈现降级/离线状态，绝不阻止或中断 TeamSpeak 主会话。
    // 启动后立即同步预订阅事件流，避免 headless/TS 就绪等待期间连接器收到的首批事件在零订阅者时被静默丢弃。
    let (connectors, im_router_handles) =
        match im::start_connectors(&context.config.im_connectors, im_shutdown.clone()) {
            Some(registry) => {
                ui.set_im_status(aggregate_im_status(&registry.snapshot_states()));
                if registry.len() > 0 {
                    ui.step_ok("im", format!("{} connector(s) starting", registry.len()));
                    let subscriptions = registry.subscribe_all();
                    let handles = ImRouterHandles {
                        connectors: registry.clone(),
                        subscriptions,
                        shutdown: im_shutdown.clone(),
                    };
                    (Some(registry), Some(handles))
                } else {
                    (None, None)
                }
            }
            None => {
                ui.set_im_status(ImUiStatus::Off);
                (None, None)
            }
        };

    let voice_bridge_state = lifecycle::BridgeReadiness::default();
    let ts_router = EventRouter::new_with_clients(
        context.clone(),
        adapter.clone(),
        event_rx,
        disconnect_rx,
        connectors.clone(),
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
    if let Some(connectors) = &connectors {
        status_tasks.push(tokio::spawn(observe_im_connectors(
            ui.clone(),
            connectors.clone(),
        )));
    }

    let schedule_voice_audio = voice_audio.clone();
    let headless_runtime = match headless::Runtime::start(
        context.config.clone(),
        context.gate.clone(),
        context.llm.clone(),
        context.registry.clone(),
        headless::HeadlessStartHandles {
            ts_adapter: adapter.clone(),
            connectors: connectors.clone(),
            bridge_state: voice_bridge_state,
            voice_audio,
            wakeword_models,
            memory: context.memory.clone(),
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
            shutdown_im_connectors(connectors.as_deref(), &im_shutdown).await;
            disconnect_adapter(&adapter).await;
            return SessionCompletion::initialization(Err(error));
        }
    };

    // 定时提醒运行器归属当前已连接会话：在 headless 就绪后启动，会话退出或异常时先停机再回收连接器与适配器。
    let schedule_guard = ScheduleRunnerGuard::spawn(
        schedule,
        context.config.clone(),
        adapter.clone(),
        connectors.clone(),
        schedule_voice_audio,
        &shutdown,
    );

    // 将 routers future 严格限定在独立作用域内：若 headless 组件故障抢先退出，
    // routers 立即释放并触发 IM 路由任务停机/中止，避免僵尸任务残留至断连清理或下一次重连。
    let result = {
        let routers = crate::router::run_routers(
            context,
            adapter.clone(),
            ts_router,
            im_router_handles,
            shutdown,
        );
        tokio::pin!(routers);

        tokio::select! {
            biased;
            result = &mut routers => result,
            component = wait_headless_failure(headless_runtime.failure_receiver()) => {
                error!("Headless component {component} failed; ending session to trigger reconnection");
                Err(anyhow::anyhow!("headless component {component} failed"))
            }
        }
    };

    schedule_guard.shutdown().await;
    stop_status_tasks(&mut status_tasks).await;
    shutdown_im_connectors(connectors.as_deref(), &im_shutdown).await;
    headless_runtime.shutdown().await;
    disconnect_adapter(&adapter).await;
    if enabled_im_count > 0 {
        ui.set_im_status(ImUiStatus::Down {
            total: enabled_im_count,
        });
    } else {
        ui.set_im_status(ImUiStatus::Off);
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

fn aggregate_im_status(states: &[ConnectorState]) -> ImUiStatus {
    let total = states.len();
    if total == 0 {
        return ImUiStatus::Off;
    }
    let connected = states
        .iter()
        .filter(|&&state| state == ConnectorState::Connected)
        .count();
    let connecting = states
        .iter()
        .filter(|&&state| state == ConnectorState::Connecting)
        .count();
    let down = states
        .iter()
        .filter(|&&state| state == ConnectorState::Down)
        .count();

    if connected == total {
        ImUiStatus::Connected { total }
    } else if down == total {
        ImUiStatus::Down { total }
    } else if connecting == total {
        ImUiStatus::Connecting { total }
    } else {
        ImUiStatus::Degraded { connected, total }
    }
}

async fn observe_im_connectors(ui: Ui, connectors: Arc<ConnectorRegistry>) {
    let notify = Arc::new(Notify::new());
    let mut watchers = JoinSet::new();

    for entry in connectors.entries() {
        let mut rx = entry.connector.connection_state();
        let _ = *rx.borrow_and_update();
        let notify = notify.clone();
        watchers.spawn(async move {
            while rx.changed().await.is_ok() {
                let _ = *rx.borrow_and_update();
                notify.notify_one();
            }
            notify.notify_one();
        });
    }

    ui.set_im_status(aggregate_im_status(&connectors.snapshot_states()));
    loop {
        notify.notified().await;
        ui.set_im_status(aggregate_im_status(&connectors.snapshot_states()));
    }
}

async fn stop_status_tasks(tasks: &mut Vec<JoinHandle<()>>) {
    for task in tasks.drain(..) {
        task.abort();
        let _ = task.await;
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

async fn shutdown_im_connectors(
    connectors: Option<&ConnectorRegistry>,
    shutdown: &CancellationToken,
) {
    shutdown.cancel();
    if let Some(connectors) = connectors {
        connectors.shutdown_all().await;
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
        aggregate_im_status, format_terminal_disconnect_error, load_wakeword_models,
        wait_headless_failure, wait_with_timeout, ScheduleRunnerGuard,
    };
    use crate::adapter::im::ConnectorState;
    use crate::config::AppConfig;
    use crate::ui::ImUiStatus;
    use std::future::pending;
    use std::time::Duration;
    use tokio::sync::watch;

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
    async fn headless_component_failure_wakes_observation() {
        let (tx, rx) = watch::channel(None);
        tx.send(Some("headless service")).unwrap();

        let component = wait_headless_failure(rx).await;

        assert_eq!(component, "headless service");
    }

    #[test]
    fn aggregate_im_status_maps_all_connector_combinations() {
        assert_eq!(aggregate_im_status(&[]), ImUiStatus::Off);
        assert_eq!(
            aggregate_im_status(&[ConnectorState::Connecting, ConnectorState::Connecting]),
            ImUiStatus::Connecting { total: 2 }
        );
        assert_eq!(
            aggregate_im_status(&[ConnectorState::Connected, ConnectorState::Connected]),
            ImUiStatus::Connected { total: 2 }
        );
        assert_eq!(
            aggregate_im_status(&[ConnectorState::Connected, ConnectorState::Reconnecting]),
            ImUiStatus::Degraded {
                connected: 1,
                total: 2
            }
        );
        assert_eq!(
            aggregate_im_status(&[ConnectorState::Connected, ConnectorState::Down]),
            ImUiStatus::Degraded {
                connected: 1,
                total: 2
            }
        );
        assert_eq!(
            aggregate_im_status(&[ConnectorState::Down, ConnectorState::Down]),
            ImUiStatus::Down { total: 2 }
        );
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

    #[tokio::test]
    async fn schedule_runner_guard_stops_cleanly_on_shutdown_and_drop() {
        use crate::adapter::headless::TsAdapter;
        use crate::schedule::ScheduleStore;
        use std::sync::Arc;
        use tokio_util::sync::CancellationToken;

        let dir = std::env::temp_dir().join(format!("tsc-adapter-sch-{}", uuid::Uuid::new_v4()));
        let store = Arc::new(ScheduleStore::open(dir.clone()).await.unwrap());
        let client = Arc::new(tsclient_rs::Client::new(
            tsclient_rs::generate_identity(8),
            "127.0.0.1:9987".to_string(),
            "bot".to_string(),
            tsclient_rs::ClientOptions::default(),
        ));
        let adapter = TsAdapter::for_test(client);
        let parent = CancellationToken::new();

        // Explicit shutdown stops child token and joins cleanly without cancelling parent
        let guard = ScheduleRunnerGuard::spawn(
            Some(store.clone()),
            Arc::new(AppConfig::default()),
            adapter.clone(),
            None,
            crate::tools::VoiceAudioHandles::default(),
            &parent,
        );
        let child = guard.shutdown.clone();
        guard.shutdown().await;
        assert!(child.is_cancelled());
        assert!(!parent.is_cancelled());

        // Drop guard cancels child token and aborts runner task
        let child_drop = {
            let guard = ScheduleRunnerGuard::spawn(
                Some(store),
                Arc::new(AppConfig::default()),
                adapter,
                None,
                crate::tools::VoiceAudioHandles::default(),
                &parent,
            );
            guard.shutdown.clone()
        };
        assert!(child_drop.is_cancelled());
        assert!(!parent.is_cancelled());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
