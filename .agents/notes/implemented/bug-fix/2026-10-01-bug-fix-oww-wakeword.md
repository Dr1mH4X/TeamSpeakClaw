# Agent Note: 语音唤醒改用 OpenWakeWord 音频门（Issue #91）

Status: implemented

## Problem

早期语音唤醒依赖 STT 转写后的文本前缀匹配，存在两处根本缺陷：一是唤醒判定排在网络 STT 之后，同音错字会导致无法唤醒且静音噪声也要消耗 STT 请求；二是 `llm.omni_model` 模式将音频直送多模态模型、跳过 STT，文本前缀唤醒在该模式下彻底失效。

## Decision

引入基于 `tract` 纯 Rust ONNX 推理的音频层 `WakewordGate`（`src/adapter/headless/wakeword/`，推理核心源自 MIT 许可的 `oww_rs`）：在连接前预加载 `models/` 下的 `melspectrogram.onnx`、`embedding_model.onnx` 与用户指定的唤醒词分类器（见 [唤醒模型在连接服务器前加载](../../implemented/bug-fix/2026-10-02-wakeword-preload-before-connect.md) 及 [OpenWakeWord 前端模型退出仓库与发行归档](../../implemented/architecture/2026-10-01-process-oww-model-license.md)）。解码后的 16kHz 单声道音频先经唤醒门判定并维护每说话人 `window_secs` 开门窗口，STT 与 `omni_model` 两条语音路径共用同一道音频门，关门期间的音频在发起 caller 查询或外部 API 请求前直接丢弃。

## Alternatives considered

- **保留 STT 文本匹配并仅给 `omni_model` 单独补本地唤醒**：维护两套触发语义与配置项，且无法消除 STT 路径的转写错字漏唤醒与无效网络调用。
- **接入 C++ `onnxruntime` 动态库**：引入跨平台动态库分发、glibc/musl 兼容与 Docker 镜像体积膨胀问题；纯 Rust `tract` 对 80ms 轻量声学模型推理开销极低且保持单二进制静态可移植性。

## Consequences

STT 与多模态直传共享统一的离线音频唤醒与插话基础，无需外部动态库；使用者启用唤醒时需在 `models/` 放置三枚 ONNX 模型文件。后续逐帧插话演进见 [唤醒门逐帧喂入，命中即插话](../../implemented/feature/2026-10-03-wakeword-per-frame-gate.md)。
