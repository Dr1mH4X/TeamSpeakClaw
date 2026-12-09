# AGENTS.md — Agent Notes（决策记录）

Agent Note 记录代码、类型与子系统文档承载不了的「为什么这么选、否决了哪些方案、承担了什么代价」。路径命名（`{lifecycle}/{class}/YYYY-MM-DD-<slug>.md`）、三行头部（`# Agent Note: <标题>` + 空行 + `Status:`）、`implemented`/`proposed`/`archived` 必需章节顺序、跨笔记 `../../` 根相对链接、禁 `INDEX.md`、禁 `file:line` 与禁 emoji 均由 `tests/repo_rules.rs` 强制校验。

## 类目语义边界

- `feature`：面向用户或模型的新能力。
- `bug-fix`：缺陷根因修复或复盘补洞。
- `simplification`：不增加外部能力的前提下删减代码、依赖或配置面（涵盖不改外部行为的重构，因此不单设 `refactor`）。
- `architecture`：交付源码的模块职责、并发所有权或接口结构决策。
- `process`：围绕源码的构建、CI、文档或工作流约定。
- `testing`：测试隔离策略与测试基础设施。

## 何时新增、更新、归档或删除

- **新增或就地同步**：涉及架构、并发、生命周期、音频/语音桥、重连或外部行为取舍的变更，在同一 PR 内新增或更新对应笔记。代码后续仅移动路径或调整常量时，就地同步 `implemented` 笔记中的事实引用（见 [implemented/AGENTS.md](implemented/AGENTS.md)）；推翻原决策时必须新建笔记并与旧笔记互链。
- **取代与生命周期流转**：每新增一篇笔记必须检索同主题旧记录。完全取代且无独立历史价值的旧记录在合并核心依据后删除；决策已彻底稳定、不再指导日常改动但历史依据值得留存的移入 [`archived/`](archived/AGENTS.md)；纯文案或纯机械调整不写笔记（已有则删除）。`proposed` 永不归档，放弃时转入 `rejected/` 并在 `Status: rejected — <原因>` 写明结论；`rejected` 仅在能阻止高诱惑度重复错误时保留。
- **内容约束**：`## Problem` 独立陈述问题而不预设解法；`## Alternatives considered` 必须列出真实权衡过的落选方案与放弃原因；不抄写大段源码、逐个单测函数名清单或评审过程对话。
