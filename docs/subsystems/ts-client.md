# TeamSpeak 无头客户端

封装 `tsclient-rs::Client` 的连接与原地重连会话恢复、单一文本分片发送、单一音频 pacer 收发、纯 Rust Opus 抖动解码以及 OpenProtocol 身份与斜杠命令挂载（入口：`src/adapter/headless.rs`、`src/adapter/headless/`）。

## 职责

- 管理身份文件读写与安全等级升级，开启 `tsclient-rs` 内置 `ReconnectOptions`，在 `on_view_ready` 中按 `client.session()` 幂等恢复全服订阅、静音硬件标志与默认频道（基于 `ViewStore` 频道列表解析数字 ID、频道名或 `Parent/Child` 路径后执行 `client_move`，加入失败仅告警并保持在线）。
- `actor` 独占出站音频节拍发送，并将入站语音帧按 `session` 隔离分发至 `SpeakerRings` 与 gRPC 事件流；`text_util::send_text_message()` 独占出站 UTF-8 字节分片发送。
- `open_protocol` 挂载 `tsclient-rs` 托管的 `bot` 身份声明，以及主频道触发前缀（`bot.trigger_prefixes`）与原生语音回放主命令（`voice_replay.direct_commands`）发现。

## 关键路径与序列

1. 首次建连就绪与原地重连后的 `on_view_ready` 回调均派生独立异步任务执行幂等会话恢复（失败则释放当前 `session` 占用待下次重试），不阻塞 SDK 串行事件队列。
2. `Disconnected` 按 `will_reconnect` 分流：为真时保留共享 `Client`、`actor`、gRPC 桥与开放协议跨重连存活，`actor` 在断线窗口遇 `Error::NotConnected` 仅丢弃当前帧；为假时广播不可恢复断线并触发外层退出。
3. 入站 `VoiceData` 的 `session` 递增时，同步清空 `SpeakerRings`、`OpusSttPipeline` 与 `WakewordGate` 的旧会话说话人缓冲和解码状态。

## 不变量

- 所有 TeamSpeak 文本出站必须经 `text_util::send_text_message()` 按 UTF-8 字符边界切分（单条不超过 8192 字节），所有音频出站必须经 `AudioOutput` FIFO 与 `actor` pacer 发出（由 `tests/repo_rules.rs` 校验）。
- `on_view_ready` 严禁同步 `.await` 网络命令阻塞事件循环；主动停机必须经 `TsAdapter::quit()` 调用 `client.disconnect().await` 取消后台重连退避。
- `Disconnected { will_reconnect: true }` 禁止向外广播断线退出信号；跨重连的滞后旧 `session` 语音帧与语音段必须在准入和执行前丢弃，防止借复用 `clid` 串号。
- `GetClientInfo` 合入 `ViewStore` 在线状态前必须校验 `clid` 与非空 `uid` 同时一致，且全局剔除不可信的 `client_away_message` 文本。

## 相关决策

- [PluginCommand 开放身份互认与 Bot 斜杠命令协议](../../.agents/notes/implemented/feature/2026-11-12-open-identity-and-bot-slash-commands.md)
