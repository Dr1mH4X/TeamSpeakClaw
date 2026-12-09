# Agent Note: 决策记录按生命周期与类目分树并入库

Status: implemented

## Problem

早期决策记录平铺在未入库的本地 `.agents/notes/` 目录，既无法从路径分辨变更类别，也无法随代码 PR 一并评审和从 Git 历史回溯当时的取舍依据。

## Decision

将 `.agents/notes/` 与 `.agents/skills/` 纳入版本控制，按 `{lifecycle}/{class}/YYYY-MM-DD-<slug>.md` 两维目录组织（生命周期：`proposed`、`implemented`、`rejected`、`archived`；类目：`feature`、`bug-fix`、`simplification`、`architecture`、`process`、`testing`），不维护易冲突的集中式 `INDEX.md`。跨笔记链接统一从笔记根以 `../../<lifecycle>/<class>/...` 书写，保证文件跨生命周期移动后链接不断；路径分类、三行头部、必需章节骨架与链接解析由 `tests/repo_rules.rs` 自动校验。

## Alternatives considered

- **继续 gitignore `.agents/` 或仅入库 `implemented/`**：评审期看不到提案与否决依据，代码与决策记录各自漂移。
- **平铺目录加正文状态字段或维护集中式 `INDEX.md`**：平铺目录移动状态不直观，集中索引则会让并发分支频繁产生合并冲突。

## Consequences

架构与行为取舍随同一 PR 入库评审，状态流转直接体现为 Git 文件移动，格式与链接完整性由 `cargo test --test repo_rules --locked` 守门。
