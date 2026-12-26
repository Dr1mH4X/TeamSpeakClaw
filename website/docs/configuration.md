---
sidebar_position: 3
---

# 配置指南

下载 Release 后，解压 zip 文件，内含 `config/` 目录。直接修改其中的配置文件即可。

请根据您的需求修改配置文件。

## 1. 主配置 (settings.toml)

文件路径: `config/settings.toml`

包含连接 TeamSpeak 服务器、LLM 提供商设置和机器人行为的基本配置。

**查看完整配置示例**：[settings.toml](https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/examples/config/settings.toml)

### 无头客户端默认频道

`[headless]` 区段中的 `channel_id` 控制机器人连接成功后自动加入的初始频道：

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `channel_id` | string | `""` | 支持数字频道 ID、精确频道名称或 `父频道/子频道` 层级路径（路径片段中的 `/` 与 `\` 分别用 `\/` 与 `\\` 转义，支持可选前导 `/` 及大小写不敏感回退）；留空时停留在服务器默认频道 |

### LLM 配置

`[llm]` 区段配置 OpenAI 兼容的 Chat Completions 接口：

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `api_key` | string | `""` | API 密钥；本地免鉴权服务可留空 |
| `base_url` | string | `https://api.openai.com/v1` | API 基础 URL，仅支持 HTTP 或 HTTPS |
| `model` | string | `gpt-4o` | 模型名称 |
| `omni_model` | bool | `false` | 语音输入多模态模型（音频作为 `input_audio`，跳过 STT，`model` 需支持音频输入）；模型回复仍是文本，语音回复由 `[headless.tts]` 提供；音频轮会占用上下文体积，超出预算时从最早的音频轮开始丢弃 |
| `max_context_turns` | integer | `0` | 每个会话保留的最大对话轮数；`0` 表示禁用上下文 |

### 联网搜索

`[web_search]` 区段选择 `web_search` 工具的搜索服务；修改后重启进程生效。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `provider` | string | `exa` | `exa` 或 `parallel`；其他值会使配置加载失败 |

