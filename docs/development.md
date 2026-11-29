# 开发流程

## 常用命令

- 构建发布版：`cargo build --release`
- 快速检查：`cargo check`
- 静态检查：`cargo clippy --all-targets --locked -- -D warnings`
- 测试：`cargo test --all-targets --locked`
- 格式化：`cargo fmt`（CI 另跑 `cargo fmt --check`）
- 清理：`cargo clean`

## 构建依赖

`build.rs` 用 `protoc-bin-vendored` 定位 protoc 并交给 `tonic_build` 编译 `proto/voice.proto`，本机无需预装 protoc。Opus 编解码由纯 Rust `rusty-opus` 在 Cargo 内完成编译。

系统编译器与运行时依赖：Linux/macOS 使用系统自带 `gcc`/`clang`（供 `ring` 与 `tract-linalg` 的 `cc` 构建使用）；Docker 构建在 `rust:alpine` 内安装 `musl-dev gcc protoc` 并显式设置 `ENV PROTOC=/usr/bin/protoc`，运行时镜像基于 `alpine:3.20` 并安装 `ca-certificates ffmpeg tzdata`。具体构建流程见 [ci-cd.md](ci-cd.md)。

## 开发流程

动手前先读完相关文件与全部需求；只修改当前任务涉及的文件，不给未改动的代码补 docstring 或类型注解，避免无谓 diff。

注释与文档用中文（代码标识符除外），注释尽量少，只在逻辑不清晰处添加，不写行间散文。新增文件时与 `src/` 现有模块组织保持一致；临时文件用后及时删除。

## 测试约定

单测与实现同文件，放在尾部 `#[cfg(test)] mod tests { use super::*; }` 块中，测试名称用描述性的英文 `snake_case`。同步测试用 `#[test]`，异步测试用 `#[tokio::test]`，断言只用 `assert!` / `assert_eq!`。

提交改动时按变更面选最小测试集：跑改动所在模块及其直接依赖即可，只改文档或配置时不重跑整套测试。CI 的 `quality` 门跑 `cargo fmt --check`、`cargo test --all-targets --locked` 与 `cargo clippy --all-targets --locked -- -D warnings`，见 [ci-cd.md](ci-cd.md)。

## git 约定

提交用 Conventional Commits 格式，类型取自 `feat / fix / docs / style / refactor / perf / test / chore / ci`，可选 scope。示例：`feat: add poke_client skill`、`docs: align AGENTS.md with current architecture`、`fix: serialize TTS turns in voice router`。发版日志按这些提交归纳，规则见 [release/AGENTS.md](release/AGENTS.md)。

编码准则（FAILFAST、YAGNI、DRY、禁警告压制、类型安全优先）见 [defensive-patterns.md](defensive-patterns.md)。
