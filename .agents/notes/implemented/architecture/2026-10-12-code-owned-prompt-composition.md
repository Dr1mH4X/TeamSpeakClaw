# Agent Note: 提示词改为代码内有序段落装配

Status: implemented

## Problem

将模型 system 提示词与 TTS 语调提示暴露在 `config/prompts.toml` 带来了四项负担：代码内英文默认兜底与发行模板中文提示词严重分叉；`{date}` 替换散落在 `LlmEngine` 内使引擎越界兼管文本渲染；三条路由各自手拼调用者与在线列表字符串；发行打包、中英文档与配置校验都要为本不该由终端用户覆盖的内部指令面持续买单。

## Decision

删除 `prompts.toml` 及其配置加载链，新增 `src/prompt.rs` 与 `src/prompt/{sections,context}.rs` 作为模型可见文本的唯一归属：

- `PromptSection { name, order, text }` 按 `(order, name)` 升序渲染编译期段落常量，`{{name}}` 变量在装配期严格校验解析（未注册或未闭合的 `{{` 直接报错并通过 `TurnRequest::run` 的 `fail_with_notice` 告知用户，引用外的孤立 `}}` 按普通文本保留）。
- 工具跨平台路由等具体参数用法归回各 `Tool` 自身的 `description` 与参数 schema，不在 system 段落重复。
- 调用者与在线成员等易变运行期状态统一由 `context::{ts_context, nc_context}` 构造为当前 `user` 消息的 `runtime_context`，脱离 `system` 消息；TTS 语调提示固定为 `prompt::TTS_STYLE_PROMPT` 常量。

## Alternatives considered

- **保留 `prompts.toml` 并把代码默认值同步为中文全文**：仍需维护外部配置面，且用户改坏旧文件后升级无法自动获益于新工具与安全边界规则。
- **将提示词常量放进 `src/config/`**：违背 `config` 只承载用户可调设置的职责边界。
- **引入多层作用域覆盖注册表**：单机器人进程无多租户段落遮蔽需求，纯属多余间接层。
- **继续由 `LlmEngine` 执行变量替换或由各路由传 `system_prompt` 字符串**：导致渲染职责与失败通知分散在三处路由和引擎之间。
- **把 `TTS_STYLE_PROMPT` 移入 `[headless.tts]`**：等价于换个配置文件重新暴露提示词文本。

## Consequences

人设、安全边界与 TTS 风格成为编译期受测资产（段落唯一性、间距与变量完整性由 `src/prompt.rs` 单测固定），发行包配置文件收敛为 `settings.toml` 与 `acl.toml`；代价是修改机器人人设需改源码重新编译，旧部署残留的 `prompts.toml` 不再被读取。相关回合装配位置见 [LLM 回合骨架收敛为 `router/turn.rs` 单一归属](../../implemented/architecture/2026-10-03-llm-turn-module.md)。
