# Agent Note: LLM 回合骨架收敛为 `router/turn.rs` 单一归属

Status: implemented

## Problem

TeamSpeak 文本、NapCat、语音 STT 与语音 omni 四处调用点曾各自复制一套回合驱动逻辑，导致门禁获取、消息拼装、网关 413 音频收缩自愈、错误提示与历史落库行为分叉（例如 NapCat 缺失音频自愈，且曾将后端报错文案当成正常助手回复写入上下文历史）。

## Decision

新增 `src/router/turn.rs` 统一承载回合策略：调用点在事件循环内完成同步预检后，用 `TurnPermit::reserve` 占全局容量并领到达顺序票据（见 [同会话回合按到达顺序取锁](../../implemented/bug-fix/2026-10-04-turn-arrival-order-tickets.md)）；`TurnRequest::run` 统一负责提示词渲染、基于 `TurnInput::{Text, Audio}` 的消息装配与成对落库、工具循环、体积拒绝单次收缩重试，以及经 `TurnSink` 发送失败说明（仅 `TurnError::Cancelled` 与 `TurnError::ReplyFailed` 不补发说明）。TTS 流收尾保留在 `VoiceRouter` 调用侧，不为单一调用方扩大回合模块接口。

## Alternatives considered

- **仅抽取落库函数、保留带/不带自愈的双入口**：仍需维护冗余参数包装，且让不同适配器在自愈能力上继续分裂。
- **用平台枚举替代 `TurnSink` trait**：会把 TS 目标模式、NapCat 群/@ 格式与语音桥 gRPC 通知细节反向耦合进通用回合层。
- **将输入体积预检与 TTS settle 钩子一并塞入 `turn.rs`**：语音路径必须在预检通过后才能 `mark_producing` 与初始化 TTS 回调，前置预检留在各路由入口更清晰，TTS 钩子则属单调用方过度抽象。
- **将 `ReplyFailed` 合并进 `Failed`**：投递失败并非模型故障，合并会扭曲各适配器的日志级别与上游错误归因。

## Consequences

四条入站路径共享同一套不变量：空回复与投递失败均不写入历史，模型失败统一向用户投递分类说明且不污染上下文。相关体积预算与失败分类见 [omni 音频历史的 wire 体积预算与会话自愈](../../implemented/feature/2026-10-03-omni-audio-history-wire-budget.md) 与 [模型调用失败按分类路由](../../implemented/architecture/2026-10-15-llm-failure-taxonomy.md)。
