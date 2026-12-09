# NapCat OneBot 11 适配器

负责 QQ 侧 OneBot 11 WebSocket 建连与代次重连、上行事件解析广播，以及带 `echo` 关联的下行动作调用（入口：`src/adapter/napcat.rs`、`src/adapter/napcat/`）。

## 职责

- 仅当 `config.napcat.enabled` 为真时建立 WebSocket 连接，自管断线重连并向会话层暴露 supervisor 异常退出信号与实时连接状态。
- 将上行帧区分为动作响应（按 `echo` 唤醒 `pending` 等待者）与聊天/心跳事件（广播给 `NcRouter`）。

## 关键路径与序列

1. 握手成功后安装当前代次连接并起 `connection_loop`，调用 `get_login_info` 缓存机器人自身 QQ 号（`self_id`）。
2. 读循环检测到断线后清空当前代次的 writer 与全部 `pending` 请求，递增代次后按退避重连（建连成功过则无次数上限）；收到停机取消立即收敛退出。

## 不变量

- 写入与断连清理均绑定连接代次（generation），旧代次任务无法污染或误卸新连接，同一代次最多触发一次重连信号。
- 连接断开时立即清空 `pending` 表，让在途调用方即时拿到通道关闭错误而非悬挂到超时。
- 下行动作仅在 `status == "ok"` 且 `retcode == 0` 同时成立时判为成功。
- 畸形 JSON 或缺失必要字段的上行帧降级为无副作用的 `Heartbeat`，非文本消息段不混入用户文本。

## 相关决策

- [会话生命周期与语音桥就绪的唯一归属](../../.agents/notes/implemented/architecture/2026-10-07-session-lifecycle-ownership.md)
- [LLM 回合骨架收敛为 `router/turn.rs` 单一归属](../../.agents/notes/implemented/architecture/2026-10-03-llm-turn-module.md)
