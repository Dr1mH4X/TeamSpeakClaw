# 语音回合与 gRPC 语音桥

负责进程内回环 gRPC 语音服务、`VoiceRouter` 语音与桥接文本回合编排、按流 TTS 合成与插话停声、预热短反馈音及录音窗回放（入口：`src/adapter/headless/voice_service.rs`、`proto/voice.proto`、`src/router/voice_{router,turns,feedback}.rs`、`src/tools/voice_{audio,replay}.rs`）。

## 职责

- `VoiceServiceImpl` 监听 `127.0.0.1:50051`，将控制/聊天事件与高频音频帧分通道投递；语音桥就绪时由 `should_route_text_through_bridge` 切换 TS 文本至 `VoiceRouter`。
- `VoiceRouter` 协调音频在飞槽位、唤醒裁决、调用者快照（`ViewStore` 快路径 + RPC 回退）、STT/omni 转写与按单次 LLM 流开闭的 `TtsStreamState`。
- `TurnRegistry` 以 `Weak<ActiveTurn>` 跟踪活跃回合，统一驱动插话取消与 `playback_epoch` 出站帧瞬时冲刷；`FeedbackPlayer` 管理启动预热的唤醒确认音与工具提示音。

## 关键路径与序列

1. 收帧路径先过 `OpusSttPipeline` 分段并逐帧喂唤醒门（命中当场对 `producing_turns()` 执行插话停声）；成段后进入 `admit_audio_chunk`，先占在飞名额，再按唤醒裁决丢弃、播确认音或派发 `run_admitted_utterance`。
2. 已准入回合在 `ViewStore` 或在线查询解析调用者并复验 `session` 后，驱动 STT/omni 与 `TurnRequest::run`；首个可播句段到达时开启该次 LLM 流的 `TtsSession`，流结束即关闭，使工具提示音与后续正式回复按 FIFO 自然衔接。

## 不变量

- 进程内 gRPC 严禁绑定非回环地址；在飞音频名额必须先于任何旧回合取消或顶替获取，满额只丢新段而不误杀在播回合。
- 取消回合必须原子执行：递增已产出回合的 `playback_epoch`、置位 LLM 取消令牌与回合级共享 `playback_cancel`，并按 `Arc::ptr_eq` 从 `TurnRegistry` 摘除自身条目。
- `mark_producing()` 仅在可失败的会话锁等待与 TTS 初始化完成后置位，排队中的文本回合不计入产出中，也不会被他人的插话误杀。
- 调用者查询、STT 与等锁采用可取消等待以便插话立即释放名额，进入工具循环与回复落库后保持协作式取消以维持副作用与落库原子性；`TtsTurnRuntime::Drop` 兜底中止未正常 `finish` 的合成任务。

## 相关决策

- [会话生命周期与语音桥就绪的唯一归属](../../.agents/notes/implemented/architecture/2026-10-07-session-lifecycle-ownership.md)
- [窗口内再次命中唤醒词即插话（打断当前回合）](../../.agents/notes/implemented/feature/2026-10-02-voice-wakeword-barge-in.md)
- [TTS 会话按 LLM 流创建，工具轮与最终回复各占一条](../../.agents/notes/implemented/bug-fix/2026-10-03-tts-session-per-llm-stream.md)
- [TTS 会话归 synth 任务所有，轮次收尾不再等待](../../.agents/notes/implemented/bug-fix/2026-10-02-tts-session-ownership.md)
- [短反馈音频走预生成 PCM 缓存与播报回合](../../.agents/notes/implemented/feature/2026-10-03-voice-feedback-phrases.md)
- [语音 API 的响应体上限是传输层约束](../../.agents/notes/implemented/architecture/2026-10-15-speech-response-caps-are-transport-bounds.md)
