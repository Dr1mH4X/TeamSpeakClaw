# Agent Note: 「只喊唤醒词」判据的命中锚点与阈值

Status: proposed

## Problem

`WakewordGate`（`src/adapter/headless/wakeword.rs`）已将 `UtteranceState::has_command_tail` 的累计起点修为命中块绝对起始采样位置（`fire_sample = fed_samples_before - carry + consumed`，在 80ms 推理块 / 20ms 输入帧下回收了报告点之前最多 80ms 的块内已喂帧），并维持 `WAKE_ONLY_TAIL_MS = 200`。在该几何下，纯唤醒词的假阳性噪声余量与同声短命令本体的最短有声时长共享同一量 `m = 200 - 80 = 120ms`。

尚未消除的不确定性来自分类器自身滞后：12 块检测环（约 0.96s）需至少 2 块原始分数越过 `DETECTION_THRESHOLD = 0.3` 才触发命中（`src/adapter/headless/wakeword/model.rs`）。记唤醒词声学末端为 `T_end`、命中报告时刻为 `T_rep`，差值 `L = T_rep - T_end` 的符号与分布尚未在真实唤醒词模型上实测：若 `L` 明显为正，`(T_end, T_rep]` 区间内的短命令开头（如「唤醒词 停」「唤醒词 下一首」）会被吞掉，导致播报中被唤醒词打断后只播确认音而丢弃紧随其后的短命令；若 `L` 明显为负且绝对值超过阈值，纯唤醒词尾音会把活跃时长推过阈值，确认音分支退化为死代码。

## Proposal

基于已就绪的对齐埋点（`voice.wakeword.calibration` 与 `voice.wakeword.confirm` 输出的 `fire_sample`、`detection_block_index`、`utterance_start_sample`、`anchor_active_ms`），在配备真实分类器 ONNX 的本机环境执行固定语料标定，用实测分布替代纯几何拍脑袋的 `WAKE_ONLY_TAIL_MS`：

1. **采集双分布**：在静默与播报插话两种背景下录制四组语料（纯唤醒词、唤醒词 + 单字指令「停」、唤醒词 + 双/三字短指令「下一首」、唤醒词 + 长指令），以 `RUST_LOG=debug` 采集纯唤醒词组的 `anchor_active_ms` 上界（假阳性边界）与含命令组的 `anchor_active_ms` 下界（假阴性边界）。
2. **校准阈值或切换峰值块锚点**：若两组分布存在稳定间隔，将 `WAKE_ONLY_TAIL_MS` 设为间隔中点并把实测分位数写入常量注释；若「≥2 正块累积」引入过大方差导致重叠，改取 `CalibrationStats::peak_chunk_index`（原始分数峰值块起点）作为回补锚点重新核验分离度。

## Alternatives considered

- **O2b 将命中前整段语音纳入活跃时长累计**：唤醒词自身已有 400–700ms 有声时长，命中时恒超 200ms，确认音分支永久失效。
- **O2c 命中后出现任意单帧 VAD 活跃即判含命令**：模型原始分数常在唤醒词中段越阈，后续若干帧仍属唤醒词尾音，假阳性极高。
- **O2e 按整条 utterance 总有声时长设固定基线**：与说话人语速强耦合，长读唤醒词与快读「唤醒词 + 停」区间严重重叠，分离度劣于命中块锚点。
- **O3 在 STT 转写后剔除唤醒词再按剩余字数判定**：分类器只输出概率无短语元数据，无法可靠剥离用户自选唤醒词；每次纯唤醒多付一次 STT 延迟与费用，且对跳过 STT 的 `omni_model` 模式完全不可用。
- **O4 播确认音的同时不丢弃音频段、靠模型侧抑制纯唤醒回复**：纯唤醒每次都触发完整 STT/LLM 轮次并污染上下文历史，同样无法在 `omni_model` 下按文本可靠抑制，且要求确认音必须先于真实回合登记进 `TurnRegistry` 才不互锁。
- **未经标定直接将 `WAKE_ONLY_TAIL_MS` 下调至 120ms 或更低**：120ms 会把纯唤醒词后的假阳性噪声余量压到 40ms，轻微尾音抖动即误进 LLM。

## Acceptance criteria

- 在本机配置唤醒分类器后完成四组语料 × 静默/插话双场景的 `RUST_LOG=debug` 采样，记录两组 `anchor_active_ms` 分布分位数。
- 依据实测间隔敲定 `WAKE_ONLY_TAIL_MS`（或峰值块锚点偏移），同步更新 `src/adapter/headless/wakeword.rs` 常量注释与单测，且 `cargo test --all-targets --locked`、`cargo clippy --all-targets --locked -- -D warnings` 全绿。
- 实机验证播报中说「唤醒词 下一首」能打断播报并执行指令，单说唤醒词仅回复确认音。

## Risks

- `L = T_rep - T_end` 随社区自训练分类器与麦克风底噪变化，单一实测常量仍可能在极端慢速尾音或极短单音节指令上出现边际误判；标定注释需写明测试所用的模型与余量假设。
- 若实测证明双分布在所有锚点定义下均严重重叠，则需单独评估「可配置阈值」或「接受纯唤醒进模型」的成本，不在本提案内强行拼凑魔法数字。
