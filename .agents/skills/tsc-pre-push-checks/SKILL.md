---
name: tsc-pre-push-checks
description: 推送分支、强推、将 PR 标为可评审或声明检查通过前使用；按实际 diff 选择最小完备验证集并核对远端状态。
---

# 推送前检查

命令与编码规范见 [docs/development.md](../../../docs/development.md)、[docs/defensive-patterns.md](../../../docs/defensive-patterns.md) 与 [.github/workflows/ci.yml](../../../.github/workflows/ci.yml)。

## 工作流步骤

1. **划定变更面**：检查 `git status --short --branch` 与相对目标分支的 `git diff --stat`。
2. **执行最小完备验证**：
   - 改动单个 `src/` 子模块：运行对应模块及直接下游单测（`cargo test --locked <前缀>`）。
   - 改动生命周期、并发门禁、音频/语音桥、重连或跨层接口：运行 `cargo test --all-targets --locked` 与 `cargo clippy --all-targets --locked -- -D warnings`。
   - 改动文档、技能、笔记、发版说明、示例配置或 `website/docs/`：运行 `cargo test --test repo_rules --locked`（涉及配置键或工具名时加跑 `cargo test --locked config`、`cargo test --locked tools`；改 `website/` 时加跑 `bun --bun run --cwd website build`）。
   - 仅当准备合入、排查 CI 故障或跨多模块改动时补跑 `cargo fmt --check`。
3. **安全重写历史**：需改写远端历史时先读取远端精确 OID，使用 `git push --force-with-lease=<branch>:<oid>`，禁用裸 `--force`。
4. **推送后核验**：确认本地 `HEAD` 与远端分支引用一致，并查询 `gh pr checks`。

## 验证命令

```sh
git status --short --branch
cargo test --test repo_rules --locked
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
gh pr checks
```

## 报告要求

说明变更路径、执行的检查命令与结果、未跑项及原因、本地与远端 OID 是否一致，以及 `gh pr checks` 真实状态（`pending` 如实报 `pending`）。
