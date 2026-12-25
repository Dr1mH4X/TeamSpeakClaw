# AGENTS.md

TeamSpeakClaw 是单二进制 Rust 聊天机器人，集成 TeamSpeak 无头客户端（含进程内 gRPC 语音桥）与通用多平台 IM 连接器（Telegram、Satori 等），通过 OpenAI 兼容接口驱动工具调用。

## 工作前置约定

- 改动 `src/` 前先读 [docs/architecture.md](docs/architecture.md) 与 [docs/defensive-patterns.md](docs/defensive-patterns.md)；涉及生命周期、并发、音频/语音桥或重连时，同时核对 [docs/subsystems/](docs/subsystems/AGENTS.md) 对应专页。
- API key、token 等敏感配置只放在运行目录 `config/` 下，禁入 git 与日志；排障时只查键结构（如 `jq 'keys'`），不读取密文内容。
- 架构分层、单一出站入口、配置与工具同步、文档链接及格式门禁由 `Cargo.toml` lints、`clippy.toml` 与 `tests/repo_rules.rs` 强制校验；反复出现的违规模式应转化为测试或 lint，不靠新增文档条目堆叠。

## 文档索引

- [docs/AGENTS.md](docs/AGENTS.md)：文档分层归属与写作判据。
- [docs/architecture.md](docs/architecture.md)：分层拓扑、数据流与子系统索引。
- [docs/development.md](docs/development.md)：日常命令、最小测试选择与提交规范。
- [docs/ci-cd.md](docs/ci-cd.md)：GitHub Actions 门禁、构建与发版拓扑。
- [docs/release/AGENTS.md](docs/release/AGENTS.md)：面向终端用户的发版说明规范。
- [.agents/notes/AGENTS.md](.agents/notes/AGENTS.md)：架构与行为取舍记录（Agent Note）判据。
- [.agents/skills/AGENTS.md](.agents/skills/AGENTS.md)：可复用 agent 工作流规范。
