# Agent Note: 通用多平台 IM 连接器架构与故障隔离

Status: implemented

## Problem

主程序耦合于单一第三方协议实现（OneBot 11 / NapCat），存在四类结构性缺陷：一是接入层、配置、路由与工具执行上下文硬编码整型 QQ 号（`i64`）和虚拟组魔法数（`9000..=9003`），无法以同一抽象扩展 Telegram、Satori 协议桥或飞书等平台；二是外部 IM 适配器的初始化与断线重连串联在 TeamSpeak 主会话生命周期内，外部平台网络波动会直接触发 TeamSpeak 会话断开与外层重连；三是跨平台发消息依赖布尔路由开关（`nc_route`/`ts_route`），缺少连接器级写入门控与目标会话白名单校验，存在受提示词注入驱动向未授权群外发消息的风险；四是终端状态栏仅暴露单一 `NC` 状态槽，无法反映多实例连接器的整体在线度与部分降级。

## Decision

- **最小连接器抽象与多实例注册表**（`src/adapter/im.rs`、`src/config/im.rs`）：定义 `ImConnector` trait（`id`、`platform`、`connection_state`、`subscribe`、`send_text`、`shutdown`）、闭集枚举 `ConnectorPlatform`（`Telegram | Satori | Feishu`）、`ChatKind`（`Private | Group`）及全字符串 ID 的 `ImInboundEvent`。配置面采用 `[[im_connectors]]` 数组，启动期在 `AppConfig::validate` 校验 ID 字符集（仅 ASCII 字母、数字、`-`、`_`）与唯一性、启用项非空凭据与合法 HTTP(S) URL、`writable = true` 时非空 `allowed_chats`，以及未实现平台 `feishu` 启用时的立即报错。`ConnectorRegistry` 按 `connector_id` 托管所有已启用实例并独占受控出站入口 `send_outbound`。
- **内置免公网回调连接器**（`src/adapter/im/telegram.rs`、`src/adapter/im/satori.rs`）：`TelegramConnector` 基于 `reqwest` 实现 `getMe` / `getUpdates` Long Polling 与 UTF-16 安全分片 `sendMessage`；`SatoriConnector` 实现 Satori v1 WebSocket（`IDENTIFY`、`READY`、心跳与 `EVENT` 序列号续传）加 HTTP `message.create` 出站（兼容 `Satori-Platform`/`Satori-User-ID` 与 `X-Platform`/`X-Self-ID` 请求头），将 Satori 元素与 `<quote>` 回复解析为纯文本和自提及标记。两者均复用 `adapter/lifecycle.rs` 的 `run_retry_loop` 独立自愈，对 HTTP 响应体实施有界读取并对错误与日志中的凭据统一脱敏。
- **连接器与 TeamSpeak 故障隔离及聚合 UI**（`src/adapter.rs`、`src/router.rs`、`src/router/im_router.rs`、`src/ui.rs`）：`im::start_connectors` 非阻塞派生各连接器后台任务并隔离单实例初始化失败，`ImRouter` 为每个连接器运行独立事件循环子任务并托管在 `run_routers` 隔离子任务中。单个或全部 IM 连接器初始化失败、断连重连或事件流关闭仅更新自身 `ConnectorState` 并由 `observe_im_connectors` 汇总为 `ImUiStatus`（`IM off`、`IM 0/N`、`IM N/N`、`IM degraded M/N`、`IM down 0/N`），绝不中断 TeamSpeak 主会话或触发外层重连。
- **统一准入、显式 ACL 映射与 fail-closed 跨平台出站**（`src/router/im_router.rs`、`src/llm/context.rs`、`src/tools.rs`、`src/tools/communication.rs`、`src/prompt/context.rs`）：所有 IM 连接器共享 `precheck_im_turn` 同步预检（`allowed_chats` 与 `allowed_users` 均空时 fail-closed 拒绝）、`TurnPermit` 容量占位、到达顺序票据与 `TurnRequest::run`。`SessionSource::Connector` 使用规范键 `im:<connector_id>:<private|group>:<chat_id>`；权限映射由每连接器显式配置 `acl_groups` 与 `trusted_users`/`trusted_acl_groups` 接入既有 `PermissionGate`；`send_message` 随配置动态生成参数 schema（无启用可写连接器时仅暴露 TeamSpeak 参数；启用可写连接器时以 `enum` 导出可写 `connector` 与 `chat_id`），并经 `ConnectorRegistry::send_outbound` 强制校验 `writable == true` 且 `chat_id` 位于非空 `allowed_chats`；运行期上下文快照泛化为 `prompt::context::im_context` 且保持静态 `system_prompt()` 不变。

## Alternatives considered

- **在 `src/adapter/` 中直接为每个平台新建独立适配器与独立路由器**：每增加一个平台都会复制准入预检、容量占位、到达顺序票据、会话键拼接与工具出站鉴权，难以维持一致的安全边界与故障隔离语义。
- **引入通用 Webhook HTTP 回调服务接入外部平台**：要求终端用户具备公网域名、反向代理与 TLS 证书，显著抬高自托管门槛；采用 Telegram Long Polling 与 Satori WebSocket 客户端即可满足零公网入站部署需求。
- **提前为 `ConnectorPlatform::Feishu` 实现空壳连接器或占位钩子**：违背编码准则的 YAGNI 原则且增加死代码维护面；仅保留强类型枚举变体并在启用时 fail-fast 报错，待接入官方飞书长连接协议时再补齐独立模块。
- **保留 `[napcat]` 兼容层与虚拟组 `9000..=9003` 映射**：上游协议端已停更删库，双轨维护会把整型 QQ 号与魔法数继续留在配置、路由与测试中；经 Satori 协议桥即可承接外部 QQ 协议端。
- **允许 `writable = true` 且 `allowed_chats = []` 时向任意 `chat_id` 发送**：外部网页或群消息中的提示词注入可诱导模型向未授权会话外泄数据或刷屏，因此坚持出站必须命中非空白名单。

## Consequences

- `src/adapter/napcat/`、`src/config/napcat.rs`、`src/router/nc_router.rs` 与写死虚拟组 `9000..=9003` 彻底移除；多实例 Telegram 与 Satori 连接器共用同一套准入、会话隔离、权限门与终端状态聚合机制，且单连接器异常不影响 TeamSpeak 主会话。
- `send_message` 工具的紧凑 JSON schema 在无启用可写 IM 连接器时由 911 字符缩减至 476 字符（减少 435 字符），在启用 2 个可写 IM 连接器时为 790 字符（减少 121 字符），`system_prompt()` 保持不变。
- 代价是配置从单表 `[napcat]` 切换为 `[[im_connectors]]` 数组，且需要显式声明 `allowed_chats`/`allowed_users`、`acl_groups` 与 `writable` 白名单；主动跨平台发消息前必须将目标会话列入 `allowed_chats`。
- 关联决策：[会话生命周期与语音桥就绪的唯一归属](../../implemented/architecture/2026-10-07-session-lifecycle-ownership.md)、[LLM 回合骨架收敛为 `router/turn.rs` 单一归属](../../implemented/architecture/2026-10-03-llm-turn-module.md)、[同会话回合按到达顺序取锁（到达顺序票据）](../../implemented/bug-fix/2026-10-04-turn-arrival-order-tickets.md)。
