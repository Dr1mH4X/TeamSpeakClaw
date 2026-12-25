# 事件路由与回合准入

负责将 TeamSpeak 文本、多平台 IM 消息与语音桥事件过滤准入、分配全局容量与同会话到达顺序票据，并统一交由回合骨架驱动模型与落点投递（入口：`src/router.rs`、`src/router/{im_router,ts_router,turn,trigger}.rs`）。

## 职责

- `run_routers()` 运行 `EventRouter` 并在隔离子任务中托管 `ImRouter`，汇总停机或 TeamSpeak 不可恢复退出的原因；`ImRouter` 及其单个连接器的退出或异常不中断 TeamSpeak 会话。
- `trigger.rs` 统一 TS 入站触发判定、前缀剥离与回复目标解析；`turn.rs` 统一容量占位、到达顺序票据、同会话串行锁、提示词与工具循环调用、失败通知及上下文落库。
- 提供 `ts_caller_admission_uid()` 与 `ts_caller_session_uid()` 分离同步准入键与真实会话历史键。

## 关键路径与序列

1. 事件循环内同步执行预检（过滤机器人自身与音乐 bot、语音桥已接管的 TS 文本、未命中准入或触发条件的消息及超长输入），通过后在事件循环内同步调 `TurnPermit::reserve()`（满则当场丢弃不派发任务）与 `enqueue_turn_ticket()`。
2. 异步任务内先按票据等待同会话前驱回合结束并取得会话锁，再解析在线快照并经 `TurnRequest::run()` 驱动模型，最后由各平台 `TurnSink` 投递回复。

## 不变量

- 过滤预检、全局容量占位与到达顺序票据必须在事件循环内同步完成；无需响应的消息绝不占容量等锁，防止耗尽全局并发槽位。
- 同会话同时最多运行一条回合，取锁顺序严格等于事件循环到达顺序；`TurnSession` 按「容量 → 会话锁 → 票据」顺序释放。
- 准入键仅依赖事件字段（缺失 UID 时回退 `clid:<id>`）；历史键优先采用解析出的真实 UID（防 `clid` 复用串历史），两者均不得落为空串。
- 只有回复投递成功的回合才写入上下文历史；被插话取消的回合不发错误文案也不落库。

## 相关决策

- [LLM 回合骨架收敛为 `router/turn.rs` 单一归属](../../.agents/notes/implemented/architecture/2026-10-03-llm-turn-module.md)
- [通用多平台 IM 连接器架构与故障隔离](../../.agents/notes/implemented/architecture/2026-12-25-im-connector-architecture.md)
- [同会话回合按到达顺序取锁（到达顺序票据）](../../.agents/notes/implemented/bug-fix/2026-10-04-turn-arrival-order-tickets.md)
- [TS 调用者身份键：准入键与会话键分离](../../.agents/notes/implemented/bug-fix/2026-10-15-ts-caller-identity-keys.md)
