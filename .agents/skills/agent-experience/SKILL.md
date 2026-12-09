---
name: agent-experience
description: 新增或修改 src/tools/ 中的模型工具定义（名称、描述、参数 schema）或 src/prompt/ 中的 system 提示词段落时使用，确保能力易发现且上下文开销可控。
---

# 模型可见能力设计准则

工具实现与提示词归属见 [工具系统与权限门](../../../docs/subsystems/tools.md) 与 [模型可见提示词装配](../../../docs/subsystems/prompt.md)。

## 工作流步骤

1. **按需暴露上下文**：先给出工具用途、可执行动作与前置权限/破坏性约束；返回结果保持有界，附带少量高概率需要的邻近信息，截断时显式注明及取回详情的方式。
2. **写行为不写实现**：描述输入与可观察结果，省略模型能从常规报错推断的常识以及内部模块、包装标记等实现细节。
3. **参数规则归参数**：默认值、合法区间、互斥或配对关系直接写在该参数的 schema 描述上；随配置开关变化的能力差异体现在动态生成的参数 schema 中（如 `web_search` 按 provider 暴露参数）。
4. **单点陈述并量化开销**：工具用法不重复写进 `src/prompt/sections.rs`，跨工具不交叉复述规则；改动前后对比渲染出的 `system_prompt()` 与 `to_tool_schemas()` 字符或 token 变化。

## 验证命令

```sh
cargo test --locked prompt
cargo test --locked tools
cargo clippy --all-targets --locked -- -D warnings
```

## 报告要求

说明修改的工具或提示词段落、模型侧可观察差异，以及首轮 system 提示词或工具 schema 的体积前后变化（未测量时如实注明）。
