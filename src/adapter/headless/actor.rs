//! TS3 actor：音频发送（唯一 pacer）与语音/聊天事件桥接。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use super::audio_output::{OutboundAudioPacket, CODEC_OPUS_MUSIC};
use super::tsbot::voice::v1 as voicev1;
use super::SpeakerRecordHook;

/// 输出缓冲上限：满时暂停读取上游（背压），不再丢弃旧帧
const OUT_BUF_MAX: usize = 400;
/// 单 pacer 帧间隔
const VOICE_FRAME_MS: u64 = 20;
/// 落后超过该值则重定位发送时刻，禁止倾泻
const PACER_RELOCATE_LAG: Duration = Duration::from_millis(200);

/// actor 事件输出通道：控制事件与音频事件分离
pub struct ActorEventChannels {
    pub control_tx: broadcast::Sender<voicev1::Event>,
    pub audio_tx: broadcast::Sender<voicev1::Event>,
}

/// 发送节奏：空闲复位、稳态 +20ms、落后 >200ms 重定位
struct VoicePacer {
    next_send_at: Option<Instant>,
    frame: Duration,
    max_lag: Duration,
}

impl VoicePacer {
    fn new() -> Self {
        Self {
            next_send_at: None,
            frame: Duration::from_millis(VOICE_FRAME_MS),
            max_lag: PACER_RELOCATE_LAG,
        }
    }

    fn due(&mut self, now: Instant, has_packet: bool) -> bool {
        if !has_packet {
            self.next_send_at = None;
            return false;
        }
        match self.next_send_at {
            None => {
                self.next_send_at = Some(now);
                true
            }
            Some(next) => {
                if now.saturating_duration_since(next) > self.max_lag {
                    self.next_send_at = Some(now);
                    true
                } else {
                    now >= next
                }
            }
        }
    }

    fn advance(&mut self) {
        if let Some(next) = self.next_send_at.take() {
            self.next_send_at = Some(next + self.frame);
        }
    }

    fn reset(&mut self) {
        self.next_send_at = None;
    }
}

struct OutboundAudioState {
    out_buf: VecDeque<OutboundAudioPacket>,
    pacer: VoicePacer,
    sending_epoch: Option<u64>,
    playback_epoch: Arc<AtomicU64>,
}

impl OutboundAudioState {
    fn new(playback_epoch: Arc<AtomicU64>) -> Self {
        Self {
            out_buf: VecDeque::with_capacity(OUT_BUF_MAX),
            pacer: VoicePacer::new(),
            sending_epoch: None,
            playback_epoch,
        }
    }

    fn can_recv(&self) -> bool {
        self.out_buf.len() < OUT_BUF_MAX
    }

    fn flush_expired(&mut self, send_voice: &mut impl FnMut(Vec<u8>, i32)) {
        let current_epoch = self.playback_epoch.load(Ordering::SeqCst);
        let mut discarded = false;
        if self
            .out_buf
            .front()
            .is_some_and(|p| p.epoch < current_epoch)
        {
            self.out_buf.retain(|p| p.epoch >= current_epoch);
            discarded = true;
        }
        if self.sending_epoch.is_some_and(|e| e < current_epoch) {
            send_voice(Vec::new(), CODEC_OPUS_MUSIC);
            self.sending_epoch = None;
            self.pacer.reset();
        } else if discarded {
            self.pacer.reset();
        }
    }

    fn on_recv(&mut self, pkt: OutboundAudioPacket, send_voice: &mut impl FnMut(Vec<u8>, i32)) {
        self.flush_expired(send_voice);
        let current_epoch = self.playback_epoch.load(Ordering::SeqCst);
        if pkt.epoch >= current_epoch {
            self.out_buf.push_back(pkt);
        }
    }

    fn on_tick(
        &mut self,
        now: Instant,
        audio_rx: &mut mpsc::Receiver<OutboundAudioPacket>,
        send_voice: &mut impl FnMut(Vec<u8>, i32),
    ) {
        self.flush_expired(send_voice);
        let current_epoch = self.playback_epoch.load(Ordering::SeqCst);
        while self.out_buf.len() < OUT_BUF_MAX {
            match audio_rx.try_recv() {
                Ok(pkt) => {
                    if pkt.epoch >= current_epoch {
                        self.out_buf.push_back(pkt);
                    }
                }
                Err(_) => break,
            }
        }
        if self.pacer.due(now, !self.out_buf.is_empty()) {
            if let Some(pkt) = self.out_buf.pop_front() {
                if pkt.data.is_empty() {
                    self.sending_epoch = None;
                } else {
                    self.sending_epoch = Some(pkt.epoch);
                }
                send_voice(pkt.data, pkt.codec);
                self.pacer.advance();
            }
        }
    }
}

