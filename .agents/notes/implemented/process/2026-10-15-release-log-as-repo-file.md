# Agent Note: 发版日志是仓库文件而非生成产物

Status: implemented

## Problem

基于提交标题自动生成的 Changelog 只能机械罗列开发侧提交主题，既无法提炼面向终端用户的实际体验变化，也写不出「旧配置文件已废弃、请手动补某项 ACL 权限」这类升级指引，且无法在发版前随 PR 评审。

## Decision

每个版本的 GitHub Release 正文作为受管文件 `docs/release/<tag>.md` 随发版改动一并提交（规则见 [docs/release/AGENTS.md](../../../../docs/release/AGENTS.md)）。`.github/workflows/release.yml` 在推送 `v*` tag 时读取该文件并校验首行，缺失或格式不符即终止发布；面向用户的禁词（「这一版」「接线」「落盘」等）、禁内部路径及分类顺序由 `tests/repo_rules.rs` 在日常测试与 CI 中自动拦截。tag 发布后文件冻结。

## Alternatives considered

- **使用 `git-cliff` 或 GitHub 自动生成 Release Notes**：受限于单条 commit 标题粒度，内部重构刷屏且缺少面向用户的升级动作判断。
- **发布时在网页端手工填写正文**：脱离版本控制与 PR 评审，事后无法在仓库内检索核对各版本对外说明。

## Consequences

发版前必须先写好并通过 `repo_rules` 门禁校验的 `docs/release/<tag>.md`，杜绝空正文或满篇工程黑话的 Release 上线。
