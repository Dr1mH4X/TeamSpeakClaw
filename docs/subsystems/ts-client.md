# TeamSpeak 无头客户端

TeamSpeak 无头客户端是两族入站适配器中的 TeamSpeak 一侧：它封装 `tsclient-rs::Client`，把连接上的事件送进路由层，把文本与音频送出连接。代码入口是 `src/adapter/headless.rs`，子模块在 `src/adapter/headless/`；唤醒门与语音回合另有专页。

## 职责

- 封装 `tsclient-rs::Client`：建连、身份文件（`identity.json`）读写与等级升级、欢迎流就绪等待、原地自动重连与按 `session` 幂等恢复（全服频道订阅、静音与硬件状态、默认频道）、文本与断开事件回调、管理命令，接入参数由 `config/headless.rs` 的 `HeadlessConfig` 控制。
- 独占上行音频发送：`actor` 任务循环是连接上唯一的音频 pacer，出站音频统一经它的节奏发出；入站语音帧直接从 `tsclient-rs` 实时 `ViewStore` 读取说话人昵称，并随 `session` 切换隔离旧会话缓冲。
- 提供唯一的文本发送实现：`text_util::send_text_message()` 用 `split_message()` 分片后逐片发送。
- 提供 `event`（事件适配器与 `TsAdapter` 本身）、`types`（事件类型）、`speech`、`speaker_ring`、`audio_codec`（编解码与说话人音频环形缓冲）与 `open_protocol`（开放身份互认与斜杠命令发现挂载入口）。

## 关键路径与序列

`TsAdapter::connect()` 构造 `ClientOptions` 时开启 `tsclient-rs` 内置 `ReconnectOptions`（无次数上限，重试策略采用 `default_should_retry`），执行首次建连的握手超时、身份等级升级与欢迎流就绪等待，并在收到停机取消时先断开半初始化连接再退出。

首次建连就绪后与原地重连的 `on_view_ready` 回调均按 `client.session()` 幂等恢复全服频道订阅、静音与硬件状态及默认频道，恢复失败时释放当前会话占用以便后续重试；`on_view_ready` 经独立异步任务派发恢复，不阻塞事件队列。

建连后由 `take_main_subscriptions()` 取出事件与断开订阅，`actor` 任务循环负责收发；入站事件经 `event` 适配成路由层使用的事件，`types` 定义其字段。

`Disconnected` 事件按 `will_reconnect` 分流：`will_reconnect` 为真时重置全服订阅标志并记录告警，保持共享 `Arc<Client>`、`actor`、gRPC 服务与开放协议原地存活；`will_reconnect` 为假时重置全服订阅标志、记录终止错误、广播 `TsEvent::Disconnected` 并置位断开通道。频道踢只记告警保持在线，服务器踢与封禁的断线信号统一收敛给紧随其后的不可恢复 `Disconnected` 事件单次触发。

`open_protocol::attach_open_protocol()` 挂载 `tsclient-rs::open_protocol` 的托管实现，声明自身 `bot` 身份、版本号、能力标签与语音回放主命令清单；进房广播、防抖与单播限流均由 `tsclient-rs` 承担。

出站方向分为两条路径：文本走 `send_text_message()`，先按字节长度分片再逐片发送；音频经出站 FIFO 交给 `actor` 的 pacer 按连接节奏写出，原地重连窗口内遇到 `Error::NotConnected` 只丢弃当前帧并保持任务循环运行。

入站方向 `actor` 从 `VoiceData` 提取 `seq` 与 `session` 喂给 `speaker_ring::SpeakerRings::push_opus_frame()` 与 gRPC `AudioFrameEvent`，并在 `session` 递增时清理 `SpeakerRings`、`OpusSttPipeline` 与 `WakewordGate` 的旧会话说话人状态、丢弃滞后帧；`OpusSttPipeline` 与 `VoiceRouter`（见 [语音回合与 gRPC 语音桥](voice-turns.md)）随语音段保留并校验 `session`，阻止旧语音在重连后借复用客户端 ID 准入或执行工具。

`audio_output`、`speaker_ring` 与 `speech` 统一经由 `audio_codec` 的纯 Rust `rusty-opus` 封装执行 48kHz 立体声编解码。

## 不变量

- 分片不得超过 TS3 ServerQuery 的单行上限 `MAX_MESSAGE_BYTES = 8192`：`split_message()` 按 UTF-8 字节切分、在字符边界截断、优先在空白符处切分，单字符超限时强制成片，片边界的空白符丢弃。
- 文本发送只有一个实现：TS 文本路由、工具回复与语音桥 `send_notice` 都复用它；`send_notice` 先把目标模式归一为私聊/频道/服务器再复用，不另起发送路径。
- 开放协议命令清单从 `config.voice_replay.direct_commands` 跳过裸命令、多前缀或格式不符项后选取首个有效语音回放直呼主命令并随 `list_ack` 下发；未产出可用命令时排除 `chat:slash_commands` 能力宣称。
- 音频只能经出站 FIFO 与 `actor` 的 pacer 进入连接，其他模块不得直写连接的音频通道，否则 pacer 的节奏失效。
- 身份文件与等级升级由本模块独占，多处同时登录同一身份会互相挤下线。
- 已建连会话的中途掉线由 `tsclient-rs` 内置 `ReconnectOptions` 原地重连：`on_view_ready` 回调必须经独立异步任务按 `client.session()` 幂等异步恢复全服频道订阅、静音硬件状态与默认频道，失败时释放当前会话占用以便后续重试，禁止在回调内同步等待网络命令阻塞串行事件队列；主动关闭时经 `TsAdapter::quit()` 调用 `client.disconnect().await` 立即取消后台重连退避。
- `Disconnected { will_reconnect: true }` 禁止广播 `TsEvent::Disconnected` 或置位断开通道；`actor` 发送语音遇到 `Error::NotConnected` 时只丢帧保活、仅在停机令牌取消或发送通道关闭时退出，保证共享客户端、语音桥与开放协议跨重连存活。
- 入站语音帧以 `VoiceData.session` 隔离跨重连状态：`session` 递增时清理 `SpeakerRings`、`OpusSttPipeline` 与 `WakewordGate` 的旧会话说话人缓冲与解码器，低于或偏离当前会话的帧与语音段直接丢弃。
- Opus 编解码收口于 `audio_codec`：出站编码固定 48kHz 立体声 Audio 模式、128kbps CVBR，单包上限 `MAX_VOICE_PACKET_BYTES = 484`；入站由 `OpusJitterDecoder` 按 `u16` 回绕序差对 `1 <= diff <= 3` 做轻量重排缓冲，缺包优先调用 `decode_fec` 或上限 3 帧（60ms）的 `decode_plc`（严格按单帧 20ms / 960 样本/声道解码），1 字节边界包静默跳过，0 字节尾包清空待重排缓冲并重同步，大跳变（`diff > 32`）或长静默后直接重同步。

## 相关决策

- [PluginCommand 开放身份互认与 Bot 斜杠命令协议](../../.agents/notes/implemented/feature/2026-11-12-open-identity-and-bot-slash-commands.md)
