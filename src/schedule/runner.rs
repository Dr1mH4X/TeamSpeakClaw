use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::adapter::headless::speech::{
    detect_audio_format, is_speakable, sanitize_for_tts, OpenAiSpeechProvider,
};
use crate::adapter::headless::TsAdapter;
use crate::adapter::im::{ConnectorRegistry, ConnectorState};
use crate::config::{AppConfig, ImConnectorConfig};
use crate::schedule::store::{
    ScheduleStore, ScheduleTarget, ScheduleTask, MAX_IDLE_SLEEP_SECS, MISSED_GRACE_SECS,
};
use crate::tools::VoiceAudioHandles;

const STORE_ERROR_BACKOFF_SECS: u64 = 5;

pub struct ScheduleRunnerHandles {
    pub store: Arc<ScheduleStore>,
    pub config: Arc<AppConfig>,
    pub ts_adapter: Arc<TsAdapter>,
    pub connectors: Option<Arc<ConnectorRegistry>>,
    pub voice_audio: VoiceAudioHandles,
}

#[async_trait]
trait ReminderDeliverer: Send + Sync {
    async fn deliver(&self, task: &ScheduleTask) -> Result<()>;
}

struct LiveReminderDeliverer {
    config: Arc<AppConfig>,
    ts_adapter: Arc<TsAdapter>,
    connectors: Option<Arc<ConnectorRegistry>>,
    voice_audio: VoiceAudioHandles,
    shutdown: CancellationToken,
}

#[async_trait]
impl ReminderDeliverer for LiveReminderDeliverer {
    async fn deliver(&self, task: &ScheduleTask) -> Result<()> {
        let msg = format_reminder_text(&task.text);
        match &task.target {
            ScheduleTarget::TsChannel => {
                self.ts_adapter.send_text_message(2, 0, &msg).await?;
                maybe_speak_ts_reminder(&self.config, &self.voice_audio, task, &self.shutdown)
                    .await;
                Ok(())
            }
            ScheduleTarget::TsPrivate { uid } => {
                let clients = self.ts_adapter.list_clients().await?;
                let target_clid = clients
                    .iter()
                    .find(|client| client.uid.as_deref() == Some(uid.as_str()))
                    .and_then(|client| u32::try_from(client.id).ok())
                    .ok_or_else(|| anyhow!("TeamSpeak user '{}' is offline", uid))?;
                self.ts_adapter
                    .send_text_message(1, target_clid, &msg)
                    .await?;
                Ok(())
            }
            ScheduleTarget::ImChat {
                connector_id,
                chat_id,
                explicit_outbound,
            } => {
                deliver_im_reminder(
                    self.connectors.as_deref(),
                    connector_id,
                    chat_id,
                    *explicit_outbound,
                    &task.creator_key,
                    &msg,
                )
                .await
            }
        }
    }
}

pub async fn run(handles: ScheduleRunnerHandles, shutdown: CancellationToken) {
    let deliverer = LiveReminderDeliverer {
        config: handles.config,
        ts_adapter: handles.ts_adapter,
        connectors: handles.connectors,
        voice_audio: handles.voice_audio,
        shutdown: shutdown.clone(),
    };
    run_with_deliverer(handles.store, deliverer, Utc::now, |_| {}, shutdown).await;
}

