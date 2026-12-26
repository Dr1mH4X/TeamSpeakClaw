# 模型可见提示词装配

负责编译期 system 提示词段落渲染、运行期易变上下文快照构造，以及 TTS 风格常量供给（入口：`src/prompt.rs`、`src/prompt/`）。

## 职责

- `system_prompt()` 按 `(order, name)` 升序拼接 `PromptSection` 常量，解析 `{{name}}` 变量并省略空段落。
- `context::{RuntimeContext, ts_context_with_extras, im_context_with_extras, format_local_now}` 按 `field_order`（`CALLER` < `TIME` < `ONLINE` < `MEMORY`）将调用者身份、可选本地时间（`[schedule]` 启用时为 `Now: YYYY-MM-DDTHH:MM±HH:MM`）、在线成员与可选热记忆快照（`[memory]` 启用且非空时为 `MemoryStore::render_hot_context` 渲染的 `<= 800` 字符频道与发言人记忆）组装为每回合 `user` 消息内的 `runtime_context`。
- 持有 `TTS_STYLE_PROMPT` 编译期常量供语音合成客户端注入。

## 关键路径与序列

`TurnRequest::run` 在每回合发起请求前调用 `prompt::system_prompt()`；变量解析失败直接按回合失败通知用户且不请求模型。三条入站路径（`ts_router.rs`、`im_router.rs`、`voice_router.rs`）统一经 `router::build_turn_extras` 组装可选 `TIME` 与 `MEMORY` 字段，并由 `ts_context_with_extras` 或 `im_context_with_extras` 随当回合 `user` 消息下发，既不进入 `system` 消息，也不写入 `ContextWindow` 对话历史。

## 不变量

- 段落名称唯一、相邻 `order` 至少间隔 10，未注册或未闭合的 `{{name}}` 一律报错失败（引用外的孤立 `}}` 视为普通文本，替换值不做二次扫描）。
- 易变运行期状态（调用者、本地时间、在线列表与热记忆）禁入 `system` 提示词，`system_prompt()` 静态段落保持不变，确保 `system` 前缀不随发言人、时间或记忆抖动；`RuntimeContext::render` 严格丢弃空串与纯空白字段，未启用或无内容时不输出占位符。
- 提示词与 TTS 风格均为源码常量，不暴露为用户配置文件；各工具的具体参数用法只写在 `Tool` 自身定义中，system 段落只保留无条件的外部网页不可信与按需输出链接规则。

## 相关决策

- [提示词改为代码内有序段落装配](../../.agents/notes/implemented/architecture/2026-10-12-code-owned-prompt-composition.md)
- [网页搜索与抓取按 dsh 形态渲染不可信内容](../../.agents/notes/implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)
- [持久化记忆、跨平台身份映射与确定性定时提醒](../../.agents/notes/implemented/feature/2026-12-26-persistent-memory-and-schedule.md)
