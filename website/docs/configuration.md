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

### NapCat 配置详解

`[napcat]` 区段用于配置 QQ 机器人功能，通过 NapCat（OneBot 11 协议实现）连接 QQ。

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `enabled` | bool | `false` | 是否启用 NapCat 适配器 |
| `ws_url` | string | `ws://127.0.0.1:3001` | NapCat WebSocket 服务地址 |
| `access_token` | string | `""` | 访问令牌（若 NapCat 设置了鉴权则填写） |
| `listen_groups` | 数组 | `[]` | 监听的群 ID 列表，空列表表示监听所有群 |
| `trigger_prefixes` | 数组 | `["!claw", "!bot"]` | 群聊触发前缀（私聊无需前缀） |
| `trusted_groups` | 数组 | `[]` | 信任的群 ID 列表，群内所有成员可使用机器人 |
| `trusted_users` | 数组 | `[]` | 信任的用户 QQ 号列表，私聊和群聊均可使用 |

**前置要求**：

1. 安装并运行 [NapCat](https://napneko.github.io/)
2. 确保 NapCat 的 WebSocket 服务已启用（默认端口 3001）

**使用方式**：

- **QQ 私聊**：信任用户直接发送消息给机器人，无需前缀
- **QQ 群聊**：使用触发前缀（如 `!claw 播放音乐`）或 @机器人 触发

**安全说明**：

- 仅 `trusted_users` 中的用户可以私聊机器人
- 仅 `trusted_groups` 中的群成员或 `trusted_users` 中的用户可以在群聊中使用机器人
- 建议仅添加信任的用户和群组，避免滥用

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
| `send_message` | 发送消息（跨平台路由，支持 TS 或 NapCat） |
| `kick_client` | 踢出用户 |
| `ban_client` | 封禁用户 |
| `move_client` | 移动用户到指定频道 |
| `get_client_info` | 获取用户详细信息 |
| `music_control` | 音乐控制 |
| `web_search` | 搜索最新网络信息 |
| `web_fetch` | 抓取指定公网 HTTP(S) URL 的正文并转为 Markdown |
| `voice_replay` | 语音窗口回放：可对窗内说话人执行 `!replay [N] [@Name]`；单人回放更敏感 |

### NapCat 与跨平台行为说明

- `enabled = false` 时，程序仅运行 TeamSpeak 路由，不会因 NapCat 分支提前退出。
- 群聊受 `listen_groups` 与 trusted 规则影响；私聊仅接受 `trusted_users` 列表中的用户。

### NapCat 权限映射（ACL）

NapCat 不存在 TeamSpeak 的服务器组/频道组概念，因此项目在权限检查时使用"虚拟组 ID"映射到 `acl.toml` 的 `server_group_ids`：

- `9000`：任意 NapCat 用户
- `9001`：NapCat 群聊上下文
- `9002`：`trusted_users` 中的用户
- `9003`：`trusted_groups` 中群成员

您可以在 `acl.toml` 中为这些组配置规则，实现 NC 专用权限控制。