async fn run_with_deliverer<D, F, P>(
    store: Arc<ScheduleStore>,
    deliverer: D,
    mut now_fn: F,
    mut on_park: P,
    shutdown: CancellationToken,
) where
    D: ReminderDeliverer,
    F: FnMut() -> DateTime<Utc>,
    P: FnMut(Duration),
{
    let notify = store.notify_handle();
    // 记录「已投递但落盘 mark_delivered 失败」的 (task_id, due_at_utc) -> fired_at_utc，
    // 防止磁盘短暂不可写时在 10 分钟宽限窗口内重复发送提醒风暴。
    let mut unpersisted_deliveries: HashMap<(String, DateTime<Utc>), DateTime<Utc>> =
        HashMap::new();
    let grace = TimeDelta::seconds(MISSED_GRACE_SECS as i64);

    loop {
        if shutdown.is_cancelled() {
            break;
        }

        // 先消耗循环前残留的单个 permit 再注册新唤醒槽，避免启动前 add_task 触发多余空唤醒，
        // 同时确保本轮读取存储期间新到达的 add/cancel 通知不会丢失。
        let mut notified = Box::pin(notify.notified());
        if notified.as_mut().enable() {
            notified = Box::pin(notify.notified());
            let _ = notified.as_mut().enable();
        }

        let mut had_store_error = false;
        let now = now_fn();
        unpersisted_deliveries.retain(|(_, due_at), _| now.signed_duration_since(*due_at) <= grace);

        match store.collect_due_tasks(now).await {
            Ok(due_tasks) => {
                for task in due_tasks {
                    if shutdown.is_cancelled() {
                        return;
                    }
                    let delivery_key = (task.id.clone(), task.due_at_utc);
                    if let Some(&fired_at) = unpersisted_deliveries.get(&delivery_key) {
                        if let Err(error) = store
                            .mark_delivered(&task.id, task.due_at_utc, fired_at)
                            .await
                        {
                            had_store_error = true;
                            error!(
                                schedule_id = %task.id,
                                error = %error,
                                "failed to retry persisting delivered schedule"
                            );
                        } else {
                            unpersisted_deliveries.remove(&delivery_key);
                            info!(
                                schedule_id = %task.id,
                                target = %task.target.summary(),
                                "persisted previously delivered schedule"
                            );
                        }
                        continue;
                    }
                    match deliverer.deliver(&task).await {
                        Ok(()) => {
                            let fired_at = now_fn();
                            if let Err(error) = store
                                .mark_delivered(&task.id, task.due_at_utc, fired_at)
                                .await
                            {
                                unpersisted_deliveries.insert(delivery_key, fired_at);
                                had_store_error = true;
                                error!(
                                    schedule_id = %task.id,
                                    error = %error,
                                    "failed to persist delivered schedule"
                                );
                            } else {
                                info!(
                                    schedule_id = %task.id,
                                    target = %task.target.summary(),
                                    "scheduled reminder delivered"
                                );
                            }
                        }
                        Err(error) => {
                            let attempted_at = now_fn();
                            warn!(
                                schedule_id = %task.id,
                                target = %task.target.summary(),
                                error = %error,
                                "scheduled reminder delivery failed; retrying within grace window"
                            );
                            if let Err(persist_err) = store
                                .mark_attempt_failed(&task.id, task.due_at_utc, attempted_at)
                                .await
                            {
                                had_store_error = true;
                                error!(
                                    schedule_id = %task.id,
                                    error = %persist_err,
                                    "failed to persist failed schedule attempt"
                                );
                            }
                        }
                    }
                }
            }
            Err(error) => {
                had_store_error = true;
                error!(error = %error, "failed to collect due schedules");
            }
        }

        if shutdown.is_cancelled() {
            break;
        }

        let after = now_fn();
        let mut sleep_dur = compute_sleep_duration(store.next_wakeup_utc(after).await, after);
        if had_store_error {
            let backoff = Duration::from_secs(STORE_ERROR_BACKOFF_SECS.min(MAX_IDLE_SLEEP_SECS));
            sleep_dur = sleep_dur.max(backoff);
        }

        if sleep_dur.is_zero() {
            tokio::task::yield_now().await;
            continue;
        }

        on_park(sleep_dur);
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => break,
            _ = &mut notified => {}
            _ = tokio::time::sleep(sleep_dur) => {}
        }
    }
}

fn format_reminder_text(text: &str) -> String {
    format!("[提醒] {text}")
}

fn compute_sleep_duration(next_wakeup: Option<DateTime<Utc>>, now_utc: DateTime<Utc>) -> Duration {
    let max_sleep = Duration::from_secs(MAX_IDLE_SLEEP_SECS);
    let Some(wakeup) = next_wakeup else {
        return max_sleep;
    };
    let delta = wakeup.signed_duration_since(now_utc);
    if delta <= TimeDelta::zero() {
        return Duration::ZERO;
    }
    delta.to_std().unwrap_or(max_sleep).min(max_sleep)
}

/// 与 `im_router::is_inbound_admitted` 对齐：双空 fail-closed；`allowed_chats` 非空须命中会话；
/// `allowed_users` 非空须命中创建者 `sender_id`（解析自 `im:<connector_id>:<sender_id>`）。
fn is_origin_im_admitted(
    cfg: &ImConnectorConfig,
    connector_id: &str,
    chat_id: &str,
    creator_key: &str,
) -> bool {
    if cfg.allowed_chats.is_empty() && cfg.allowed_users.is_empty() {
        return false;
    }
    if !cfg.allowed_chats.is_empty() && !cfg.allowed_chats.iter().any(|c| c == chat_id) {
        return false;
    }
    if !cfg.allowed_users.is_empty() {
        let prefix = format!("im:{connector_id}:");
        let Some(sender_id) = creator_key.strip_prefix(&prefix) else {
            return false;
        };
        if !cfg.allowed_users.iter().any(|u| u == sender_id) {
            return false;
        }
    }
    true
}

