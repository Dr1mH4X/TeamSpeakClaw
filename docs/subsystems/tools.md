# 工具系统与权限门

负责模型可调用 `Tool` 的注册、ACL 白名单 schema 过滤与二次鉴权、受保护服务器组目标校验，以及外部网页结果的安全隔离（入口：`src/tools.rs`、`src/tools/`、`src/permission.rs`）。

## 职责

- `ToolRegistry` 从 `DEFAULT_TOOLS` 按配置开关注册工具，依据 `PermissionGate` 白名单导出排序后的常驻函数 schema，并结合每回合作用域的 `TurnToolState`（`to_tool_schemas_for_turn`、`execute_tool_in_turn`）处理 `tsbot_backend` 的按需进阶音乐子工具与统一输出字符预算截断。
- `PermissionGate` 叠加匹配 `acl.toml` 的服务器组与频道组规则（外部 IM 连接器通过各自的 `acl_groups` 与 `trusted_users`/`trusted_acl_groups` 显式映射），判定可用工具集与 `can_target` 管理权限。
- `send_message` 支持 TeamSpeak（`mode` 与 `clid`）与外部 IM 连接器（`connector` 与 `chat_id`）互斥目标路由；IM 侧出站经 `ConnectorRegistry::send_outbound` 强制校验 `writable == true` 与 `allowed_chats` 白名单。
- `music_control` 在 `tsbot_backend` 下常驻暴露高频播控、检索、网易云/QQ 点歌、分享解析与 `load_modules` 入口；进阶能力按四个子工具（`music_sources`、`music_queue`、`music_saved_queues`、`music_extras`）在回合内按需加载，`tsbot_http` 对常规与慢解析请求实施分级超时，并对响应体读取和非 2xx 错误体实施长度上限保护。
- `web_search` 与 `web_fetch` 归一化外部结果为不可信数据格式；`web_fetch` 实施公网 DNS 钉扎、同源重定向限制与 HTML 活动/隐藏节点剥离。

## 关键路径与序列

1. 回合开始时按调用者组列表生成白名单并创建空的 `TurnToolState`；工具循环每步通过 `to_tool_schemas_for_turn` 读取当步可见 schema（初始有序常驻工具 + 本回合已加载子工具后缀）；模型返回 `ToolCall` 后，`execute_tool_in_turn` 复检白名单与加载状态再执行具体工具，按 `MAX_TOOL_OUTPUT_CHARS` 对返回文本与错误消息实施 UTF-8 安全截断，并将错误转为普通工具结果字符串返回给模型而不断流。
2. 管理类工具内部复调 `can_target` 拦截针对 `protected_group_ids` 的未授权操作；语音回放直呼命令复用同一 `voice_replay` 白名单。

## 不变量

- Schema 暴露与 `execute_tool_in_turn` 执行期共用 `is_tool_allowed` 双重校验；无任何规则命中时白名单默认为空（默认拒绝）。
- `to_tool_schemas` 按工具名升序导出常驻工具，回合内通过 `to_tool_schemas_for_turn` 追加的按需子工具只按确定性顺序附在常驻列表末尾并在回合结束释放，以保护前缀顺序；单工具（含按需子工具）与全开常驻总 schema 的结构合法性、顺序及体积预算由 `src/tools.rs` 单测 `all_tool_schemas_obey_shape_order_and_size_budgets` 门禁校验。
- `tsbot_backend` 的四个按需音乐子工具不进入 `DEFAULT_TOOLS` 与 `acl.toml`；仅当 `is_tool_allowed("music_control", allowed_tools)` 与 `backend == "tsbot_backend"` 同时成立时允许加载和执行，未通过 `load_modules` 加载前直接调用一律拒绝。
- 所有工具返回与错误文本统一受 `MAX_TOOL_OUTPUT_CHARS` 的 UTF-8 字符上限约束；对 `trust == "untrusted_external"` 的 `web_search` / `web_fetch` JSON 信封优先收缩 `result` 保持外层 JSON 合法，仅保留 `web_fetch::TRUNCATION_FOOTER` 而不保留可能失真的来源条数尾注；`tsbot_http` 对响应体流式读取与非 2xx 错误摘录均实施硬上限约束。
- 目标属于 `protected_group_ids` 时，调用者必须命中显式 `can_target_admins = true` 的规则才可放行。
- TeamSpeak 专属工具（`kick_client`、`ban_client`、`move_client`、`voice_replay`）在外部 IM 上下文中显式返回不支持错误，不做静默降级。
- `send_message` 的 IM 出站分支为 fail-closed：`writable == false`、`allowed_chats` 为空或目标 `chat_id` 未命中 `allowed_chats` 时一律拒绝发送。
- `web_search` 与 `web_fetch` 输出必须冠以不可信外部数据声明并标记 `trust: "untrusted_external"`，且不向模型回显上游原始错误响应体。
- `web_fetch` 的公网校验为 fail-closed：DNS 任一应答落入私网、回环、链路本地或保留地址即整次拒绝，连接必须钉扎到已校验 IP，重定向仅限同源 HTTP(S) 并逐跳复验。

## 相关决策

- [代码侧 skill 词汇统一为 tool](../../.agents/notes/implemented/architecture/2026-10-12-tool-vocabulary-rename.md)
- [通用多平台 IM 连接器架构与故障隔离](../../.agents/notes/implemented/architecture/2026-12-25-im-connector-architecture.md)
- [联网搜索服务显式选择](../../.agents/notes/implemented/feature/2026-10-17-optional-parallel-search.md)
- [网页搜索与抓取按 dsh 形态渲染不可信内容](../../.agents/notes/implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)
- [tsbot_backend 进阶音乐子工具的回合内按需加载与出站收敛](../../.agents/notes/implemented/architecture/2026-12-14-per-turn-on-demand-music-tools.md)
