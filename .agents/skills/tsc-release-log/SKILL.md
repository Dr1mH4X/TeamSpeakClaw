---
name: tsc-release-log
description: 发版前编写或润色 docs/release/<tag>.md 的 GitHub Release 说明时使用；从 git 提交提炼终端用户可感知的结果，剔除内部工程黑话与废话。
---

# 编写发版说明

格式、禁词与生命周期定义见 [docs/release/AGENTS.md](../../../docs/release/AGENTS.md)，CI 发版逻辑见 [docs/ci-cd.md](../../../docs/ci-cd.md)。首行格式、分节顺序、禁用词（「这一版」「本版本」「接线」「落盘」等）及源码路径泄漏均由 `tests/repo_rules.rs` 自动拦截。

## 工作流步骤

1. **确认 tag 与提交范围**：tag 未指定时按 `git describe --tags --abbrev=0` 到 `HEAD` 的变更按 semver 推导并与用户确认，不凭空编造版本号。
2. **站在用户视角提炼结果**：逐条审阅 `git log <prev_tag>..HEAD`（含 `git show <sha>` 与合并 PR 号 `#N`）。只保留终端用户能直接使用、感知或排障的变化；纯内部重构、模块拆分、测试与开发文档维护直接略过（仅把影响安装编译或平台兼容的依赖变更简短归入 `## 其他`）。
3. **去工程腔与去废话**：总述直接写具体变化，禁写「这一版」「本版本」「本次更新」「无需额外操作」等废话；条目不出现函数/结构体名、`src/` 路径、`.rs` 文件名、gRPC/协议内部符号或「接线」「补齐」「落盘」「收拢」「兜底」等黑话，只保留用户实际接触的配置键、命令名或 CLI 参数。
4. **核对升级动作与贡献者**：仅当用户必须改配置、参数、权限或挂载目录时写 `## 升级注意`（否则整节省略）；从提交作者提取人类贡献者 `@handle`（排除 bot）。
5. **写入与发布**：保存为 `docs/release/<tag>.md` 并运行验证门禁；需要手动同步已有 GitHub Release 时执行 `gh release edit`。

## 验证命令

```sh
git fetch --tags
cargo test --test repo_rules --locked

# 手动同步已有 GitHub Release（按需）
gh release edit <tag> --title "Release <tag>" --notes-file "docs/release/<tag>.md"
```

## 报告要求

给出目标 tag、首行标题、提交范围、各分类条目数、是否含 `## 升级注意`、贡献者名单，以及被刻意略过的纯内部提交概述。
