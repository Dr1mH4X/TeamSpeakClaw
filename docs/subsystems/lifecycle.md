# 会话生命周期与重连

负责连接前资源预检、外层会话主循环与退避策略、语音桥组件就绪聚合（`BridgeReadiness`）以及停机收尾（入口：`src/adapter.rs`、`src/adapter/lifecycle.rs`、`src/adapter/reconnect.rs`）。

## 职责

- `adapter::run()` 驱动外层会话循环：区分永久拒绝与可恢复故障，协调 TeamSpeak、可选 IM 连接器与 headless 运行时的启停。
- `adapter/lifecycle.rs` 独占外层重试退避状态机（`ReconnectState`、`retry_after_failure`、`run_retry_loop`）与 `BridgeReadiness`（Service、Stream、Actor 三组件全 Up 才算就绪）。
- `adapter/reconnect.rs` 提供跨模块异步任务限时等待与取消回收工具。

## 关键路径与序列

1. 连接循环开始前预加载并校验唤醒词 ONNX 模型；失败直接终止进程，成功则在后续重连间复用。
2. `TsAdapter::connect()` 建立 TeamSpeak 连接：遇到 `tsclient_rs::default_client_should_retry()` 判定的永久错误（密码错误、封禁、非法地址）立即退出；已建连会话的中途网络闪断由 `tsclient-rs` 原地重连，外层循环只在不可恢复断线（退出）或 headless 组件异常时介入。
3. 会话建立后非阻塞启动已启用的 IM 连接器、启动 headless 运行时并进入 `router::run_routers()`；IM 连接器内部故障与重连完全隔离于自身任务与 UI 状态栏，不触发 TS 会话退出；当 TS 断线、headless 故障或收到停机信号时依次回收 IM 连接器、headless 运行时并调用 `TsAdapter::quit()` 取消后台重连定时器。

## 不变量

- 重试次数上限只约束从未成功进入过运行期的初始启动周期；一旦调过 `record_session_started()`，运行期可恢复故障的外层重试无次数上限。
- 永久建连拒绝与 `Disconnected { will_reconnect: false }` 均直接报错退出进程，不进入外层退避循环。
- `BridgeReadiness::is_ready()` 仅在 Service、Stream、Actor 全部处于 Up 时为真；任一组件转 Down 立即联动状态栏与 TS 文本回退路由。
- 每轮会话退出前必须释放本轮 IM 连接器、headless 任务与 TeamSpeak 客户端后台重连定时器，防止跨轮资源泄漏；退避等待以根 `CancellationToken` 为 `biased` 优先分支。

## 相关决策

- [会话生命周期与语音桥就绪的唯一归属](../../.agents/notes/implemented/architecture/2026-10-07-session-lifecycle-ownership.md)
- [通用多平台 IM 连接器架构与故障隔离](../../.agents/notes/implemented/architecture/2026-12-25-im-connector-architecture.md)
- [唤醒模型在连接服务器前加载](../../.agents/notes/implemented/bug-fix/2026-10-02-wakeword-preload-before-connect.md)