使用 [Parallel Search MCP](https://docs.parallel.ai/integrations/mcp/search-mcp) 时，在 `config/settings.toml` 中加入或修改以下区段，无需 Parallel 账号或 API key：

```toml
[web_search]
provider = "parallel"
```

Parallel 匿名搜索采用 Fast 模式，搜索设置由服务端管理，工具只接受 `query`；`numResults` 与 `type` 仅适用于 Exa。免费服务有用量限制，达到限额或网络请求失败时会向模型返回工具错误，不自动切换服务。

在 `config/acl.toml` 中为需要联网查询的用户组授予 `web_search`，然后向机器人发送您的问题。示例 ACL 中管理员的 `*` 已包含此权限，普通用户与访客需显式添加。查询会发送至所选外部搜索服务。

### 网页抓取

`web_fetch` 抓取指定 HTTP(S) URL 的正文，并把 HTML 转成 Markdown。在 `config/acl.toml` 中为需要该能力的用户组授予 `web_fetch`；示例 ACL 中管理员的 `*` 已包含此权限。抓取只接受公网地址：DNS 答案包含回环、私网、链路本地、保留或转换地址时整次抓取失败；只自动跟随同源重定向，最多 5 跳。

单次抓取最多读取 5 MiB 响应体、解码 100000 字符，模型可见输出最多 20000 字符，超限会追加截断提示。脚本、样式、隐藏节点和嵌入对象在转 Markdown 前移除，无法安全转换的 HTML 会以固定省略标记代替。抓取结果以固定提示开头，标明页面内容是外部不可信数据。

### 多平台 IM 连接器配置

`[[im_connectors]]` 数组用于接入外部聊天平台，支持同时配置多个实例，均无需公网回调域名。当前内置 `telegram`（Bot API Long Polling）与 `satori`（[Satori v1](https://satori.chat/) 协议桥，兼容 QQ、微信、Discord 等外部协议端）。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `id` | string | 必填 | 全局唯一连接器 ID（仅限 ASCII 字母、数字、`-`、`_`） |
| `platform` | string | 必填 | 平台类型：`telegram` 或 `satori` |
| `enabled` | bool | `false` | 是否启用该连接器实例 |
| `writable` | bool | `false` | 是否允许 `send_message` 或显式跨会话 `schedule` 主动向 `allowed_chats` 发消息（开启时必须配置非空 `allowed_chats`） |
| `allowed_chats` | 数组 | `[]` | 允许的会话 ID 白名单（字符串） |
| `allowed_users` | 数组 | `[]` | 允许的发送者 ID 白名单（字符串） |
| `trigger_prefixes` | 数组 | `["!claw", "!bot"]` | 群聊触发前缀（私聊、@机器人或回复机器人无需前缀） |
| `acl_groups` | 数组 | `[]` | 映射到 `acl.toml` 的基础 `server_group_ids` |
| `trusted_users` | 数组 | `[]` | 受信任发送者 ID 列表 |
| `trusted_acl_groups` | 数组 | `[]` | `trusted_users` 额外叠加的 `server_group_ids` |
| `bot_token` | string | `""` | Telegram Bot Token（`telegram` 启用时必填） |
| `api_base_url` | string | `https://api.telegram.org` | Telegram Bot API 基地址（仅支持 HTTP/HTTPS） |
| `endpoint` | string | `""` | Satori v1 HTTP 基地址，如 `http://127.0.0.1:5500/v1`（`satori` 启用时必填，自动派生 `ws(s)://.../events`） |
| `token` | string | `""` | Satori 访问令牌（`satori` 启用时必填） |
| `satori_platform` | string | `""` | 可选：限定 Satori 上游平台（如 `qq`）；留空取 `READY` 首个登录态 |
| `satori_self_id` | string | `""` | 可选：限定 Satori 机器人账号 ID；留空取 `READY` 首个登录态 |

**安全说明**：

- 入站默认 fail-closed：`allowed_chats` 与 `allowed_users` 均为空时拒绝所有外部入站消息；两者均非空时取交集
- 主动跨平台发送默认关闭（`writable = false`），开启后仅允许向 `allowed_chats` 白名单中的会话发送，防止提示词注入向未授权群外发消息
- 单个或全部 IM 连接器断连重连仅体现在终端状态栏（`IM 2/2` / `IM degraded` / `IM off`），不会中断或重启 TeamSpeak 主会话

### 外部 MCP 服务器配置

`[[mcp_servers]]` 数组用于接入外部 MCP（Model Context Protocol）服务器，支持同时配置多个实例，在对话回合内按需发现并加载外部工具。在配置文件中写出条目即自动启用，程序按 `command` 与 `url` 自动区分本地（`stdio`）与云端（`streamable-http`）传输，内置 15 秒启动握手超时、30 秒单次调用超时与后台故障隔离重连。

**本地 MCP（`stdio`）字段**：

| 字段 | 类型 | 说明 |
|---|---|---|
| `name` | string | 必填，全局唯一服务器名称（1–32 位 ASCII 字母、数字、`-`、`_`） |
| `description` | string | 可选，服务简介（展示在 `mcp_tools` 的 `list` 服务器摘要中） |
| `command` | string | 必填，单行启动命令，按 POSIX shell 规则拆分，支持开头 `KEY=VAL` 环境变量前缀与单/双引号转义 |

**云端 MCP（`streamable-http`）字段**：

| 字段 | 类型 | 说明 |
|---|---|---|
| `url` | string | 必填，HTTP(S) 端点地址（省略协议时自动补全 `https://`；按域名自动推导服务名，如 `mcp.example.com` -> `mcp_example_com`） |
| `client_id` | string | 可选，OAuth 2.0 `client_credentials` 客户端 ID（须与 `client_secret` 成对填写；均留空表示免鉴权） |
| `client_secret` | string | 可选，OAuth 2.0 `client_credentials` 客户端密钥（须与 `client_id` 成对填写） |

示例配置（同时展示本地与云端 MCP）：

```toml
[[mcp_servers]]
name = "filesystem"
description = "读取指定目录下的本地文件"
command = "npx -y @modelcontextprotocol/server-filesystem /tmp"

[[mcp_servers]]
url = "https://mcp.example.com/mcp"
client_id = ""
client_secret = ""
```

**安全与认证说明**：

- 每个条目必须且只能配置 `command`（本地）或 `url`（云端），且所有解析后的服务器名称全局唯一
- 云端 MCP 填写 `client_id` 与 `client_secret` 后自动执行无头 OAuth 2.0 `client_credentials` 鉴权（经 RFC 9728 受保护资源元数据与 RFC 8414 / OIDC 授权服务器元数据发现令牌端点），自动缓存并在过期或收到 401 时刷新 Bearer 令牌；`client_secret`、动态 `access_token` 与本地命令行敏感环境变量在日志和报错中自动脱敏
- 云端 MCP 支持公网、本机回环（`127.0.0.0/8`、`::1`）与内网私网地址（RFC1918、IPv6 ULA），同时启用逐请求 DNS 校验钉扎与禁用自动重定向，始终拒绝未指定地址（`0.0.0.0`、`::`）、组播、广播以及链路本地地址（含云元数据 `169.254.169.254` 与 `fe80::/10`）
- 外部 MCP 工具返回按不可信外部数据隔离包装并受统一字符上限截断，图像、音频与嵌入式资源降级为占位说明而不回传 base64
- 单个 MCP 服务器启动失败、断连或调用超时仅触发该服务器后台指数退避重连，不会影响 TeamSpeak 会话、IM 连接器或其他 MCP 服务器

### 音乐后端配置

`[music_backend]` 区段控制音乐功能使用哪个后端：

| 值 | 说明 |
|---|---|
| `ts3audiobot` | （配置示例）通过 TS 私信控制 TS3AudioBot，需确保音乐机器人昵称为 `TS3AudioBot` |
| `tsmusicbot` | 通过 TS 私信控制 [TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot) |
| `tsbot_backend` | 通过 HTTP API 控制 [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot)，需设置 `base_url` |

`musicbot_name`：音乐机器人在 TeamSpeak 里的昵称（按子串匹配）。该机器人的**语音不会**用于 STT，语音回放也**不会录制**它的音频；若在 `!replay` 中点到该昵称，机器人会提示未录制。

使用 `tsbot_backend` 连接 [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot)（推荐 v1.4+）的示例配置：

```toml
[music_backend]
backend = "tsbot_backend"
base_url = "http://127.0.0.1:8009"
musicbot_name = "TSBot"
```

`base_url` 填写 NeteaseTSBot 后端 HTTP 服务地址（或反代后的 `/api` 前缀）。多音源搜索与入队（网易云、QQ 音乐、酷狗、B 站、Jellyfin、yt-dlp、直链电台、本地音频）、分享短链与 Spotify 桥接及已存队列等能力以 NeteaseTSBot Web 设置中实际开启的开关为准；若在 NeteaseTSBot 开启了 `audio_fx_admin_only`，则 `fx` 仅支持查询当前音效，修改音效会返回 401。完整动作列表见 [usage.md](usage.md)。

### 回复模式

`default_reply_mode` 仅当触发消息来自频道或服务器广播时生效：

- `"private"` — 私聊回复触发者（默认）
- `"channel"` — 在当前频道回复
- `"server"` — 服务器广播

私聊触发的消息始终以私聊方式回复。
语音 STT 触发后的回复也遵循该模式。

### 语音回放

配置区段 `[voice_replay]` 控制 TeamSpeak 录音窗回放。默认开启，访问受 `acl.toml` 的 `voice_replay` 权限控制；**修改配置后需重启进程**生效（无热重载）。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | bool | `true` | 是否启用录制回放与语音回放技能/直呼 |
| `window_secs` | integer | `30` | 录音窗秒数，合法范围 **1–120**；`seconds` 超窗时 clamp |
| `direct_commands` | 数组 | `["!replay", "!回放"]` | 频道直呼前缀 |

- 语音回放技能与直呼（`!replay [N] [@Name]`）**共用同一 ACL**。
- **缺省** `!replay`：按 `window_secs`（默认 30s）混音回放窗内**已录制到的**说话人（不含机器人自己；音乐机器人见上方 `musicbot_name` 说明）。
- **空窗**：窗内没有可回放的说话人时提示 empty，不会播放空白音频。
- 昵称支持 `<@clid|Name>` / `@clid|Name` / `@Name` / 裸昵称。
- 单人回放比频道混音更敏感，请按组在 `acl.toml` 授予 `voice_replay`。
- 无 STT/TTS 仅开本开关时也可录制与回放（只听不说）；语音自然语言触发仍需 STT。
- 语法与用法见 [usage.md](usage.md)。

### 持久化记忆

`[memory]` 区段控制持久化记忆与跨平台身份映射，默认关闭；修改后重启进程生效。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | bool | `false` | 是否启用持久化记忆存储与 `memory` 工具 |

```toml
[memory]
enabled = true
```

启用后，记忆文件保存在可执行文件同级 `data/` 目录下：`data/identities.json`（跨平台身份绑定）、`data/memory/channel.md`（频道常驻记忆，最多 500 字符）、`data/memory/people/<person_id>.md`（个人档案，最多 600 字符）以及 `data/memory/notes/YYYY-MM-DD.md`（按本地日期切分的日志笔记，单条最多 200 字符，90 天自动清理）。Markdown 文件可直接人工编辑，程序按文件变更自动热重载，无需重启。每回合仅按字符预算向模型注入频道记忆与当前发言人档案，并标记为不可信参考事实。

### 定时提醒

`[schedule]` 区段控制确定性定时提醒，默认关闭；修改后重启进程生效。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | bool | `false` | 是否启用定时提醒存储、后台调度器与 `schedule` 工具 |

```toml
[schedule]
enabled = true
```

启用后，任务保存在可执行文件同级 `data/schedules.json`（最多 64 条活跃任务，支持 `once`、`daily`、`weekly`）。提醒到点由后台调度器直接发送文本，不触发 LLM 回合。默认投递至创建来源（TeamSpeak 频道/私聊或原 IM 会话），跨会话显式投递至 IM 需连接器开启 `writable = true` 且目标位于 `allowed_chats`；TeamSpeak 频道提醒可选开启语音 TTS 播报（需开启 `[headless.tts]` 并授予 `schedule:tts` 权限；私聊提醒不支持 TTS 以避免频道公放）。停机或离线超过 10 分钟宽限窗口的一次性任务自动过期，周期任务直接顺延至下一次未来触发时刻，不补发堆积提醒。

### 系统提示词

系统提示词与 TTS 风格提示内置于程序，不作为配置项提供。

## 2. 权限配置 (acl.toml)

文件路径: `config/acl.toml`

控制哪些用户组可以使用哪些功能。**所有匹配规则的允许技能会合并收集**（非首个匹配），取并集。

**查看完整配置示例**：[acl.toml](https://github.com/Dr1mH4X/TeamSpeakClaw/blob/main/examples/config/acl.toml)

### 服务器组 ID

`server_group_ids` 填 TeamSpeak 服务器组 ID：默认布局是 `6` Server Admin、`7` Normal、`8` Guest，示例即按这三个组划分权限。频道组是另一套编号（「频道管理员」是 `5`），不要和服务器组混用；`protected_group_ids`（默认 `[6, 7, 8]`）列出不允许被未授权用户踢出或封禁的组。

### 可用技能名称

| 技能名 | 说明 |
|---|---|
| `poke_client` | 戳一戳用户 |
| `send_message` | 发送消息（支持 TeamSpeak 与开启 `writable` 的 IM 连接器） |
| `kick_client` | 踢出用户 |
| `ban_client` | 封禁用户 |
| `move_client` | 移动用户到指定频道 |
| `get_client_info` | 获取用户详细信息 |
| `music_control` | 音乐控制 |
| `web_search` | 搜索最新网络信息 |
| `web_fetch` | 抓取指定公网 HTTP(S) URL 的正文并转为 Markdown |
| `voice_replay` | 语音窗口回放：可对窗内说话人执行 `!replay [N] [@Name]`；单人回放更敏感 |
| `mcp_tools` | 外部 MCP 工具目录与按需加载入口（拥有 `*` 或任一 `mcp:<server>:*` / `mcp:<server>:<raw_tool>` 权限时自动暴露） |
| `memory` | 读写持久化记忆（跨平台身份绑定与修改他人档案需 `memory:bind` 或 `*`） |
| `schedule` | 创建、查看与取消确定性定时提醒（开启 TeamSpeak 语音 TTS 播报需 `schedule:tts` 或 `*`） |

### IM 连接器与跨平台行为说明

- 未启用任何 `[[im_connectors]]` 实例时，程序仅运行 TeamSpeak 路由，状态栏显示 `IM off`。
- TeamSpeak 专属工具（`kick_client`、`ban_client`、`move_client`、`voice_replay`）在外部 IM 上下文中显式拒绝执行。

### IM 连接器权限映射（ACL）

外部 IM 平台不存在 TeamSpeak 的服务器组概念，请在 `settings.toml` 的每个 `[[im_connectors]]` 实例中显式配置组 ID 映射：

- `acl_groups`：该连接器全部准入用户的基础 `server_group_ids`（例如设 `[8]` 复用 Guest 规则，或自定专用组 ID）
- `trusted_users` + `trusted_acl_groups`：当发送者 ID 命中 `trusted_users` 时额外叠加的 `server_group_ids`

所有映射组 ID 与 `acl.toml` 的 `server_group_ids` 规则共用同一并集鉴权逻辑。

### MCP 工具权限粒度（ACL）

外部 MCP 工具默认拒绝，可在 `acl.toml` 的 `allowed_tools` 中按以下三种模式授权：

- `*`：允许全部内置技能与全部已配置 MCP 服务器的工具
- `mcp:<server>:*`：允许指定 MCP 服务器的全部工具（本地 MCP 的 `<server>` 为 `settings.toml` 中的 `name`，如 `mcp:filesystem:*`；云端 MCP 由 `url` 域名自动推导，如 `mcp.example.com` 对应 `mcp:mcp_example_com:*`）
- `mcp:<server>:<raw_tool>`：仅允许指定 MCP 服务器的单个原始工具（`<raw_tool>` 为服务器声明的原始工具名）

只要调用者命中上述任一模式，常驻入口 `mcp_tools` 即自动可见；模型在回合内先列出并按需加载已授权工具，再执行调用，每个阶段均独立复核 ACL。

### 记忆与定时提醒权限粒度（ACL）

持久化记忆与定时提醒工具均默认拒绝，可在 `acl.toml` 的 `allowed_tools` 中按以下粒度授权：

- `memory`：允许检索与查看记忆、更新频道记忆、追加日志笔记以及维护调用者本人的个人档案
- `memory:bind`：包含 `memory` 全部基础权限，并额外允许跨平台绑定身份（`bind_identity`）及修改他人档案（`*` 自动包含此权限）
- `schedule`：允许创建、查看与取消定时提醒（普通用户只能查看和取消本人创建的提醒；命中 `can_target_admins = true` 或 `*` 的管理员可查看和取消任意提醒）
- `schedule:tts`：包含 `schedule` 全部基础权限，并额外允许在开启 `[headless.tts]` 时为 TeamSpeak 频道提醒启用语音播报（`*` 自动包含此权限）

授予 `memory:bind` 或 `schedule:tts` 时，对应的 `memory` 或 `schedule` 工具会自动暴露，无需重复填写基础权限名。
