# AGENTS.md

TeamSpeakClaw 是 Rust 编写的单二进制聊天机器人：集成 TeamSpeak 无头客户端（内置 gRPC 语音桥）与 NapCat OneBot 11（QQ）双入站适配器，通过 OpenAI 兼容接口驱动 LLM 工具调用。改动 `src/` 代码前先读 [docs/architecture.md](docs/architecture.md)；文档维护遵循 [docs/AGENTS.md](docs/AGENTS.md)。

## 常用命令

构建与质量门（`cargo build --release`、`cargo check`、`cargo test --all-targets --locked`、`cargo clippy --all-targets --locked -- -D warnings`、`cargo fmt`）与构建依赖见 [docs/development.md](docs/development.md)。

## 敏感配置

API key 等敏感配置放在 `config_dir()`（`exe_dir().join("config")`），不进 git、不写入日志；读取敏感文件只取结构（如 `jq 'keys'`），不整读内容。

## 关键约束

- 改生命周期、并发、音频/语音桥、重连相关代码前，先读 [docs/defensive-patterns.md](docs/defensive-patterns.md) 与 [docs/subsystems/](docs/subsystems/AGENTS.md) 对应专页。
- 文本发送统一走 `src/adapter/headless/text_util.rs` 的 `send_text_message()`；语音桥文本接管判定统一走 `should_route_text_through_bridge()`；system 提示词与 TTS 风格提示是 `src/prompt/` 的源码常量，不由用户配置。
- 根 `AGENTS.md` 只放全局 standing orders；具体事实留在 `docs/` 各归属地，目录级规则留在对应目录的 `AGENTS.md`。

## 文档导航

- [docs/AGENTS.md](docs/AGENTS.md) — 文档分层归属、写作规则与精简版 slop checklist。
- [docs/architecture.md](docs/architecture.md) — 架构索引、分层规范、入口流与组件图。
- [docs/subsystems/AGENTS.md](docs/subsystems/AGENTS.md) — 子系统契约、关键序列与不变量。
- [docs/development.md](docs/development.md) — 构建命令、构建依赖、开发流程、测试约定与 git 约定。
- [docs/defensive-patterns.md](docs/defensive-patterns.md) — 编码反面准则（FAILFAST、YAGNI、DRY、警告压制、类型安全）。
- [docs/ci-cd.md](docs/ci-cd.md) — GitHub Actions workflow 触发条件、构建矩阵与发布流程。
- [docs/release/AGENTS.md](docs/release/AGENTS.md) — 发版日志格式、写法规则与生命周期。
- [.agents/notes/AGENTS.md](.agents/notes/AGENTS.md) — 决策记录的目录布局、分类与核查清单。
- [.agents/skills/AGENTS.md](.agents/skills/AGENTS.md) — agent 侧复用工作流（`SKILL.md`）规范。
