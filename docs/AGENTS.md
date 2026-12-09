# AGENTS.md — 文档标准

每类事实只保留一个归属地，其他文档用相对链接引用，不跨文件复述；可由编译器、Clippy 或 `tests/repo_rules.rs` 机械判定的规则直接写成代码检查，不再保留散文条款。

## 分层归属

| 位置 | 归属内容 |
|---|---|
| 根 `AGENTS.md` | 全局前置约定与顶层导航 |
| `docs/architecture.md` | 分层边界、入站数据流、子系统索引与拓扑图 |
| `docs/subsystems/*.md` | 跨文件契约、关键序列与运行期不变量（见 [subsystems/AGENTS.md](subsystems/AGENTS.md)） |
| `docs/development.md` | 日常开发命令、最小测试选择与提交约定 |
| `docs/defensive-patterns.md` | 编译器无法自动拦截的编码取舍准则 |
| `docs/ci-cd.md` | GitHub Actions 触发职责与制品边界 |
| `docs/release/*.md` | 面向终端用户的版本发布说明（见 [release/AGENTS.md](release/AGENTS.md)） |
| `.agents/notes/` | 代码与注释承载不了的架构取舍与被否决方案（见 [.agents/notes/AGENTS.md](../.agents/notes/AGENTS.md)） |
| `.agents/skills/` | agent 可复用操作工作流（见 [.agents/skills/AGENTS.md](../.agents/skills/AGENTS.md)） |
| `website/` | 面向终端用户的安装、配置与使用文档（见 [website/AGENTS.md](../website/AGENTS.md)） |

## 写作判据

- 陈述当前状态：架构与子系统文档只写当前机制，不写「之前/现在/不再/已迁移」等变更历史或 PR 编号。
- 一段一物理行：自然段不硬换行，表格、列表与代码块保持标准 Markdown 结构。
- 具体直白：用明确概念（如「响应字段」「模块导出」「JSON 校验」）替代模糊隐喻（如「响应形状」「校验边界」），删掉无行为差异的强调词、思维链推导残留与评审对话痕迹。
- 引用代码写模块路径与符号名（如 `src/router/turn.rs` 的 `TurnPermit::reserve`）；相对链接有效性、禁 `file:line`、禁 emoji 与各目录结构骨架均由 `tests/repo_rules.rs` 自动校验。
