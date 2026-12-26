# 架构

TeamSpeakClaw 是单二进制 `teamspeakclaw` 机器人，连接 TeamSpeak 无头客户端与可选的多平台 IM 连接器（Telegram、Satori 等），经 OpenAI 兼容接口驱动工具调用。子系统级跨文件契约见 `docs/subsystems/`，设计取舍见 [.agents/notes/](../.agents/notes/AGENTS.md)。

## 分层与数据流

- `main.rs` 只负责配置加载、核心依赖装配（含 `McpManager` 启停、可选 `MemoryStore` / `ScheduleStore` 初始化与 `ToolRegistry` 注入）与停机信号监听；`adapter/` 负责连接建立、状态恢复、会话级 `schedule::run` 提醒调度与退避生命周期；`router/` 只消费事件并驱动回合，不持有连接重连状态（分层边界由 `tests/repo_rules.rs` 校验）。
- 语音特性启用且 `BridgeReadiness`（Service、Stream、Actor 全就绪）成立时，TeamSpeak 文本由 `VoiceRouter` 接管以与语音共享回合取消和 TTS 出声；未就绪或未启用语音时回退至 `EventRouter`。三条入站路径（`EventRouter`、`ImRouter`、`VoiceRouter`）统一经 `router::build_turn_extras` 附加可选本地时间与热记忆快照，并经 `router/turn.rs` 进入 `LlmEngine`、`ToolRegistry` 与 `PermissionGate`，外部 MCP 工具经 `ToolRegistry` 委托 `McpManager` 执行；`schedule::run` 到点直接向 TeamSpeak 或 IM 连接器投递文本及可选 TeamSpeak TTS，不触发 LLM 回合。

## 子系统索引

| 子系统 | 职责边界 | 代码入口 |
|---|---|---|
| [会话生命周期与重连](subsystems/lifecycle.md) | 外层会话重试退避、语音桥就绪聚合、资源回收 | `main.rs`、`adapter.rs`、`adapter/lifecycle.rs` |
| [TeamSpeak 无头客户端](subsystems/ts-client.md) | 连接与原地重连恢复、音频节拍发送、消息分片、OpenProtocol | `adapter/headless.rs`、`adapter/headless/` |
| [唤醒门](subsystems/wakeword.md) | OpenWakeWord 流式推理、开门窗口与插话触发 | `adapter/headless/wakeword.rs`、`adapter/headless/wakeword/` |
| [语音回合与 gRPC 语音桥](subsystems/voice-turns.md) | 进程内 gRPC 桥、STT/TTS 流水线、活跃回合取消、出站音频总线 | `adapter/headless/voice_service.rs`、`proto/voice.proto`、`router/voice_router.rs`、`router/voice_turns.rs` |
| [多平台 IM 连接器](subsystems/im-connectors.md) | `ImConnector` 抽象、`ConnectorRegistry` 受控出站、Telegram 轮询与 Satori v1 协议客户端 | `adapter/im.rs`、`adapter/im/`、`router/im_router.rs` |
| [MCP 客户端运行时](subsystems/mcp.md) | 外部 MCP 服务器连接监管、故障隔离重连、双阶段目录刷新与外部结果隔离 | `mcp.rs`、`mcp/`、`config/mcp.rs`、`tools/mcp.rs` |
| [持久化记忆与定时提醒](subsystems/memory-and-schedule.md) | 分层 Markdown 记忆、跨平台身份映射、热上下文注入与确定性定时提醒调度 | `memory.rs`、`memory/`、`schedule.rs`、`schedule/`、`tools/memory.rs`、`tools/schedule.rs` |
| [事件路由与回合准入](subsystems/routing.md) | 触发判定、同步准入占位、到达顺序票据与回合骨架 | `router.rs`、`router/turn.rs`、`router/trigger.rs` |
| [LLM 引擎与上下文](subsystems/llm.md) | 流式补全、wire 音频体积预算、工具循环与失败分类收缩 | `llm.rs`、`llm/` |
| [模型可见提示词装配](subsystems/prompt.md) | 编译期有序段落渲染、严格变量插值、运行期上下文快照 | `prompt.rs`、`prompt/` |
| [工具系统与权限门](subsystems/tools.md) | 工具注册与 schema 过滤、按需工具加载、ACL 目标保护、外部网页与 MCP 安全清洗 | `tools.rs`、`tools/`、`permission.rs` |
| [配置加载与日志](subsystems/config.md) | 可执行文件同级配置解析校验、按日轮转日志与第三方降噪 | `config.rs`、`config/`、`log.rs` |

## 组件拓扑

```mermaid
flowchart TD
    main["main.rs：装配与信号监听"] --> adapt["adapter::run()"]
    main --> mcp["McpManager（stdio / streamable-http，故障隔离）"]
    main --> stores["MemoryStore / ScheduleStore（data/，可选）"]
    adapt --> ts["TeamSpeak 无头客户端"]
    adapt --> im["ConnectorRegistry（Telegram / Satori，故障隔离）"]
    adapt --> sched["schedule::runner（会话级确定性提醒）"]
    sched --> ts
    sched --> im
    sched --> stores
    ts --> er["EventRouter（TS 文本回退）"]
    im --> imr["ImRouter（多平台 IM 文本）"]
    ts --> hl["headless 运行时 + gRPC 127.0.0.1:50051"]
    hl --> vr["VoiceRouter（语音与就绪期 TS 文本）"]
    er --> turn["router/turn.rs → LlmEngine"]
    imr --> turn
    vr --> turn
    turn --> stores
    turn --> tools["ToolRegistry → PermissionGate"]
    tools --> mcp
    tools --> stores
```
