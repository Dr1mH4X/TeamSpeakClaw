# 工具系统与权限门

负责模型可调用 `Tool` 的注册、ACL 白名单 schema 过滤与二次鉴权、受保护服务器组目标校验，以及外部网页结果的安全隔离（入口：`src/tools.rs`、`src/tools/`、`src/permission.rs`）。

## 职责

- `ToolRegistry` 从 `DEFAULT_TOOLS` 按配置开关注册工具，依据 `PermissionGate` 白名单导出排序后的函数 schema 并派发执行。
- `PermissionGate` 叠加匹配 `acl.toml` 的服务器组与频道组规则（NapCat 通过虚拟组 ID 映射），判定可用工具集与 `can_target` 管理权限。
- `web_search` 与 `web_fetch` 归一化外部结果为不可信数据格式；`web_fetch` 实施公网 DNS 钉扎、同源重定向限制与 HTML 活动/隐藏节点剥离。

## 关键路径与序列

1. 回合开始时按调用者组列表调 `get_allowed_tools` 生成当轮可见 schema；模型返回 `ToolCall` 后，`execute_tool` 再次复检白名单再执行具体 `Tool`，将错误转为普通工具结果字符串返回给模型而不断流。
2. 管理类工具内部复调 `can_target` 拦截针对 `protected_group_ids` 的未授权操作；语音回放直呼命令复用同一 `voice_replay` 白名单。

## 不变量

- Schema 暴露与 `execute_tool` 执行期共用 `is_tool_allowed` 雙重校验；无任何规则命中时白名单默认为空（默认拒绝）。
- 目标属于 `protected_group_ids` 时，调用者必须命中显式 `can_target_admins = true` 的规则才可放行。
- TeamSpeak 专属工具在 NapCat 上下文中显式返回不支持错误，不做静默降级。
- `web_search` 与 `web_fetch` 输出必须冠以不可信外部数据声明并标记 `trust: "untrusted_external"`，且不向模型回显上游原始错误响应体。
- `web_fetch` 的公网校验为 fail-closed：DNS 任一应答落入私网、回环、链路本地或保留地址即整次拒绝，连接必须钉扎到已校验 IP，重定向仅限同源 HTTP(S) 并逐跳复验。

## 相关决策

- [代码侧 skill 词汇统一为 tool](../../.agents/notes/implemented/architecture/2026-10-12-tool-vocabulary-rename.md)
- [联网搜索服务显式选择](../../.agents/notes/implemented/feature/2026-10-17-optional-parallel-search.md)
- [网页搜索与抓取按 dsh 形态渲染不可信内容](../../.agents/notes/implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)
