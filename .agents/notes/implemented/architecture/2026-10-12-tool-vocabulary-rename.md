# Agent Note: 代码侧 skill 词汇统一为 tool

Status: implemented

## Problem

模型可调用函数在 OpenAI 协议请求体、`ToolCall` 与 `tool_loop` 中均称为 `tool`，而在注册表、权限门与 `acl.toml` 中曾混用 `Skill` / `allowed_skills` 命名，不仅阅读代码需要来回换算，还与 `.agents/skills/` 的仓库工作流技能重名混淆。

## Decision

将代码模块（`src/tools.rs`、`src/tools/`）、核心 trait 与注册表（`Tool`、`ToolRegistry`、`ToolContext`）、权限门接口、运行日志及模型拒绝文案统一命名为 `tool`；`acl.toml` 正式配置键改为 `allowed_tools`，并在 `AclRule` 上保留 `#[serde(rename = "allowed_tools", alias = "allowed_skills")]` 兼容既有部署。面向最终用户的文档站「技能」称呼及具体工具标识名（如 `poke_client`、`music_control`）保持不变。

## Alternatives considered

- **只改注释或保留 `skills.rs` 文件名**：无法消除模块路径与类型符号上的双套词汇。
- **直接废弃 `allowed_skills` 不留 serde `alias`**：旧部署升级后规则白名单会被静默反序列化为空或报错，造成非预期权限中断。
- **保留 `type Skill = Tool` 类型别名**：无外部 crate 依赖本二进制内部类型，保留别名只会残留死词汇。

## Consequences

代码层「模型可调用工具（`src/tools/`）」与「开发侧工作流技能（`.agents/skills/`）」彻底解耦；`acl.toml` 同时兼容新旧键名，配置模板与文档统一输出 `allowed_tools`。相关提示词归属见 [提示词改为代码内有序段落装配](../../implemented/architecture/2026-10-12-code-owned-prompt-composition.md)。