async fn deliver_im_reminder(
    connectors: Option<&ConnectorRegistry>,
    connector_id: &str,
    chat_id: &str,
    explicit_outbound: bool,
    creator_key: &str,
    msg: &str,
) -> Result<()> {
    let connectors =
        connectors.ok_or_else(|| anyhow!("IM connectors are not enabled for schedule delivery"))?;

    if explicit_outbound {
        if let Some(entry) = connectors
            .entries()
            .iter()
            .find(|entry| entry.config.id == connector_id)
        {
            if entry.config.writable
                && entry.config.allowed_chats.iter().any(|c| c == chat_id)
                && *entry.connector.connection_state().borrow() != ConnectorState::Connected
            {
                bail!("IM connector '{}' is not connected", connector_id);
            }
        }
        connectors.send_outbound(connector_id, chat_id, msg).await?;
        return Ok(());
    }

    let entry = connectors
        .entries()
        .iter()
        .find(|entry| entry.config.id == connector_id)
        .ok_or_else(|| {
            anyhow!(
                "IM connector '{}' is not registered or enabled",
                connector_id
            )
        })?;

    if !is_origin_im_admitted(&entry.config, connector_id, chat_id, creator_key) {
        bail!(
            "origin chat_id '{}' / creator '{}' is not admitted on IM connector '{}'",
            chat_id,
            creator_key,
            connector_id
        );
    }

    let state = *entry.connector.connection_state().borrow();
    if state != ConnectorState::Connected {
        bail!(
            "IM connector '{}' is not connected (state: {:?})",
            connector_id,
            state
        );
    }

    entry.connector.send_text(chat_id, msg).await
}

