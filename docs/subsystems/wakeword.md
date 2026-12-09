# 唤醒门

负责在 `[headless.wakeword]` 启用时对 16kHz 单声道语音帧执行流式 OpenWakeWord 推理，维护每说话人开门窗口与「只喊唤醒词」裁决（入口：`src/adapter/headless/wakeword.rs`、`src/adapter/headless/wakeword/`）。

## 职责

- 跨帧累积 80ms 块喂入 ONNX 前端与分类器，命中时产出命中块绝对起始采样锚点（`fire_sample`）并刷新该说话人的 `window_secs` 开门窗口。
- 统计命中块锚点及之后的 VAD 活跃毫秒数（含块内已喂帧回补），在断句收尾时一次性给出 `WakeVerdict { open, detected, wakeword_only, .. }`。
- 按容量与空闲优先级管理说话人会话表和有界推理实例池。

## 关键路径与序列

`VoiceRouter` 收帧路径逐帧调用 `WakewordGate::feed`：帧内命中立即触发插话停声；VAD 断句收尾时调用只读清零的 `take_utterance_verdict` 随完整语音段送入准入队列，交由 `decide_wakeword_action` 映射为丢弃、确认音或正常对话。

## 不变量

- `detected` 与 `open` 独立报告：窗口内再次说唤醒词仍置 `detected = true` 并顺延窗口，保证播报期间可凭唤醒词插话打断。
- 「只喊唤醒词」仅累计命中块绝对起点及之后的 VAD 活跃时长，锚点前语音与尾随静音帧均不计入；收尾取裁决不得重复喂入音频。
- 跨帧不足一块的 PCM 余量与累计采样计数在 utterance 切换及推理实例池驱逐时保持连续；容量淘汰按「已收段 → 在飞未命中 → 在飞已命中」次序驱逐，保护尚未取走裁决的命中会话。

## 相关决策

- [唤醒裁决的累计与拼装归唤醒门](../../.agents/notes/implemented/architecture/2026-10-04-wake-verdict-owned-by-gate.md)
- [唤醒门逐帧喂入，命中即插话](../../.agents/notes/implemented/feature/2026-10-03-wakeword-per-frame-gate.md)
- [窗口内再次命中唤醒词即插话（打断当前回合）](../../.agents/notes/implemented/feature/2026-10-02-voice-wakeword-barge-in.md)
- [唤醒阈值固定为常量](../../.agents/notes/implemented/simplification/2026-10-02-wakeword-threshold-constant.md)
- [「只喊唤醒词」判据的命中锚点与阈值](../../.agents/notes/proposed/bug-fix/2026-10-03-wakeword-only-command-tail.md)
