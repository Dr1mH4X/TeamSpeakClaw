# 工具系统与权限门

负责模型可调用 `Tool` 的注册、分层 ACL 权限评估与 schema 过滤、回合内按需工具加载、管理员目标保护校验，以及外部网页与 MCP 结果的安全隔离（入口：`src/tools.rs`、`src/tools/`、`src/permission.rs`）。

## 职责

- `ToolRegistry` 从 `DEFAULT_TOOLS` 按配置开关注册工具，依据 `PermissionGate` 计算出的允许工具集合导出排序后的常驻函数 schema，并结合每回合作用域的 `TurnToolState`（`to_tool_schemas_for_turn`、`execute_tool_in_turn`）承载 `tsbot_backend` 进阶音乐子工具与外部 MCP 工具的按需加载、回合 `CancellationToken` 透传以及统一输出字符预算截断。
- `PermissionGate`（`src/permission.rs`）以 `[default]`、`[admin]`、`[[roles]]` 三段策略与 `CallerIdentity`（TeamSpeak 调用者含 `uid`、服务器组与频道组；外部 IM 准入调用者按是否命中 `trusted_users` 映射为 `[default]` 或 `trusted_role`）计算有效权限集合并判定 `can_target` 与 `has_admin_override`：默认常规工具（`get_client_info`、`music_control`、`web_search`、`web_fetch`、`send_message`、`memory`、`schedule`）在对应功能开关开启时默认开放，高危管理与高影响能力（`kick_client`、`ban_client`、`move_client`、`poke_client`、`voice_replay`、`memory:bind`、`schedule:tts`、取消他人提醒、非当前会话 `send_message`）以及外部 MCP 模式（`mcp:*`、`mcp:<server>:*`、`mcp:<server>:<raw_tool>`，其中 `<server>` 为本地配置名或云端域名推导名）默认拒绝；命中 `[admin]` 自动授予全部内置工具、全部内置子权限、`has_admin_override` 与目标保护身份，但不自动包含 `mcp:*`。有效集合按 `(DEFAULT_REGULAR_TOOLS - [default].deny_tools) ∪ [default].extra_tools ∪ 已匹配 [admin]/[[roles]]` 合并。
- `PermissionGate` 持有会话级同步的 TeamSpeak 组目录（`sync_ts_groups`、`clear_ts_groups`）：组名按大小写不敏感匹配 Regular 类型组（忽略 Template 与 Query 组），同时支持正整数 ID 与 `channel_groups` 的 `@default_channel_admin` 别名（取自 `virtualserver_default_channel_admin_group`）；连接组目录就绪前所有组规则 fail-closed（仅 `uids` 可匹配），同名 Regular 组冲突时 fail-closed 并记录 `error` 建议使用数字 ID，未匹配组名时记录 `warn` 列出可用 Regular 组及 ID。
- `src/tools/mcp.rs`（`McpTools`、`execute_in_turn`）提供常驻 `mcp_tools` 目录与按需加载入口（支持 `list` 与 `load` 动作），按调用者 ACL 过滤可发现的外部服务器状态、服务器摘要 `description` 与工具摘要，并在当前回合将已授权工具 schema 按需追加至 `TurnToolState`（`LoadedTurnTool`）；具体协议调用、OAuth 鉴权与重连监管委托 [MCP 客户端运行时](mcp.md)。
- `src/tools/memory.rs`（`MemoryTool`，`memory`）仅在 `MemoryStore` 启用时注册，提供 `search`、`get_profile`、`save_profile`、`save_channel`、`append_note` 与 `bind_identity` 动作；通过调用期动态返回提示与可操作错误引导压缩超长档案或合并跨平台旧档案（`previous_profiles`），将 `search` 整包 JSON 严格限制在 1,500 字符内，并按 `can_bind_memory_identity` 拦截未授权的 `bind_identity` 与修改他人档案操作。
- `src/tools/schedule.rs`（`ScheduleTool`，`schedule`）仅在 `ScheduleStore` 启用时注册，提供 `add`、`list` 与 `cancel` 动作，并根据配置动态裁剪 schema（无 `writable` IM 连接器时省略 `target_connector`/`target_chat_id`，`headless.tts.enabled == false` 时省略 `speak_tts`）；强制校验 `delay_seconds` 与 `due_at` 互斥、显式 IM 出站 fail-closed、TeamSpeak 专属 `speak_tts` 权限与创建者或 `has_admin_override` 取消权；后台持久化与投递委托 [持久化记忆与定时提醒](memory-and-schedule.md)。
- `send_message` 支持 TeamSpeak（`mode` 与 `clid`）与外部 IM 连接器（`connector` 与 `chat_id`）互斥目标路由；非管理员调用者（无 `has_admin_override`）严格限定为当前会话回复（TeamSpeak 侧仅允许当前频道 `channel` 或私聊调用者本人，拒绝服务器广播 `server`、私聊他人与跨平台 IM 出站；IM 侧仅允许原连接器的原会话，拒绝跨连接器、跨会话或转向 TeamSpeak）；管理员调用者可使用任意合法目标，且 IM 侧出站始终经 `ConnectorRegistry::send_outbound` 强制校验 `writable == true` 与 `allowed_chats` 白名单。
- `music_control` 在 `tsbot_backend` 下常驻暴露高频播控、检索、网易云/QQ 点歌、分享解析与 `load_modules` 入口；进阶能力按四个子工具（`music_sources`、`music_queue`、`music_saved_queues`、`music_extras`）在回合内按需加载，`tsbot_http` 对常规与慢解析请求实施分级超时，并对响应体读取和非 2xx 错误体实施长度上限保护。
- `web_search` 与 `web_fetch` 归一化外部结果为不可信数据格式；`web_fetch` 实施公网 DNS 钉扎、同源重定向限制与 HTML 活动/隐藏节点剥离。