async fn maybe_speak_ts_reminder(
    config: &Arc<AppConfig>,
    voice_audio: &VoiceAudioHandles,
    task: &ScheduleTask,
    shutdown: &CancellationToken,
) {
    if !task.speak_tts || !config.headless.tts.enabled {
        return;
    }
    if !matches!(task.target, ScheduleTarget::TsChannel) {
        return;
    }
    if !is_speakable(&task.text) {
        debug!(
            schedule_id = %task.id,
            "skipping reminder TTS because text is not speakable"
        );
        return;
    }
    let cleaned = sanitize_for_tts(&task.text);
    if cleaned.is_empty() {
        return;
    }
    let Some(runtime) = voice_audio.get() else {
        warn!(
            schedule_id = %task.id,
            "skipping reminder TTS because voice audio runtime is unavailable"
        );
        return;
    };

    let provider = match OpenAiSpeechProvider::new(
        Arc::clone(config),
        crate::prompt::TTS_STYLE_PROMPT.to_string(),
    ) {
        Ok(provider) => provider,
        Err(error) => {
            warn!(
                schedule_id = %task.id,
                error = %error,
                "failed to build speech provider for reminder TTS"
            );
            return;
        }
    };

    // 文本已送达，停机取消时中止等待合成以免阻塞落盘 mark_delivered。
    let audio = tokio::select! {
        biased;
        _ = shutdown.cancelled() => return,
        res = provider.synthesize(&cleaned) => match res {
            Ok(audio) => audio,
            Err(error) => {
                warn!(
                    schedule_id = %task.id,
                    error = %error,
                    "reminder TTS synthesis failed after text delivery"
                );
                return;
            }
        }
    };

    let codec = detect_audio_format(&audio);
    if let Err(error) = runtime.audio_output.play_encoded_media(audio, codec).await {
        warn!(
            schedule_id = %task.id,
            error = %error,
            "failed to enqueue reminder TTS audio"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::headless::audio_output::AudioBus;
    use crate::adapter::headless::SpeakerRings;
    use crate::adapter::im::test_support::MockConnector;
    use crate::config::ConnectorPlatform;
    use crate::schedule::store::{
        AddScheduleRequest, ScheduleRepeat, ScheduleStatus, MISSED_GRACE_SECS, RETRY_INTERVAL_SECS,
    };
    use crate::tools::voice_audio::VoiceAudioRuntime;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex as StdMutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "tsc-schedule-runner-{label}-{}",
                uuid::Uuid::new_v4()
            ));
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// 绑定 tokio 虚拟时钟与 UTC 基准时间，配合 `start_paused = true` 实现零真实等待的确定性调度测试。
    struct VirtualClock {
        base_utc: DateTime<Utc>,
        base_instant: tokio::time::Instant,
    }

    impl VirtualClock {
        fn new(base_utc: DateTime<Utc>) -> Self {
            Self {
                base_utc,
                base_instant: tokio::time::Instant::now(),
            }
        }

        fn now(&self) -> DateTime<Utc> {
            let elapsed = tokio::time::Instant::now().saturating_duration_since(self.base_instant);
            let delta = TimeDelta::from_std(elapsed).expect("virtual clock elapsed fits TimeDelta");
            self.base_utc + delta
        }
    }

    struct MockDeliverer {
        should_fail: Arc<AtomicBool>,
        delivered: Arc<StdMutex<Vec<(String, String)>>>,
        attempts: Arc<AtomicUsize>,
    }

    impl MockDeliverer {
        fn new(initially_fail: bool) -> Self {
            Self {
                should_fail: Arc::new(AtomicBool::new(initially_fail)),
                delivered: Arc::new(StdMutex::new(Vec::new())),
                attempts: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    #[async_trait]
    impl ReminderDeliverer for MockDeliverer {
        async fn deliver(&self, task: &ScheduleTask) -> Result<()> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            if self.should_fail.load(Ordering::SeqCst) {
                bail!("transient offline failure");
            }
            self.delivered
                .lock()
                .unwrap()
                .push((task.id.clone(), format_reminder_text(&task.text)));
            Ok(())
        }
    }

    fn base_time() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-26T08:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn sample_req(
        text: &str,
        due_at_utc: DateTime<Utc>,
        repeat: ScheduleRepeat,
    ) -> AddScheduleRequest {
        AddScheduleRequest {
            text: text.to_string(),
            due_at_utc,
            repeat,
            target: ScheduleTarget::TsChannel,
            speak_tts: false,
            creator_key: "ts:alice".to_string(),
            creator_name: "Alice".to_string(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn delivers_on_time_and_records_idempotent_last_fired_at() {
        let dir = TempDir::new("ontime");
        let store = Arc::new(ScheduleStore::open(dir.path.clone()).await.unwrap());
        let clock = Arc::new(VirtualClock::new(base_time()));
        let due_at = clock.now() + TimeDelta::seconds(15);

        let view = store
            .add_task_at(
                sample_req("standup", due_at, ScheduleRepeat::Once),
                clock.now(),
            )
            .await
            .unwrap();

        let deliverer = MockDeliverer::new(false);
        let delivered = Arc::clone(&deliverer.delivered);
        let (parked_tx, mut parked_rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        let runner = tokio::spawn(run_with_deliverer(
            Arc::clone(&store),
            deliverer,
            {
                let clock = Arc::clone(&clock);
                move || clock.now()
            },
            move |dur| {
                let _ = parked_tx.send(dur);
            },
            shutdown.clone(),
        ));

        assert_eq!(parked_rx.recv().await.unwrap(), Duration::from_secs(15));
        assert!(delivered.lock().unwrap().is_empty());

        tokio::time::advance(Duration::from_secs(14)).await;
        tokio::task::yield_now().await;
        assert!(delivered.lock().unwrap().is_empty());

        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert_eq!(
            *delivered.lock().unwrap(),
            vec![(view.id.clone(), "[提醒] standup".to_string())]
        );

        // Advancing further must never fire the completed reminder a second time
        tokio::time::advance(Duration::from_secs(MAX_IDLE_SLEEP_SECS)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert_eq!(delivered.lock().unwrap().len(), 1);

        let all = store.list_tasks(true).await;
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].status, ScheduleStatus::Completed);
        assert!(all[0].last_fired_at_utc.is_some());

        shutdown.cancel();
        runner.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn retries_offline_failure_within_grace_window_until_success() {
        let dir = TempDir::new("retry");
        let store = Arc::new(ScheduleStore::open(dir.path.clone()).await.unwrap());
        let clock = Arc::new(VirtualClock::new(base_time()));
        let due_at = clock.now() + TimeDelta::seconds(10);

        let view = store
            .add_task_at(
                AddScheduleRequest {
                    target: ScheduleTarget::TsPrivate {
                        uid: "uid-offline".to_string(),
                    },
                    ..sample_req("pm user", due_at, ScheduleRepeat::Once)
                },
                clock.now(),
            )
            .await
            .unwrap();

        let deliverer = MockDeliverer::new(true);
        let should_fail = Arc::clone(&deliverer.should_fail);
        let delivered = Arc::clone(&deliverer.delivered);
        let attempts = Arc::clone(&deliverer.attempts);
        let (parked_tx, mut parked_rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();

        let runner = tokio::spawn(run_with_deliverer(
            Arc::clone(&store),
            deliverer,
            {
                let clock = Arc::clone(&clock);
                move || clock.now()
            },
            move |dur| {
                let _ = parked_tx.send(dur);
            },
            shutdown.clone(),
        ));

        // Initial wait until due_at (+10s)
        assert_eq!(parked_rx.recv().await.unwrap(), Duration::from_secs(10));

        // First attempt at +10s fails and backs off for RETRY_INTERVAL_SECS (30s)
        tokio::time::advance(Duration::from_secs(10)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(RETRY_INTERVAL_SECS)
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(delivered.lock().unwrap().is_empty());

        // Still within 30s backoff -> no second attempt yet
        tokio::time::advance(Duration::from_secs(20)).await;
        tokio::task::yield_now().await;
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        // User comes back online; remaining 10s completes the 30s retry interval and succeeds
        should_fail.store(false, Ordering::SeqCst);
        tokio::time::advance(Duration::from_secs(RETRY_INTERVAL_SECS - 20)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert_eq!(
            *delivered.lock().unwrap(),
            vec![(view.id.clone(), "[提醒] pm user".to_string())]
        );

        let all = store.list_tasks(true).await;
        assert_eq!(all[0].status, ScheduleStatus::Completed);

        shutdown.cancel();
        runner.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn expires_after_grace_window_without_sending() {
        let dir = TempDir::new("expire");
        let store = Arc::new(ScheduleStore::open(dir.path.clone()).await.unwrap());
        let start = base_time();
        let due_at = start + TimeDelta::seconds(10);

        let view = store
            .add_task_at(sample_req("too late", due_at, ScheduleRepeat::Once), start)
            .await
            .unwrap();

        // Runner boots after the 10-minute grace window has already elapsed
        let boot_time = due_at + TimeDelta::seconds(MISSED_GRACE_SECS as i64 + 5);
        let clock = Arc::new(VirtualClock::new(boot_time));

        let deliverer = MockDeliverer::new(false);
        let delivered = Arc::clone(&deliverer.delivered);
        let attempts = Arc::clone(&deliverer.attempts);
        let (parked_tx, mut parked_rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();

        let runner = tokio::spawn(run_with_deliverer(
            Arc::clone(&store),
            deliverer,
            {
                let clock = Arc::clone(&clock);
                move || clock.now()
            },
            move |dur| {
                let _ = parked_tx.send(dur);
            },
            shutdown.clone(),
        ));

        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 0);
        assert!(delivered.lock().unwrap().is_empty());

        let all = store.list_tasks(true).await;
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, view.id);
        assert_eq!(all[0].status, ScheduleStatus::Expired);

        shutdown.cancel();
        runner.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn recurring_daily_and_weekly_advance_past_downtime_without_storm() {
        let dir = TempDir::new("repeat-storm");
        let store = Arc::new(ScheduleStore::open(dir.path.clone()).await.unwrap());
        let start = base_time();
        let due_at = start + TimeDelta::minutes(5);

        let daily = store
            .add_task_at(sample_req("daily", due_at, ScheduleRepeat::Daily), start)
            .await
            .unwrap();
        let weekly = store
            .add_task_at(sample_req("weekly", due_at, ScheduleRepeat::Weekly), start)
            .await
            .unwrap();

        // Boot 15 days minus 15 seconds later: both missed multiple occurrences (> grace),
        // daily next occurrence is in 15s, weekly next occurrence is in 6 days + 15s
        let boot_time = due_at + TimeDelta::days(15) - TimeDelta::seconds(15);
        let clock = Arc::new(VirtualClock::new(boot_time));

        let deliverer = MockDeliverer::new(false);
        let delivered = Arc::clone(&deliverer.delivered);
        let (parked_tx, mut parked_rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();

        let runner = tokio::spawn(run_with_deliverer(
            Arc::clone(&store),
            deliverer,
            {
                let clock = Arc::clone(&clock);
                move || clock.now()
            },
            move |dur| {
                let _ = parked_tx.send(dur);
            },
            shutdown.clone(),
        ));

        // On boot after 15d downtime: zero missed-storm deliveries, parks until daily in 15s
        assert_eq!(parked_rx.recv().await.unwrap(), Duration::from_secs(15));
        assert!(delivered.lock().unwrap().is_empty());

        // Advance 15s: daily fires once cleanly and advances to day 16; weekly stays untouched
        tokio::time::advance(Duration::from_secs(15)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert_eq!(
            *delivered.lock().unwrap(),
            vec![(daily.id.clone(), "[提醒] daily".to_string())]
        );

        let active = store.list_tasks(false).await;
        assert_eq!(active.len(), 2);
        assert!(active.iter().any(|v| v.id == daily.id));
        assert!(active.iter().any(|v| v.id == weekly.id));

        shutdown.cancel();
        runner.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn notify_wakes_idle_runner_immediately_on_add() {
        let dir = TempDir::new("notify");
        let store = Arc::new(ScheduleStore::open(dir.path.clone()).await.unwrap());
        let clock = Arc::new(VirtualClock::new(base_time()));

        let deliverer = MockDeliverer::new(false);
        let delivered = Arc::clone(&deliverer.delivered);
        let (parked_tx, mut parked_rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();

        let runner = tokio::spawn(run_with_deliverer(
            Arc::clone(&store),
            deliverer,
            {
                let clock = Arc::clone(&clock);
                move || clock.now()
            },
            move |dur| {
                let _ = parked_tx.send(dur);
            },
            shutdown.clone(),
        ));

        // Confirm runner entered its 30s idle sleep
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );

        // Add a task due in 10s (MIN_DELAY_SECONDS, much sooner than MAX_IDLE_SLEEP_SECS = 30s);
        // Notify wakes runner immediately and re-parks with 10s sleep
        let due_at = clock.now() + TimeDelta::seconds(10);
        let view = store
            .add_task_at(
                sample_req("wake up fast", due_at, ScheduleRepeat::Once),
                clock.now(),
            )
            .await
            .unwrap();
        assert_eq!(parked_rx.recv().await.unwrap(), Duration::from_secs(10));

        tokio::time::advance(Duration::from_secs(10)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert_eq!(
            *delivered.lock().unwrap(),
            vec![(view.id, "[提醒] wake up fast".to_string())]
        );

        shutdown.cancel();
        runner.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_cancellation_stops_runner_promptly() {
        let dir = TempDir::new("shutdown");
        let store = Arc::new(ScheduleStore::open(dir.path.clone()).await.unwrap());
        let clock = Arc::new(VirtualClock::new(base_time()));

        let deliverer = MockDeliverer::new(false);
        let (parked_tx, mut parked_rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        let runner = tokio::spawn(run_with_deliverer(
            store,
            deliverer,
            move || clock.now(),
            move |dur| {
                let _ = parked_tx.send(dur);
            },
            shutdown.clone(),
        ));

        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert!(!runner.is_finished());

        shutdown.cancel();
        runner.await.unwrap();
    }

    #[tokio::test]
    async fn im_delivery_enforces_origin_and_explicit_outbound_policies_and_connection_state() {
        let origin_ok_mock = Arc::new(MockConnector::new(
            "tg-origin",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let mut origin_ok_cfg = ImConnectorConfig::test_telegram("tg-origin");
        origin_ok_cfg.writable = false;
        origin_ok_cfg.allowed_chats = vec!["chat-1".to_string()];

        let users_only_mock = Arc::new(MockConnector::new(
            "tg-users",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let mut users_only_cfg = ImConnectorConfig::test_telegram("tg-users");
        users_only_cfg.allowed_users = vec!["user-1".to_string()];

        let empty_mock = Arc::new(MockConnector::new(
            "tg-empty",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let empty_cfg = ImConnectorConfig::test_telegram("tg-empty");

        let down_mock = Arc::new(MockConnector::new(
            "sat-down",
            ConnectorPlatform::Satori,
            ConnectorState::Reconnecting,
        ));
        let mut down_cfg = ImConnectorConfig::test_satori("sat-down");
        down_cfg.writable = true;
        down_cfg.allowed_chats = vec!["grp-1".to_string()];

        let rw_mock = Arc::new(MockConnector::new(
            "sat-rw",
            ConnectorPlatform::Satori,
            ConnectorState::Connected,
        ));
        let mut rw_cfg = ImConnectorConfig::test_satori("sat-rw");
        rw_cfg.writable = true;
        rw_cfg.allowed_chats = vec!["grp-ok".to_string()];

        let both_mock = Arc::new(MockConnector::new(
            "tg-both",
            ConnectorPlatform::Telegram,
            ConnectorState::Connected,
        ));
        let mut both_cfg = ImConnectorConfig::test_telegram("tg-both");
        both_cfg.allowed_chats = vec!["chat-1".to_string()];
        both_cfg.allowed_users = vec!["user-1".to_string()];

        let registry = ConnectorRegistry::new(vec![
            (origin_ok_cfg, origin_ok_mock.clone()),
            (users_only_cfg, users_only_mock.clone()),
            (both_cfg, both_mock.clone()),
            (empty_cfg, empty_mock.clone()),
            (down_cfg, down_mock.clone()),
            (rw_cfg, rw_mock.clone()),
        ])
        .unwrap();

        // Origin chat allowed when chat_id in allowed_chats (even with writable = false)
        deliver_im_reminder(
            Some(&registry),
            "tg-origin",
            "chat-1",
            false,
            "im:tg-origin:user-any",
            "[提醒] hi",
        )
        .await
        .unwrap();
        assert_eq!(
            origin_ok_mock.sent_messages(),
            vec![("chat-1".to_string(), "[提醒] hi".to_string())]
        );

        // Origin chat denied when chat_id not in non-empty allowed_chats
        assert!(deliver_im_reminder(
            Some(&registry),
            "tg-origin",
            "chat-other",
            false,
            "im:tg-origin:user-any",
            "[提醒] hi",
        )
        .await
        .is_err());

        // Origin chat with allowed_users only: admitted creator succeeds, revoked/other connector fails
        deliver_im_reminder(
            Some(&registry),
            "tg-users",
            "dm-any",
            false,
            "im:tg-users:user-1",
            "[提醒] dm",
        )
        .await
        .unwrap();
        assert_eq!(
            users_only_mock.sent_messages(),
            vec![("dm-any".to_string(), "[提醒] dm".to_string())]
        );
        assert!(deliver_im_reminder(
            Some(&registry),
            "tg-users",
            "dm-any",
            false,
            "im:tg-users:revoked-user",
            "[提醒] blocked",
        )
        .await
        .is_err());
        assert!(deliver_im_reminder(
            Some(&registry),
            "tg-users",
            "dm-any",
            false,
            "im:other-conn:user-1",
            "[提醒] wrong-conn",
        )
        .await
        .is_err());

        // Origin chat with BOTH allowed_chats and allowed_users: intersection enforced
        deliver_im_reminder(
            Some(&registry),
            "tg-both",
            "chat-1",
            false,
            "im:tg-both:user-1",
            "[提醒] both",
        )
        .await
        .unwrap();
        assert_eq!(
            both_mock.sent_messages(),
            vec![("chat-1".to_string(), "[提醒] both".to_string())]
        );
        assert!(deliver_im_reminder(
            Some(&registry),
            "tg-both",
            "chat-1",
            false,
            "im:tg-both:revoked-user",
            "[提醒] revoked-in-group",
        )
        .await
        .is_err());
        assert!(deliver_im_reminder(
            Some(&registry),
            "tg-both",
            "chat-other",
            false,
            "im:tg-both:user-1",
            "[提醒] wrong-chat",
        )
        .await
        .is_err());

        // Origin chat fail-closed when both allowed_chats and allowed_users are empty
        assert!(deliver_im_reminder(
            Some(&registry),
            "tg-empty",
            "dm-1",
            false,
            "im:tg-empty:user-1",
            "[提醒] no",
        )
        .await
        .is_err());

        // Disconnected connector returns retryable error for both origin and explicit outbound
        assert!(deliver_im_reminder(
            Some(&registry),
            "sat-down",
            "grp-1",
            false,
            "im:sat-down:user-1",
            "[提醒] wait",
        )
        .await
        .is_err());
        assert!(deliver_im_reminder(
            Some(&registry),
            "sat-down",
            "grp-1",
            true,
            "ts:alice",
            "[提醒] wait",
        )
        .await
        .is_err());

        // Explicit outbound requires writable == true && allowed_chats hit
        assert!(deliver_im_reminder(
            Some(&registry),
            "tg-origin",
            "chat-1",
            true,
            "ts:alice",
            "[提醒] ro",
        )
        .await
        .is_err());
        deliver_im_reminder(
            Some(&registry),
            "sat-rw",
            "grp-ok",
            true,
            "ts:alice",
            "[提醒] out",
        )
        .await
        .unwrap();
        assert_eq!(
            rw_mock.sent_messages(),
            vec![("grp-ok".to_string(), "[提醒] out".to_string())]
        );

        // No connectors configured -> error
        assert!(
            deliver_im_reminder(None, "sat-rw", "grp-ok", true, "ts:alice", "[提醒] none",)
                .await
                .is_err()
        );
    }

    async fn mock_tts_server(status: &str, body: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let status = status.to_string();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
                if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&req[..end]);
                    let content_len = headers
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if req.len() >= end + 4 + content_len {
                        break;
                    }
                }
            }
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(header.as_bytes()).await.unwrap();
            socket.write_all(&body).await.unwrap();
        });
        (format!("http://{addr}"), server)
    }

    fn sample_tts_task(text: &str, target: ScheduleTarget, speak_tts: bool) -> ScheduleTask {
        let now = base_time();
        ScheduleTask {
            id: "sch_deadbeef".to_string(),
            text: text.to_string(),
            due_at_utc: now,
            repeat: ScheduleRepeat::Once,
            local_hour: 8,
            local_minute: 0,
            local_second: 0,
            local_weekday: None,
            target,
            speak_tts,
            status: ScheduleStatus::Active,
            creator_key: "ts:alice".to_string(),
            creator_name: "Alice".to_string(),
            created_at_utc: now - TimeDelta::minutes(1),
            last_fired_at_utc: None,
            last_attempt_at_utc: None,
            cancelled_at_utc: None,
        }
    }

    #[tokio::test]
    async fn optional_tts_enqueues_on_ts_targets_and_swallows_tts_errors() {
        let (ok_url, ok_server) = mock_tts_server("200 OK", b"RIFFfakewav".to_vec()).await;
        let mut config = AppConfig::default();
        config.headless.tts.enabled = true;
        config.headless.tts.base_url = ok_url;
        config.headless.tts.provider = "openai".to_string();
        let config = Arc::new(config);

        let bus = AudioBus::new();
        let voice_audio = VoiceAudioHandles::default();
        voice_audio.install(VoiceAudioRuntime {
            audio_output: bus.output.clone(),
            speaker_rings: Arc::new(SpeakerRings::new(Duration::from_secs(30))),
            window_secs: 30,
            musicbot_name: String::new(),
        });

        let shutdown = CancellationToken::new();

        // IM and TsPrivate targets with speak_tts=true must NOT synthesize TTS
        let im_task = sample_tts_task(
            "hello",
            ScheduleTarget::ImChat {
                connector_id: "tg".to_string(),
                chat_id: "1".to_string(),
                explicit_outbound: false,
            },
            true,
        );
        maybe_speak_ts_reminder(&config, &voice_audio, &im_task, &shutdown).await;
        let private_task = sample_tts_task(
            "private reminder",
            ScheduleTarget::TsPrivate {
                uid: "alice-uid".to_string(),
            },
            true,
        );
        maybe_speak_ts_reminder(&config, &voice_audio, &private_task, &shutdown).await;
        assert_eq!(bus.output.status().queued_jobs, 0);

        // Non-speakable TS text must skip TTS
        let emoji_task = sample_tts_task("🎉🎉🎉", ScheduleTarget::TsChannel, true);
        maybe_speak_ts_reminder(&config, &voice_audio, &emoji_task, &shutdown).await;
        assert_eq!(bus.output.status().queued_jobs, 0);

        // Valid TS target enqueues TTS audio
        let ts_task = sample_tts_task("开会时间到了", ScheduleTarget::TsChannel, true);
        maybe_speak_ts_reminder(&config, &voice_audio, &ts_task, &shutdown).await;
        ok_server.await.unwrap();
        assert_eq!(bus.output.status().queued_jobs, 1);

        // TTS HTTP failure logs warning and returns cleanly without error
        let (err_url, err_server) = mock_tts_server("500 Internal Server Error", Vec::new()).await;
        let mut err_cfg = (*config).clone();
        err_cfg.headless.tts.base_url = err_url;
        maybe_speak_ts_reminder(&Arc::new(err_cfg), &voice_audio, &ts_task, &shutdown).await;
        err_server.await.unwrap();
        assert_eq!(bus.output.status().queued_jobs, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn mark_delivered_persistence_failure_does_not_cause_duplicate_delivery_storm() {
        let dir = TempDir::new("dedup-persist-err");
        let store = Arc::new(ScheduleStore::open(dir.path.clone()).await.unwrap());
        let clock = Arc::new(VirtualClock::new(base_time()));
        let due_at = clock.now() + TimeDelta::seconds(15);

        let view = store
            .add_task_at(
                sample_req("dedup check", due_at, ScheduleRepeat::Once),
                clock.now(),
            )
            .await
            .unwrap();

        // Replace schedules.json with a directory so mark_delivered() fails after deliver() succeeds
        let file_path = dir.path.join("schedules.json");
        std::fs::remove_file(&file_path).unwrap();
        std::fs::create_dir(&file_path).unwrap();

        let deliverer = MockDeliverer::new(false);
        let delivered = Arc::clone(&deliverer.delivered);
        let attempts = Arc::clone(&deliverer.attempts);
        let (parked_tx, mut parked_rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();

        let runner = tokio::spawn(run_with_deliverer(
            Arc::clone(&store),
            deliverer,
            {
                let clock = Arc::clone(&clock);
                move || clock.now()
            },
            move |dur| {
                let _ = parked_tx.send(dur);
            },
            shutdown.clone(),
        ));

        assert_eq!(parked_rx.recv().await.unwrap(), Duration::from_secs(15));

        // First fire delivers once, fails mark_delivered, backs off 5s
        tokio::time::advance(Duration::from_secs(15)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(STORE_ERROR_BACKOFF_SECS)
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert_eq!(delivered.lock().unwrap().len(), 1);

        // Two more backoff retries while disk is still broken: MUST NOT re-deliver!
        for _ in 0..2 {
            tokio::time::advance(Duration::from_secs(STORE_ERROR_BACKOFF_SECS)).await;
            assert_eq!(
                parked_rx.recv().await.unwrap(),
                Duration::from_secs(STORE_ERROR_BACKOFF_SECS)
            );
            assert_eq!(
                attempts.load(Ordering::SeqCst),
                1,
                "unpersisted delivered reminder must not be re-sent"
            );
        }

        // Disk recovers: next tick persists Completed without re-delivering
        std::fs::remove_dir(&file_path).unwrap();
        tokio::time::advance(Duration::from_secs(STORE_ERROR_BACKOFF_SECS)).await;
        assert_eq!(
            parked_rx.recv().await.unwrap(),
            Duration::from_secs(MAX_IDLE_SLEEP_SECS)
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        let all = store.list_tasks(true).await;
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, view.id);
        assert_eq!(all[0].status, ScheduleStatus::Completed);

        shutdown.cancel();
        runner.await.unwrap();
    }
}
