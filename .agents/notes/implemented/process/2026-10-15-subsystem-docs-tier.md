# Agent Note: 模块明细按子系统分页，架构文档只做索引

Status: implemented

## Problem

单篇 `docs/architecture.md` 若同时承载顶层拓扑与各模块跨文件契约，要么膨胀成巨型流水账淹没全局视角，要么被迫删减关键并发与状态机不变量，让维护者失去跨文件约束的查阅位置。

## Decision

将 `docs/architecture.md` 收敛为分层边界、数据流与子系统索引表；跨文件契约、关键序列与运行期不变量按代码归属拆入 `docs/subsystems/*.md`（每篇固定 `职责 → 关键路径与序列 → 不变量 → 可选的相关决策` 四节，规则见 [docs/subsystems/AGENTS.md](../../../../docs/subsystems/AGENTS.md)）。索引表与子系统文件集合的一一对应及四节结构由 `tests/repo_rules.rs` 自动校验。

## Alternatives considered

- **把所有契约塞回单篇 `architecture.md` 或完全交由单文件源码注释**：前者损害全局可读性，后者无法集中表达横跨路由、适配器与引擎的时序不变量。
- **在 `src/` 各子目录下放 `README.md`**：单 crate 模块树随重构调整频繁，且易沦为源码模块注释的重复抄写。

## Consequences

全局拓扑与子系统深层不变量分层解耦，新增或拆分子系统时由 `tests/repo_rules.rs` 强制保持与 `docs/architecture.md` 索引同步。
