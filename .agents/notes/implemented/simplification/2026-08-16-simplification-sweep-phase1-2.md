# Agent Note: 简化走查阶段 1-2（死面清理与路由骨架统一）

Status: implemented

## Problem

早期代码库积累了三类冗余：未被消费的 Cargo 直接依赖与 `proto/voice.proto` 死消息/字段（`Ping`、`PlaybackEvent`、`LogEvent` 等）；只做透传的薄壳类型与恒真字段；以及 TS、NapCat、语音三处各自重复实现的工具鉴权派发、超时任务回收与在线成员解析逻辑。

## Decision

移除无直接调用的外部依赖、`voice.proto` 死管道与无行为差异的包装类型；将带 ACL 校验的工具执行统一收口至注册表单一入口，异步任务回收抽入 `src/adapter/reconnect.rs`，在线客户端列表格式化与回复模式映射收归共享函数（后续回合驱动进一步收敛至 `src/router/turn.rs`，见 [LLM 回合骨架收敛为 `router/turn.rs` 单一归属](../../implemented/architecture/2026-10-03-llm-turn-module.md)）。

## Alternatives considered

- **一并折叠 `llm.rs` / `config.rs` 的 `pub use` 聚合导出**：两者作为稳定的子系统顶层入口被广泛引用，保留聚合导出比打散全仓导入路径更清晰。
- **删除单生产实现的 `LlmProvider` 与 `ToolExecutor` trait**：两者是 `tool_loop` 与回合骨架在不启动真实 HTTP 服务下做确定性单测的核心隔离接缝，必须保留。
- **允许从 NapCat（QQ）跨平台调用 `kick_client` / `ban_client` / `move_client`**：管理操作紧耦合 TeamSpeak 在线会话与目标组保护，定位为 TeamSpeak 专属工具，在 NapCat 侧显式返回不支持错误。

## Consequences

精简了编译依赖树与 protobuf 生成面，同时保留了顶层模块聚合入口与单测依赖注入 trait 接缝。
