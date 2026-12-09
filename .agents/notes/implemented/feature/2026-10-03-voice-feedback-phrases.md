# Agent Note: 短反馈音频走预生成 PCM 缓存与播报回合

Status: implemented

## Problem

语音交互在两处关键等待点缺乏听觉反馈：一是模型发起耗时数百毫秒至数十秒的工具调用时频道陷入死寂；二是用户只喊唤醒词试探时，若走完整 STT + LLM + TTS 链路需等待数秒，无法立即确认机器人是否已开门。

## Decision

在 `src/router/voice_feedback.rs` 与 `src/router/voice_router.rs` 引入启动期预热的 PCM 短语池（`FeedbackPlayer`）：

- **固定短语池与轮换游标**：按触发点分池（`web_search`、其他通用工具、唤醒确认），每池两条短语跨轮次顺序轮换；启动期用当前 TTS provider 一次性合成并经 `ffmpeg` 解码为 48kHz 立体声 PCM 驻留内存，触发时仅需进程内 Opus 编码即可推入 `AudioOutput` FIFO（预热失败不阻塞启动，首次触发时按需补合成）。
- **工具提示音（每回合最多一次）**：STT 与 omni 语音回合在首次工具调用开始执行时入队提示音，共享本回合 `ActiveTurn::playback_cancel`（不进入工具音频的 `stop_clips` 集合），插话时随本回合 TTS 流一并停声；桥接文本回合不播提示音。
- **唤醒确认音与轻量播报回合**：命中块锚点后 VAD 活跃时长不足 `WAKE_ONLY_TAIL_MS` 判为纯唤醒词（见 [唤醒门逐帧喂入，命中即插话](../../implemented/feature/2026-10-03-wakeword-per-frame-gate.md)），刷新开门窗口、入队确认音并就地登记一条 `mark_producing` 的轻量 `ActiveTurn`（带 10s 释放上限），使确认音播报期间自身回声按「忙」丢弃且支持被下一句唤醒词插话打断。

## Alternatives considered

- **触发时实时请求 TTS 或缓存未解码压缩音频**：前者承担数百毫秒网络冷启动，后者在播放热路径仍需拉起 `ffmpeg` 子进程且受已关闭的前序 `TtsSession` 制约。
- **每次工具调用都播提示音或延迟一定毫秒才播**：多工具轮次会造成提示音排队拖慢正式回复，延迟播则让短窗口内依旧沉默。
- **每池单条短语或随机抽取**：单条听感机械，随机抽取可能连续两次命中同一句且不利于确定性单测。

## Consequences

唤醒确认与工具调用在毫秒级内给出自然轮换语音反馈，且完整融入统一的回合占用与插话停声模型（见 [TTS 会话按 LLM 流创建，工具轮与最终回复各占一条](../../implemented/bug-fix/2026-10-03-tts-session-per-llm-stream.md)）。
