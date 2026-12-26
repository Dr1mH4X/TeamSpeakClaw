# 多平台 IM 连接器

负责以统一 `ImConnector` 契约接入外部聊天平台（内置 Telegram Bot API Long Polling 与 Satori v1 协议桥），通过 `ConnectorRegistry` 聚合实例并实施受控出站，经 `ImRouter` 将外部消息纳入统一回合流水线（入口：`src/adapter/im.rs`、`src/adapter/im/`、`src/router/im_router.rs`、`src/config/im.rs`）。

## 职责

- `adapter/im.rs` 定义最小收发契约 `ImConnector`、强类型入站事件 `ImInboundEvent`（所有平台 ID 统一字符串）与 `ConnectorRegistry`，按 `[[im_connectors]]` 配置非阻塞启动全部已启用连接器并汇总实时状态到 `Ui`。
- `adapter/im/telegram.rs` 通过 `reqwest` 实现 Telegram `getMe` / `getUpdates` Long Polling 与 `sendMessage` UTF-16 分片出站，错误与日志均剥离 `bot_token`。
- `adapter/im/satori.rs` 实现 Satori v1 WebSocket（`IDENTIFY`/`READY`/心跳/`EVENT`）事件接收与 HTTP `message.create` 出站（兼容 `Satori-Platform`/`Satori-User-ID` 与 `X-Platform`/`X-Self-ID` 头），将 Satori 元素解析为纯文本与自提及标记并在出站时转义 XML 特殊字符。
- `router/im_router.rs` 为每个连接器运行独立监听任务，执行同步白名单准入、群聊触发判定与前缀剥离，按发送者是否命中 `trusted_users` 构造 `CallerIdentity::Im` 并交由 `PermissionGate` 评估（普通准入用户使用 `[default]`，受信任用户继承 `trusted_role` 指向的 `"admin"` 或 `[[roles]]` 角色）。

## 关键路径与序列

1. 会话建立后 `adapter::run_connected_session` 调用 `im::start_connectors` 立即派生各启用连接器的后台循环并挂载 `observe_im_connectors` 向状态栏推送聚合状态（`IM off`、`IM 0/N`、`IM N/N`、`IM degraded`、`IM down`）。
2. 入站事件在 `ImRouter` 事件循环内同步完成准入预检（`allowed_chats`/`allowed_users`、非空、群聊触发、长度边界），通过后按 `SessionSource::Connector`（规范键 `im:<connector_id>:<private|group>:<chat_id>`）同步占位 `TurnPermit` 并登记到达顺序票据，随后在回合任务内经 `TurnRequest::run` 与 `ImReplySink` 回复原会话。
3. 跨平台或主动工具调用经 `send_message` 进入 `ConnectorRegistry::send_outbound`，依次校验连接器存在、`writable == true` 且目标 `chat_id` 命中非空 `allowed_chats` 后再调用底层 `ImConnector::send_text`。

## 不变量

- 单个或全部 IM 连接器初始化失败、断连重连或事件流关闭仅更新自身 `ConnectorState` 与 UI 聚合状态，绝不触发 TeamSpeak 主会话退出或外层重连。
- 入站准入与工具出站均遵循 fail-closed：`allowed_chats` 与 `allowed_users` 均为空时拒绝所有入站消息；`ConnectorRegistry::send_outbound` 要求 `writable == true` 且 `chat_id` 显式列在非空 `allowed_chats` 中。
- 连接器 ID 仅允许 ASCII 字母、数字、`-` 与 `_` 且全表唯一，防止 `im:<connector_id>:<private|group>:<chat_id>` 会话键命名空间碰撞。
- 凭据字段（Telegram `bot_token`、Satori `token`）在网络错误、HTTP 状态错误与重连告警中一律脱敏替换，不进入日志或返回给模型。
- 每个连接器的 `trusted_role`（默认 `"admin"`）在启动期经 `AppConfig::validate_with_acl` 校验为 `"admin"` 或已定义的 `[[roles]].name`；`ImConnectorConfig` 启用 `deny_unknown_fields`，遇未知或历史权限字段在启动期立即失败退出。
- 平台枚举 `ConnectorPlatform` 为闭集（`Telegram | Satori | Feishu`），未实现平台（`Feishu`）在启用时于配置校验期立即失败退出。

## 相关决策

- [通用多平台 IM 连接器架构与故障隔离](../../.agents/notes/implemented/architecture/2026-12-25-im-connector-architecture.md)
- [会话生命周期与语音桥就绪的唯一归属](../../.agents/notes/implemented/architecture/2026-10-07-session-lifecycle-ownership.md)
- [LLM 回合骨架收敛为 `router/turn.rs` 单一归属](../../.agents/notes/implemented/architecture/2026-10-03-llm-turn-module.md)
