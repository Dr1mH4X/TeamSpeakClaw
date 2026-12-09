# 开发流程

## 常用命令

- 快速检查与定向单测：`cargo check`、`cargo test --locked <模块或测试名>`
- 仓库架构与文档静态门禁：`cargo test --test repo_rules --locked`
- 全量质量门（与 CI 一致）：`cargo fmt --check`、`cargo test --all-targets --locked`、`cargo clippy --all-targets --locked -- -D warnings`
- 发布构建：`cargo build --release`

## 构建前置

`proto/voice.proto` 与 Opus 编解码均随 Cargo 内置依赖构建，本机无需安装 `protoc` 或 `libopus`；仅需系统基础 C 编译器（供 `ring` 与 `tract-linalg` 编译），启用 TTS 解码时运行环境需具备 `ffmpeg`。

## 编码与测试习惯

- 只改动当前任务涉及的代码，不顺手给无关函数补注释或重排格式；中文注释只在意图不直观的约束处书写，不复述代码字面动作。
- 按变更面跑最小相关测试集：改单个子模块跑对应单测，改文档、规则、配置模板或发版说明跑 `cargo test --test repo_rules --locked`（涉及配置或工具名时加跑 `config` / `tools` 单测）。

## Git 提交

采用 Conventional Commits（`feat` / `fix` / `docs` / `style` / `refactor` / `perf` / `test` / `chore` / `ci`，可选 scope），不附加无意义的模板化尾注。
