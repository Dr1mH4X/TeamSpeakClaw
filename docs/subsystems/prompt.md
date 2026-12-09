# 模型可见提示词装配

负责编译期 system 提示词段落渲染、运行期易变上下文快照构造，以及 TTS 风格常量供给（入口：`src/prompt.rs`、`src/prompt/`）。

## 职责

- `system_prompt()` 按 `(order, name)` 升序拼接 `PromptSection` 常量，解析 `{{name}}` 变量并省略空段落。
- `context::{ts_context, nc_context}` 将调用者身份与在线成员组装为每回合 `user` 消息内的 `runtime_context` 快照。
- 持有 `TTS_STYLE_PROMPT` 编译期常量供语音合成客户端注入。

## 关键路径与序列

`TurnRequest::run` 在每回合发起请求前调用 `prompt::system_prompt()`；变量解析失败直接按回合失败通知用户且不请求模型。调用者与在线列表经 `ts_context` 或 `nc_context` 随当前 `user` 消息下发，不进入 `system` 消息。

## 不变量

- 段落名称唯一、相邻 `order` 至少间隔 10，未注册或未闭合的 `{{name}}` 一律报错失败（引用外的孤立 `}}` 视为普通文本，替换值不做二次扫描）。
- 易变运行期状态禁入 `system` 提示词，确保 `system` 前缀不随发言人或在线列表抖动。
- 提示词与 TTS 风格均为源码常量，不暴露为用户配置文件；各工具的具体参数用法只写在 `Tool` 自身定义中，system 段落只保留无条件的外部网页不可信与按需输出链接规则。

## 相关决策

- [提示词改为代码内有序段落装配](../../.agents/notes/implemented/architecture/2026-10-12-code-owned-prompt-composition.md)
- [网页搜索与抓取按 dsh 形态渲染不可信内容](../../.agents/notes/implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)