## 关键路径与序列

1. TeamSpeak 会话建连或原地重连恢复后同步 Regular 服务器组、频道组与默认频道管理员组 ID 至 `PermissionGate`（`sync_ts_groups`），断连或会话退出时经 `clear_ts_groups` 清除陈旧组快照。
2. 回合开始时按 `CallerIdentity` 解析有效工具集合并创建空的 `TurnToolState`；工具循环每步通过 `to_tool_schemas_for_turn` 读取当步可见 schema（初始有序常驻工具 + 本回合已加载的音乐子工具与 MCP 工具后缀）；模型返回 `ToolCall` 后，`execute_tool_in_turn` 复检白名单、加载状态并传入回合 `CancellationToken` 执行具体工具（外部 MCP 工具经 `McpManager` 以原始名调用并返回 `untrusted_external` JSON 信封），按 `MAX_TOOL_OUTPUT_CHARS` 对返回文本与错误消息实施 UTF-8 安全截断，并将错误转为普通工具结果字符串返回给模型而不断流。
3. 管理类工具内部解析目标 `uid`、服务器组与频道组并复调 `can_target`，拦截未授权调用者针对 `[admin]` 成员的操作；语音回放直呼命令复用同一 `voice_replay` 权限判定。

## 不变量

- Schema 暴露与 `execute_tool_in_turn` 执行期共用同一权限集合校验；`[default].deny_tools` 仅扣减默认常规工具层，绝不屏蔽 `[admin]` 或 `[[roles]]` 的显式授权；授予 `memory:bind` 或 `schedule:tts` 自动放行对应常驻工具 `memory` 或 `schedule` 的暴露与基础调用，但高影响动作（`bind_identity`、修改他人档案、`speak_tts`）仅在工具执行期复核子权限或 `[admin]` 权限通过后放行。
- 外部 MCP 工具与 `[admin]` 严格隔离并实施三重 ACL 强制校验（`mcp_tools` 入口暴露与 `list` 目录/服务器状态过滤、`load` 原子加载准入、`execute_tool_in_turn` 执行期复核）：仅当调用者显式命中 `mcp:*`、`mcp:<server>:*` 或 `mcp:<server>:<raw_tool>` 之一时才允许发现、加载与执行对应工具（启动期静态校验拒绝未知工具名、裸 `"*"`、裸 `"mcp_tools"` 及非法 `mcp:` 模式）；未通过 `mcp_tools` 在当前回合加载前直接调用任何 `mcp__<server>__<raw_tool>` 一律拒绝。
- `[admin]` 与 `[[roles]]` 匹配语义保持 fail-closed：`uids`、`server_groups`、`channel_groups` 全空时不匹配任何调用者；命中 `uids` 即直接匹配；否则所有非空组条件均须同时匹配（留空一侧不限制）。组目录未同步时所有组规则 fail-closed（仅 `uids` 生效）；组名解析忽略 Template 与 Query 组，同名 Regular 组冲突时 fail-closed 并记录 `error`。
- `to_tool_schemas` 按工具名升序导出常驻工具，回合内通过 `to_tool_schemas_for_turn` 追加的按需工具（`tsbot_backend` 音乐子工具与已加载 MCP 工具）只按确定性顺序附在常驻列表末尾并在回合结束释放，以保护前缀顺序；全开 13 个常驻工具（含 `memory` `<= 950` 字符与 `schedule` 最坏 `<= 1,150` 字符）的总 schema 保持在 8,000 字符预算内，结构合法性、顺序与体积门禁由 `src/tools.rs` 单测 `all_tool_schemas_obey_shape_order_and_size_budgets` 强制校验。
- `tsbot_backend` 的四个按需音乐子工具不进入 `DEFAULT_TOOLS` 与 `acl.toml`；仅当调用者获授 `music_control` 且 `backend == "tsbot_backend"` 同时成立时允许加载和执行，未通过 `load_modules` 加载前直接调用一律拒绝。
- 所有工具返回与错误文本统一受 `MAX_TOOL_OUTPUT_CHARS` 的 UTF-8 字符上限约束；对 `trust == "untrusted_external"` 的 `web_search`、`web_fetch` 与外部 MCP 工具 JSON 信封优先收缩 `result` 保持外层 JSON 合法，仅保留 `web_fetch::TRUNCATION_FOOTER` 而不保留可能失真的来源条数尾注；`tsbot_http` 对响应体流式读取与非 2xx 错误摘录均实施硬上限约束。
- 回合 `CancellationToken` 经 `execute_tool_in_turn` 透传至外部 MCP 工具执行，插话或停机取消时立即中断外部等待而不将该 MCP 服务器标记为故障。
- 目标命中 `[admin]`（无论经 `server_groups`、`channel_groups` 或 `uids` 匹配）时受管理员目标保护，调用者必须同样命中 `[admin]` 或命中显式声明 `can_target_admins = true` 的 `[[roles]]` 规则才可放行。
- TeamSpeak 专属工具（`kick_client`、`ban_client`、`move_client`、`voice_replay`）在外部 IM 上下文中显式返回不支持错误，不做静默降级。
- `send_message` 与 `schedule` 的显式 IM 出站分支均为 fail-closed：`enabled == false`、`writable == false`、`allowed_chats` 为空或目标 `chat_id` 未命中 `allowed_chats` 时一律拒绝；非管理员的 `send_message` 仅允许当前会话回复；`schedule` 的 `speak_tts` 仅允许 TeamSpeak 目标且必须同时满足 `headless.tts.enabled == true` 与 `schedule:tts` 或 `[admin]` 权限。
- `web_search`、`web_fetch` 与外部 MCP 工具输出必须冠以不可信外部数据声明并标记 `trust: "untrusted_external"`，且不向模型回显上游原始错误响应体或脱敏前凭据。
- `web_fetch` 的公网校验为 fail-closed：DNS 任一应答落入私网、回环、链路本地或保留地址即整次拒绝，连接必须钉扎到已校验 IP，重定向仅限同源 HTTP(S) 并逐跳复验。

## 相关决策

- [代码侧 skill 词汇统一为 tool](../../.agents/notes/implemented/architecture/2026-10-12-tool-vocabulary-rename.md)
- [通用多平台 IM 连接器架构与故障隔离](../../.agents/notes/implemented/architecture/2026-12-25-im-connector-architecture.md)
- [联网搜索服务显式选择](../../.agents/notes/implemented/feature/2026-10-17-optional-parallel-search.md)
- [网页搜索与抓取按 dsh 形态渲染不可信内容](../../.agents/notes/implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)
- [tsbot_backend 进阶音乐子工具的回合内按需加载与出站收敛](../../.agents/notes/implemented/architecture/2026-12-14-per-turn-on-demand-music-tools.md)
- [外部 MCP 客户端接入与回合内按需工具加载](../../.agents/notes/implemented/feature/2026-12-26-mcp-client-on-demand-tools.md)
- [持久化记忆、跨平台身份映射与确定性定时提醒](../../.agents/notes/implemented/feature/2026-12-26-persistent-memory-and-schedule.md)
