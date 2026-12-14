---
name: agent-experience
description: 新增或修改 src/tools/ 中的模型工具定义（名称、描述、参数 schema）或 src/prompt/ 中的 system 提示词段落时使用，确保能力易发现且上下文开销可控。
---

# 模型可见能力设计准则

工具实现与提示词归属见 [工具系统与权限门](../../../docs/subsystems/tools.md) 与 [模型可见提示词装配](../../../docs/subsystems/prompt.md)。

## 工作流步骤

1. **控制 `tool_schemas` 粒度与体积预算**：优先一职责一工具或共享参数族，避免将多组参数正交的动作堆进同一扁平 schema；常驻工具按名称升序导出，单工具紧凑 JSON schema（含按需子工具）不超过 `2,500` 字符、全开常驻 `to_tool_schemas()` 总长不超过 `8,000` 字符（由 `src/tools.rs` 单测强制门禁）。
2. **长尾能力按需加载并保护前缀**：动作集大或低频能力拆分为高内聚子工具，经回合内 `ToolExecutor::tool_schemas` 与 `TurnToolState` 按需加载；常驻入口用紧凑单行目录列出可加载模块，新加载子工具只按确定性顺序追加在常驻列表末尾并在回合结束自动释放，同时受父工具 ACL 与未加载拒调约束。
3. **显式声明破坏性与有界输出**：先给出工具用途、可执行动作与前置权限约束；不可逆删除、清空或默认覆盖类动作必须在工具与参数描述中明确后果与用户授权前提；返回结果与上游错误体保持有界，截断时显式注明及缩小范围的方式。
4. **写行为不写实现、参数规则归参数**：描述输入与可观察结果，省略模型能从常规报错推断的常识以及内部模块、包装标记等实现细节；默认值、合法区间、互斥或配对关系直接写在该参数的 schema 描述上，随配置开关变化的能力差异体现在动态生成的参数 schema 中（如 `web_search` 按 provider 暴露参数）。
5. **单点陈述并量化开销**：工具用法只写在自身 `description` 与参数 schema，不写入 `src/prompt/sections.rs`，跨工具不交叉复述规则；改动前后对比渲染出的 `system_prompt()` 与 `to_tool_schemas()` 字符或 token 变化。

## 验证命令

```sh
cargo test --locked prompt
cargo test --locked tools
cargo clippy --all-targets --locked -- -D warnings
```

## 报告要求

说明修改的工具或提示词段落、模型侧可观察差异，以及首轮 system 提示词或工具 schema 的体积前后变化（未测量时如实注明）。