fn should_record_speaker_with_bot_clid(
    hook: &SpeakerRecordHook,
    bot_clid: u32,
    clid: u32,
    name: &str,
) -> bool {
    if bot_clid != 0 && clid == bot_clid {
        return false;
    }
    if !hook.musicbot_name.is_empty()
        && name
            .to_ascii_lowercase()
            .contains(&hook.musicbot_name.to_ascii_lowercase())
    {
        return false;
    }
    true
}

#[cfg(test)]
fn should_record_speaker(hook: &SpeakerRecordHook, clid: u32, name: &str) -> bool {
    should_record_speaker_with_bot_clid(hook, hook.bot_clid, clid, name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoiceSessionAction {
    Same,
    Initialized,
    Switched { previous: u64, current: u64 },
    Stale,
}

/// 跟踪入站音频的 `VoiceData.session` 演进：首次非零仅记录，递增时通知上层清理旧会话残留，旧值直接丢弃。
fn advance_voice_session(last_session: &AtomicU64, incoming: u64) -> VoiceSessionAction {
    if incoming == 0 {
        return VoiceSessionAction::Same;
    }
    let mut prev = last_session.load(Ordering::Acquire);
    loop {
        if incoming == prev {
            return VoiceSessionAction::Same;
        }
        if incoming < prev {
            return VoiceSessionAction::Stale;
        }
        match last_session.compare_exchange_weak(
            prev,
            incoming,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                return if prev == 0 {
                    VoiceSessionAction::Initialized
                } else {
                    VoiceSessionAction::Switched {
                        previous: prev,
                        current: incoming,
                    }
                };
            }
            Err(actual) => prev = actual,
        }
    }
}

/// 处理出站语音帧发送结果：在 SDK 原地重连窗口内遇到 `Error::NotConnected` 时仅丢帧保活（边沿节流日志），
/// 严禁退出 `ts3_actor` 循环。
fn handle_send_voice_result(
    result: std::result::Result<(), tsclient_rs::Error>,
    not_connected_logged: &mut bool,
) {
    match result {
        Ok(()) => {
            if *not_connected_logged {
                *not_connected_logged = false;
                debug!("TS outbound voice resumed after reconnect");
            }
        }
        Err(tsclient_rs::Error::NotConnected) => {
            if !*not_connected_logged {
                *not_connected_logged = true;
                debug!(
                    "TS client disconnected while sending voice; dropping frames until reconnected"
                );
            }
        }
        Err(tsclient_rs::Error::VoiceFrameTooLarge { size, max_size }) => {
            warn!(size, max_size, "dropping oversized outbound voice frame");
        }
        Err(error) => {
            warn!(%error, "failed to send outbound voice frame");
        }
    }
}

pub(crate) async fn ts3_actor(
    client: Arc<tsclient_rs::Client>,
    mut audio_rx: mpsc::Receiver<OutboundAudioPacket>,
    channels: ActorEventChannels,
    shutdown_token: CancellationToken,
    bridge_state: crate::adapter::lifecycle::BridgeReadiness,
    record_hook: Option<SpeakerRecordHook>,
    playback_epoch: Arc<AtomicU64>,
) -> Result<()> {
    let mut outbound = OutboundAudioState::new(playback_epoch);
    let mut send_interval = tokio::time::interval(Duration::from_millis(VOICE_FRAME_MS));
    send_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let control_tx_t = channels.control_tx.clone();
    client.on_text_message(Arc::new(move |event: tsclient_rs::Event| {
        if let tsclient_rs::Event::TextMessage(ref msg) = event {
            let target_mode = match msg.target_mode {
                1..=3 => msg.target_mode,
                mode => {
                    warn!(mode, "ignoring text message with unknown target mode");
                    return;
                }
            };
            let Ok(invoker_client_id) = u32::try_from(msg.invoker_id) else {
                warn!(
                    invoker_client_id = msg.invoker_id,
                    "ignoring text message with invalid invoker id"
                );
                return;
            };
            let _ = control_tx_t.send(voicev1::Event {
                payload: Some(voicev1::event::Payload::Chat(voicev1::ChatEvent {
                    target_mode,
                    invoker_unique_id: msg.invoker_uid.clone(),
                    invoker_name: msg.invoker_name.clone(),
                    message: msg.message.clone(),
                    invoker_client_id,
                })),
            });
        }
    }));

    bridge_state.set_up(crate::adapter::lifecycle::BridgeComponent::Actor);

    let audio_tx_v = channels.audio_tx.clone();
    // 回调注册在 client 内部，用 Weak 避免 Arc<Client> <-> EventHandler 引用环在重连时泄漏。
    let voice_client = Arc::downgrade(&client);
    let last_voice_session = Arc::new(AtomicU64::new(client.session()));
    client.on_voice_data(Arc::new(move |event: tsclient_rs::Event| {
        if let tsclient_rs::Event::VoiceData(ref vd) = event {
            let Ok(from_client_id) = u32::try_from(vd.client_id) else {
                warn!(
                    client_id = vd.client_id,
                    "ignoring audio frame with invalid client id"
                );
                return;
            };
            let Some(client) = voice_client.upgrade() else {
                return;
            };
            if vd.session != client.session() {
                return;
            }
            match advance_voice_session(&last_voice_session, vd.session) {
                VoiceSessionAction::Stale => return,
                VoiceSessionAction::Switched { previous, current } => {
                    debug!(
                        previous,
                        current, "voice session switched; resetting speaker ring buffers"
                    );
                    if let Some(hook) = record_hook.as_ref() {
                        hook.rings.reset_session();
                    }
                }
                VoiceSessionAction::Same | VoiceSessionAction::Initialized => {}
            }
            let from_client_name = client
                .client(vd.client_id)
                .map(|c| c.nickname)
                .unwrap_or_default();
            if let Some(hook) = record_hook.as_ref() {
                let live_bot_clid = u32::try_from(client.client_id())
                    .ok()
                    .filter(|&id| id != 0)
                    .unwrap_or(hook.bot_clid);
                if matches!(vd.codec, 4 | 5)
                    && should_record_speaker_with_bot_clid(
                        hook,
                        live_bot_clid,
                        from_client_id,
                        &from_client_name,
                    )
                {
                    let _ = hook.rings.push_opus_frame(
                        from_client_id,
                        &from_client_name,
                        vd.codec,
                        vd.seq,
                        &vd.data,
                        Instant::now(),
                    );
                }
            }
            let _ = audio_tx_v.send(voicev1::Event {
                payload: Some(voicev1::event::Payload::Audio(voicev1::AudioFrameEvent {
                    from_client_id,
                    from_client_name,
                    codec: vd.codec,
                    frame: vd.data.to_vec(),
                    seq: u32::from(vd.seq),
                    session: vd.session,
                })),
            });
        }
    }));

    let mut not_connected_logged = false;
    loop {
        tokio::select! {
            _ = shutdown_token.cancelled() => {
                break;
            }

            pkt = audio_rx.recv(), if outbound.can_recv() => {
                if let Some(p) = pkt {
                    let mut send = |data, codec| {
                        handle_send_voice_result(
                            client.send_voice(data, codec),
                            &mut not_connected_logged,
                        );
                    };
                    outbound.on_recv(p, &mut send);
                } else {
                    break;
                }
            }

            _ = send_interval.tick() => {
                let now = Instant::now();
                let mut send = |data, codec| {
                    handle_send_voice_result(
                        client.send_voice(data, codec),
                        &mut not_connected_logged,
                    );
                };
                outbound.on_tick(now, &mut audio_rx, &mut send);
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::headless::SpeakerRings;
    use std::time::Duration;

    fn hook(bot_clid: u32, musicbot_name: &str) -> SpeakerRecordHook {
        SpeakerRecordHook {
            rings: Arc::new(SpeakerRings::new(Duration::from_secs(30))),
            bot_clid,
            musicbot_name: musicbot_name.to_string(),
        }
    }

    #[test]
    fn record_hook_skips_bot_and_musicbot() {
        let hook = hook(7, "TS3AudioBot");
        assert!(!should_record_speaker(&hook, 7, "claw"));
        assert!(!should_record_speaker(&hook, 3, "ts3audiobot-music"));
        assert!(should_record_speaker(&hook, 3, "alice"));
        assert!(should_record_speaker(&hook, 0, "alice"));
    }

    #[test]
    fn record_hook_allows_when_bot_clid_unknown() {
        let hook = hook(0, "");
        assert!(should_record_speaker(&hook, 7, "anyone"));
    }

    #[test]
    fn pacer_resets_on_idle_then_fires_immediately() {
        let mut pacer = VoicePacer::new();
        let t0 = Instant::now();
        assert!(pacer.due(t0, true));
        pacer.advance();
        assert!(!pacer.due(t0 + Duration::from_millis(5), false));
        assert!(pacer.next_send_at.is_none());
        assert!(pacer.due(t0 + Duration::from_millis(10), true));
    }

    #[test]
    fn pacer_relocates_when_lag_exceeds_200ms() {
        let mut pacer = VoicePacer::new();
        let t0 = Instant::now();
        assert!(pacer.due(t0, true));
        pacer.advance();
        let late = t0 + Duration::from_millis(250);
        assert!(pacer.due(late, true));
        assert_eq!(pacer.next_send_at, Some(late));
    }

    #[test]
    fn pacer_advances_monotonically_by_frame() {
        let mut pacer = VoicePacer::new();
        let t0 = Instant::now();
        assert!(pacer.due(t0, true));
        pacer.advance();
        assert_eq!(pacer.next_send_at, Some(t0 + Duration::from_millis(20)));
        assert!(!pacer.due(t0 + Duration::from_millis(10), true));
        assert!(pacer.due(t0 + Duration::from_millis(20), true));
        pacer.advance();
        assert_eq!(pacer.next_send_at, Some(t0 + Duration::from_millis(40)));
    }

    #[test]
    fn epoch_bump_purges_expired_frames_emits_eos_and_sends_new_epoch_immediately() {
        let playback_epoch = Arc::new(AtomicU64::new(0));
        let mut outbound = OutboundAudioState::new(playback_epoch.clone());
        let (tx, mut rx) = mpsc::channel::<OutboundAudioPacket>(16);
        let mut sent = Vec::new();

        let pkt = |tag: u8, epoch: u64| OutboundAudioPacket {
            data: vec![tag, 1, 2],
            codec: CODEC_OPUS_MUSIC,
            epoch,
        };

        // 装入 3 帧 epoch=0
        outbound.on_recv(pkt(10, 0), &mut |d, c| sent.push((d, c)));
        outbound.on_recv(pkt(11, 0), &mut |d, c| sent.push((d, c)));
        outbound.on_recv(pkt(12, 0), &mut |d, c| sent.push((d, c)));

        let t0 = Instant::now();
        outbound.on_tick(t0, &mut rx, &mut |d, c| sent.push((d, c)));
        assert_eq!(sent, vec![(vec![10, 1, 2], CODEC_OPUS_MUSIC)]);
        assert_eq!(outbound.out_buf.len(), 2);

        // 触发 barge-in：递增 epoch，旧帧还滞留在 out_buf 和 rx，新帧 epoch=1 同时入 rx
        playback_epoch.store(1, Ordering::SeqCst);
        tx.try_send(pkt(13, 0)).unwrap();
        tx.try_send(pkt(20, 1)).unwrap();

        // 即使距离上一帧不足 20ms（pacer 未到期），因为 pacer 已随清理重置，新 epoch 首帧应立刻发出
        outbound.on_tick(t0 + Duration::from_millis(5), &mut rx, &mut |d, c| {
            sent.push((d, c))
        });
        assert_eq!(
            sent,
            vec![
                (vec![10, 1, 2], CODEC_OPUS_MUSIC),
                (Vec::new(), CODEC_OPUS_MUSIC),
                (vec![20, 1, 2], CODEC_OPUS_MUSIC),
            ]
        );
        assert!(outbound.out_buf.is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn epoch_bump_drops_expired_queued_frames_without_eos_when_idle() {
        let playback_epoch = Arc::new(AtomicU64::new(0));
        let mut outbound = OutboundAudioState::new(playback_epoch.clone());
        let (_tx, mut rx) = mpsc::channel::<OutboundAudioPacket>(16);
        let mut sent = Vec::new();

        outbound.on_recv(
            OutboundAudioPacket {
                data: vec![1, 2],
                codec: CODEC_OPUS_MUSIC,
                epoch: 0,
            },
            &mut |d, c| sent.push((d, c)),
        );
        playback_epoch.store(1, Ordering::SeqCst);
        outbound.on_tick(Instant::now(), &mut rx, &mut |d, c| sent.push((d, c)));

        assert!(sent.is_empty(), "never started sending, must not emit EOS");
        assert!(outbound.out_buf.is_empty());
    }

    #[test]
    fn send_voice_result_keeps_actor_alive_on_not_connected_and_oversized_frame() {
        let mut logged = false;
        handle_send_voice_result(Ok(()), &mut logged);
        assert!(!logged);

        // 重连窗口内遇到 NotConnected 仅丢帧保活，且仅首次打 debug 日志
        handle_send_voice_result(Err(tsclient_rs::Error::NotConnected), &mut logged);
        assert!(logged);
        handle_send_voice_result(Err(tsclient_rs::Error::NotConnected), &mut logged);
        assert!(logged);

        // 重连恢复成功后清除节流标记
        handle_send_voice_result(Ok(()), &mut logged);
        assert!(!logged);

        handle_send_voice_result(
            Err(tsclient_rs::Error::VoiceFrameTooLarge {
                size: 600,
                max_size: 484,
            }),
            &mut logged,
        );
        assert!(!logged);
    }

    #[derive(Clone, Default)]
    struct DebugLogCapture(Arc<std::sync::Mutex<Vec<String>>>);

    struct DebugMessageVisitor(Option<String>);

    impl tracing::field::Visit for DebugMessageVisitor {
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

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for DebugLogCapture {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            if *event.metadata().level() == tracing::Level::DEBUG {
                let mut visitor = DebugMessageVisitor(None);
                event.record(&mut visitor);
                if let Some(msg) = visitor.0 {
                    self.0.lock().unwrap().push(msg);
                }
            }
        }
    }

    #[tokio::test]
    async fn ts3_actor_survives_not_connected_and_keeps_consuming_until_shutdown() {
        use tracing_subscriber::layer::SubscriberExt;

        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber =
            tracing_subscriber::registry().with(DebugLogCapture(Arc::clone(&captured)));
        let _guard = tracing::subscriber::set_default(subscriber);

        let client = Arc::new(tsclient_rs::Client::new(
            tsclient_rs::generate_identity(8),
            "127.0.0.1:9987".to_string(),
            "bot".to_string(),
            tsclient_rs::ClientOptions::default(),
        ));
        let (audio_tx, audio_rx) = mpsc::channel(4);
        let (control_tx, _) = broadcast::channel(8);
        let (event_audio_tx, _) = broadcast::channel(8);
        let shutdown_token = CancellationToken::new();
        let bridge_state = crate::adapter::lifecycle::BridgeReadiness::default();
        let playback_epoch = Arc::new(AtomicU64::new(0));

        let handle = tokio::spawn(ts3_actor(
            client,
            audio_rx,
            ActorEventChannels {
                control_tx,
                audio_tx: event_audio_tx,
            },
            shutdown_token.clone(),
            bridge_state,
            None,
            playback_epoch,
        ));

        let pkt = |tag: u8| OutboundAudioPacket {
            data: vec![tag, 1, 2],
            codec: CODEC_OPUS_MUSIC,
            epoch: 0,
        };
        for tag in 1..=3 {
            audio_tx.send(pkt(tag)).await.unwrap();
        }

        // 等待 pacer 至少实际触发一次 client.send_voice -> Err(NotConnected)
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if captured
                .lock()
                .unwrap()
                .iter()
                .any(|m| m.contains("dropping frames until reconnected"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            captured
                .lock()
                .unwrap()
                .iter()
                .any(|m| m.contains("dropping frames until reconnected")),
            "expected NotConnected debug log from ts3_actor"
        );
        assert!(!handle.is_finished());

        // 继续发送多包，验证后续帧仍能被持续消费且 actor 不退出
        for tag in 4..=8 {
            audio_tx.send(pkt(tag)).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!handle.is_finished());

        shutdown_token.cancel();
        let result = tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("ts3_actor must exit promptly on shutdown")
            .unwrap();
        assert!(result.is_ok());
    }

    #[test]
    fn voice_session_tracker_switches_on_increment_and_drops_stale_frames() {
        let tracker = AtomicU64::new(0);
        assert_eq!(
            advance_voice_session(&tracker, 1),
            VoiceSessionAction::Initialized
        );
        assert_eq!(advance_voice_session(&tracker, 1), VoiceSessionAction::Same);
        assert_eq!(
            advance_voice_session(&tracker, 2),
            VoiceSessionAction::Switched {
                previous: 1,
                current: 2
            }
        );
        assert_eq!(
            advance_voice_session(&tracker, 1),
            VoiceSessionAction::Stale
        );
        assert_eq!(advance_voice_session(&tracker, 2), VoiceSessionAction::Same);
    }
}
