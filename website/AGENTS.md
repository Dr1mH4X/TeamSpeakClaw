# AGENTS.md — 文档站

- `website/docs/*.md`（`zh-Hans`）是唯一源文，`website/i18n/en/docusaurus-plugin-content-docs/current/*.md` 是英文镜像；同一次提交同步修改，保持行数、标题层级、代码块与表格行数一致（由 `tests/repo_rules.rs` 与 `src/tools.rs` 校验）。
- 导航、页脚、侧边栏与通用界面文案翻译位于 `website/i18n/en/` 对应 JSON 文件。
- 文档站只写面向终端用户的部署、配置与使用说明，不写内部模块划分或历史变更过程。
- 包管理与运行时统一使用 `bun`（≥ 1.4.3，`bun.lock`），本地预览运行 `bun --bun run start`，构建验证运行 `bun --bun run build`。
