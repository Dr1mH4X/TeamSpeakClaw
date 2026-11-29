# 贡献指南

欢迎贡献。本文件不重复仓库约定，动手前请先读 [AGENTS.md](AGENTS.md) 与对应的归属文档：

- 代码架构与子系统契约：[docs/architecture.md](docs/architecture.md)、[docs/subsystems/AGENTS.md](docs/subsystems/AGENTS.md)
- 构建、测试与 git 约定：[docs/development.md](docs/development.md)、[docs/ci-cd.md](docs/ci-cd.md)
- 编码反面准则：[docs/defensive-patterns.md](docs/defensive-patterns.md)
- 非平凡变更的决策记录：[.agents/notes/AGENTS.md](.agents/notes/AGENTS.md)
- 发版日志与文档写作规范：[docs/release/AGENTS.md](docs/release/AGENTS.md)、[docs/AGENTS.md](docs/AGENTS.md)

## Issue 与安全

Bug 报告使用 [.github/ISSUE_TEMPLATE/bug_report.yml](.github/ISSUE_TEMPLATE/bug_report.yml)，功能请求使用 [.github/ISSUE_TEMPLATE/feature_request.yml](.github/ISSUE_TEMPLATE/feature_request.yml)。安全漏洞按 [SECURITY.md](SECURITY.md) 提交，不在公开 Issue 贴出 API key、token 或配置文件中的密文。

## Pull Request

创建 PR 时使用 [.github/pull_request_template.md](.github/pull_request_template.md)，填写改动描述、验证证据与 AI 使用信息；非平凡变更按 [.agents/notes/AGENTS.md](.agents/notes/AGENTS.md) 补充决策记录。
