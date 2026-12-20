# Agent Note: PluginCommand 开放身份互认与 Bot 斜杠命令协议

Status: implemented

## Problem

标准 TeamSpeak 协议不区分普通客户端与机器人节点，也缺乏私信斜杠命令发现机制：若机器人在进出频道时直接广播完整命令表，极易触碰单条 `plugincmd` 1024 字节上限与服务端 Anti-Flood 踢出惩罚；同时富客户端（如 FlSpeak）补全发出的 `/replay 10` 若未做对称前缀直通，会白白退回大模型推理增加延迟与调用开销。此外，远端用户可任意填写 `client_away_message`，直接暴露给模型会引入提示词注入面。

## Decision

- **两阶段开放协议挂载**（`src/adapter/headless/open_protocol.rs`）：依托 `tsclient-rs` 的 `open-protocol` 托管能力（含进房防抖、按对端与动作隔离的冷却窗口及全局令牌桶限流），第一阶段经 `tsclient:identity` 轻量声明 `bot` 类型、`TeamSpeakClaw` 名称、版本与按需的 `chat:slash_commands` 标签；第二阶段仅在收到单播 `tsclient:commands` `list_req` 时回执 `list_ack`。
- **仅宣告兼容的单个主触发前缀与主直呼命令**：从 `config.bot.trigger_prefixes` 与 `config.voice_replay.direct_commands` 过滤掉裸前缀、多前缀、含空白或控制字符、超长及超单包预算的条目，在 OpenProtocol v1 单个列表级 `command_prefix` 约束下（兼容 `!` 与 `/` 的对称回放匹配）优先同时下发不重名的首个主触发前缀（默认 `!` + `tsclaw`）与首个原生语音回放主命令（默认 `!` + `replay`）；无法共享前缀或重名时回退为仅下发主回放命令，未启用语音回放时仅下发主触发前缀。不下发别名、外部音乐机器人命令或大模型通用工具；两者均无可用命令时自动撤下 `chat:slash_commands` 能力标签。
- **对称前缀直通**（`src/tools/voice_replay.rs`）：`parse_direct_command` 对称识别 `/` 与 `!` 前缀（如 `/replay` 与 `!replay`、`/回放` 与 `!回放`），私信与频道触发均直接本地回放，零模型调用开销。
- **三态在线状态与 `away_message` 剥离**（`src/adapter/headless/event.rs`、`src/tools/information.rs`）：在线快照与 `GetClientInfo` 暴露 `away`、`input_muted`、`output_muted`、`channel_commander` 的 `Option<bool>` 三态语义；合入快照前必须同时校验 `clid` 与非空 `uid` 一致，并全局剔除 `client_away_message` 自由文本。

## Alternatives considered

- **向模型暴露客户端 `away_message`**：任意在线成员可通过自定义离开签名向模型上下文投毒，仅暴露布尔 `away` 即可满足状态感知。
- **在进房广播里直接塞入命令清单，或把音乐/管理技能一并塞进斜杠命令列表**：前者放大广播体积与刷频被踢风险，后者误导客户端把需自然语言消歧与跨后端适配的工具当成固定语法本地命令。
- **为所有斜杠命令硬编码绕过 LLM 的命令分发器**：会让音乐点播与管理操作在本地解析器与 `Tool` 之间重复维护两套协议与鉴权。

## Consequences

FlSpeak 等兼容客户端可自动点亮机器人徽标，并在命令补全中提示频道对话触发前缀与原生语音回放指令，同时保持单包体积与请求频率处于服务端 Anti-Flood 安全边界内。
