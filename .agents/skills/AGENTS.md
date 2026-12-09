# AGENTS.md — Agent 技能

本目录存放仓库内 agent 工作流定义（`.agents/skills/<name>/SKILL.md`），与 `src/tools.rs` 暴露给运行时模型的 `Tool` 无关。

- YAML frontmatter 的 ASCII `name`（与目录同名）、`description` 以及正文必含的 `## 工作流步骤`、`## 验证命令`、`## 报告要求` 顺序由 `tests/repo_rules.rs` 校验。
- `description` 只写触发时机（何时调用该技能），不写正文摘要。
- 技能正文只保留操作步骤与语义判据；仓库规则统一链向 `docs/` 或对应目录的 `AGENTS.md`，不重复抄写。
