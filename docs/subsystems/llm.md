# LLM 引擎与上下文

负责 OpenAI 兼容流式请求、每会话对话与音频字节历史预算、工具调用循环，以及网关体积/窗口拒绝的分类与收缩恢复契约（入口：`src/llm.rs`、`src/llm/`）。

## 职责

- 发起 `chat/completions` SSE 流式请求，累积可见文本增量与工具调用（忽略 `reasoning_content`），对空输出归类为 `LlmFailure::EmptyResponse`。
- 驱动有界工具循环：每轮迭代开始通过 `ToolExecutor::tool_schemas` 读取当前步骤的有效工具 schema，校验单轮及累计调用上限与参数字节上限，将已发生工具执行后的模型失败包装为 `ToolLoopError::AfterToolExecution`。
- 维护存储历史与 `history_for_wire` 装配视图，提供可收缩拒绝时的历史裁剪快照与取消还原。

## 关键路径与序列

1. 回合骨架通过 `build_messages` 或 `build_omni_messages` 拼接 system 提示词、`history_for_wire` 裁剪后的可见历史后缀与当前轮输入。
2. `OpenAiProvider` 序列化后做请求体字节上限预检；HTTP 413 与带窗口/体积特征的 HTTP 400 归类为 `LlmFailure::{PayloadTooLarge, ContextWindowExceeded}`。
3. 尚未执行工具的可收缩失败触发 `shrink_for_rejection_retry`（删除最早可删可见音频轮及整个不可见前缀）并重试一次；若重试期间回合被取消则调用 `restore_history` 还原快照。不可收缩失败直接向用户发送分类错误说明且不落库。

## 不变量

- 历史按 `user + assistant` 成对增删；裁剪只改变请求装配视图而不篡改存储，且最新一轮音频永不被预算逐出。
- 已执行过工具的 `AfterToolExecution` 严禁触发收缩重试，防止消息发送、踢人等副作用被重复执行。
- 收缩必须与 `history_for_wire` 共用同一可见后缀起点并连带移除不可见前缀，保证重试请求严格变小；非取消类失败保留收缩结果，避免下一回合死锁在同一体积拒绝上。
- `AudioBytes::wire_bytes` 估算值必须与 `input_audio` JSON 实际序列化字节数完全一致（由单测逐字节钉死）。
- 发送给用户的失败文案与日志不得回显上游网关原始响应体，防止泄漏凭据或引入外部注入。

## 相关决策

- [omni 音频轮进上下文历史](../../.agents/notes/implemented/feature/2026-10-02-omni-audio-context-history.md)
- [omni 音频历史的 wire 体积预算与会话自愈](../../.agents/notes/implemented/feature/2026-10-03-omni-audio-history-wire-budget.md)
- [体积重试的安全收缩与取消还原](../../.agents/notes/implemented/bug-fix/2026-10-15-payload-retry-recovery.md)
- [模型调用失败按分类路由](../../.agents/notes/implemented/architecture/2026-10-15-llm-failure-taxonomy.md)
- [LLM 回合骨架收敛为 `router/turn.rs` 单一归属](../../.agents/notes/implemented/architecture/2026-10-03-llm-turn-module.md)
- [tsbot_backend 进阶音乐子工具的回合内按需加载与出站收敛](../../.agents/notes/implemented/architecture/2026-12-14-per-turn-on-demand-music-tools.md)
