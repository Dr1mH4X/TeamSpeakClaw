---
sidebar_position: 4
---

# 使用指南

## 启动机器人

在配置好 `settings.toml`（以及可选的 `acl.toml`）后，直接运行程序：

```bash
./teamspeakclaw
```

如果配置正确，交互终端会显示启动阶段、连接状态与底部运行状态栏；`auto` 模式在非交互输出中自动回退为普通日志。使用 `--ui plain` 也可以显式关闭动态活动区。

```
INFO Starting TeamSpeakClaw v0.x.x
INFO Bot ready. Listening for TeamSpeak + 1 IM connector(s) events.
```

此时，机器人应该已经连接到您的 TeamSpeak 服务器。

## 命令行选项

- `--log-level <LEVEL>`：设置控制台日志级别（error、warn、info、debug、trace），默认为 info。
- `--ui <MODE>`：设置终端界面模式。`auto` 或 `plain`

## 交互方式

您可以通过以下方式与机器人交互：

1.  **频道聊天**：在频道发送消息，带上触发前缀。
    -   默认前缀：`!tsclaw`、`!bot`、`@TSClaw`
    -   例如：`!bot 播放周杰伦的夜曲`

2.  **私聊**：双击机器人进行私聊。
    -   私聊通常不需要前缀（取决于 `respond_to_private` 设置）。
    -   例如：`那个叫 User123 的人在服务器在线多久了`

3.  **Headless 语音模式**：启用 Headless 服务后，可直接通过语音与机器人交互。
    -   若配置了 Wakeword，需要先说唤醒词再下指令；唤醒后 `window_secs`（默认 10&nbsp;s）内可连续对话，机器人在播报时再说一次唤醒词会打断当前回复并接着处理这一句；播报期间不含唤醒词的补充语音会被丢弃；
    -   机器人会通过语音回复（需配置 TTS）
    -   例如：（说）`Hey Claw, 播放周杰伦的夜曲`
    -   **未开 STT 且未启用 omni 时**：语音自然语言触发不可用；文本聊天/直呼命令仍可用

4.  **语音回放**（默认开启；如需关闭，在配置里设 `enabled = false`，改配置后**重启**生效）：

    **前置**
    - 在 `acl.toml` 为需要的组或角色授予 `voice_replay` 权限（`[admin]` 管理员自动拥有，其他用户默认拒绝）。
    - **有人类在频道说话**之后再回放；窗内无人类语音时不会回放出有效内容。

    | 直呼 | 含义 |
    |---|---|
    | `!replay` | 按 `window_secs`（默认 30&nbsp;s）混音回放窗内**已录制到的**说话人 |
    | `!replay 30` | 显式 30&nbsp;s（仍 clamp 到 `window_secs`） |
    | `!replay 10` | 回放约 10&nbsp;s |
    | `!replay @Alice` | 按人回放（精确优先，其次最长匹配） |
    | `!replay @Alice Smith 10` | 空格昵称 + 秒数（N 可在名前或名后） |
    | `!replay 10 @Alice` | **合法**：秒数在前 + @昵称 |

    - 合法形式只有 **`!replay [N] [@Name]`**；秒数 **0–120**，超出报错。
    - 其它写法（如 `stop` / `status`）一律报错：`illegal command '…'; use !replay [N] [@Name]`。

    - 昵称支持 TS 插入格式：`<@clid|Name>`、`@clid|Name`、`@Name`、裸昵称。
    - 直接 `!replay` 或 `!replay @某人`；`replay` 结果里会带窗内 `speakers` 列表。
    - 昵称歧义或未命中：返回 **candidates** 名单，不任选一人。
    - 窗内没有可回放的说话人时提示：`no speakers in the last Ns recording window`（不会播放空白音频）。
    - 音乐机器人是否录制见配置里的 `musicbot_name` 说明。
    - **授权**：直呼与技能共用 ACL 中的 `voice_replay`；无权限收到 `voice_replay denied by ACL`。
    - **隐私**：单人回放比频道混音更敏感，请用 ACL 按组收紧。
    - `buffered_ms` = 实际回放时长（窗不足/新建环时不是假想满窗）。

5.  **多平台 IM 连接器**（可选）：在 `settings.toml` 中配置 `[[im_connectors]]`（Telegram 或 Satori 协议桥）后，可通过对应平台的私聊或群聊交互。

## 可用技能（Skills）

机器人目前支持以下技能（取决于您的权限配置）：

### 语音回放

自然语言示例：「刚才谁说了啥」「回放一下」「回放 Alice 最近 10 秒」。

技能参数（`action` 必填）：

| 字段 | 类型 | 说明 |
|---|---|---|
| `action` | string | 固定 `replay` |
| `seconds` | integer | 可选；合法 **0–120**，超出报错；再 clamp 到 `window_secs` |
| `speaker` | string | 可选；窗内说话人昵称（精确/最长匹配） |

### 音乐控制

TeamSpeakClaw 支持三种音乐后端：

需在 `settings.toml` 中配置 `musicbot_name`（默认 `TS3AudioBot`）。

**模式一：ts3audiobot（配置示例）**

机器人通过 TS 私信控制 [TS3AudioBot](https://github.com/Splamy/TS3AudioBot)。

| 支持的动作 | 说明 |
|---|---|
| `ts_play` / `play` | 播放歌曲（名称搜索） |
| `ts_add` | 添加音乐到下一首 |
| `ts_gedan` / `ts_gedanid` | 歌单操作（名称/ID） |
| `ts_playid` / `ts_addid` | 按 ID 播放 / 添加 |
| `next` | 下一首 |
| `stop` | 停止/暂停 |
| `ts_mode` | 播放模式（0=顺序，1=顺序循环，2=随机，3=随机循环） |
| `ts_login` | 登录（扫描二维码播放 VIP 音乐） |

**模式二：tsmusicbot**

机器人通过 TS 私信控制 [TSMusicBot](https://github.com/ZHANGTIANYAO1/teamspeak-music-bot)。

| 支持的动作 | 说明 |
|---|---|
| `play` | 播放歌曲 |
| `add` | 添加到队列 |
| `search` | 搜索并播放 |
| `playlist` | 加载歌单 |
| `pause` / `resume` | 暂停 / 继续 |
| `next` / `skip` | 下一首 |
| `previous` / `prev` | 上一首 |
| `stop` | 停止 |
| `vol` / `volume` | 音量（0–100） |
| `mode` | 播放模式（seq/loop/random/rloop） |
| `queue` | 查看队列 |
| `now` | 当前播放信息 |
| `fm` | 电台模式 |

**模式三：tsbot_backend**

通过 HTTP API 控制 [NeteaseTSBot](https://github.com/yichen11818/NeteaseTSBot)。需在 `settings.toml` 中配置 `backend = "tsbot_backend"` 和 `base_url`。

| 支持的动作 | 说明 |
|---|---|
| `status` / `features` | 查询当前播放状态与已启用音源/功能 |
| `play` / `pause` / `stop` / `next` / `previous` / `skip` | 播放控制 |
| `seek` | 跳转到指定时间（秒） |
| `search` | 多源搜索（支持 `netease`/`qqmusic`/`bilibili`/`kugou`/`jellyfin`/`ytdlp`/`local`） |
| `queue_netease` / `queue_qqmusic` | 网易云音乐（多档音质）与 QQ 音乐（`m4a`/`128`/`320`）入队 |
| `queue_bilibili` / `queue_bilibili_collection` | B 站单视频（支持多 P 批量入队）与收藏夹/合集入队 |
| `queue_kugou` / `queue_jellyfin` | 酷狗音乐与 Jellyfin 私有音乐库入队 |
| `queue_ytdlp` / `queue_url` / `queue_local` | `yt-dlp` 通用链接/歌单、直链电台与本地音频库入队 |
| `resolve_share` | 解析并可选直接入队各平台分享短链、歌单链接及 Spotify 桥接链接 |
| `queue_list` / `queue_play` / `queue_remove` / `queue_clear` | 查看、切播、移除或清空播放队列 |
| `queue_deduplicate` / `queue_shuffle_order` | 队列一键去重与打乱顺序 |
| `saved_queues` / `save_queue` / `load_saved_queue` / `delete_saved_queue` | 已存队列清单的查询、保存、加载与删除 |
| `history` / `history_stats` / `replay_history` / `lyrics` | 播放历史、听歌统计、历史重播与歌词查询 |
| `repeat` / `shuffle` | 循环模式（`none`/`once`/`all`/`one`）与随机播放开关 |
| `volume` | 音量百分比（0–200） |
| `fx` | 查询或设置输出音效（`pan`/`width`/`swap`/`bass`/`reverb` 与一键预设 `fx_preset`） |
| `sleep_timer` | 查询、设置或取消睡眠定时器（`off`/`after_track`/`minutes`） |

### 管理功能

- **踢出用户**：「把 UserA 踢出服务器」
- **封禁用户**：「封禁 UserB 10 分钟」
- **移动用户**：「把 UserA 移动到频道 12」

### 通讯功能

- **戳一戳**：「戳一下 UserA」
- **发送消息**：「给 UserA 发私信说你好」（普通用户仅限在当前会话回复，跨会话或跨平台主动发送需 `[admin]` 管理员权限）

### 信息查询

- **查询用户信息**：「UserA 的详细信息」
- **搜索网络**：「搜索今天的最新新闻」

### 持久化记忆

在 `settings.toml` 开启 `[memory]` 后默认对所有人可用（受 `[default].deny_tools` 约束）：

- **记住偏好或事实**：「记住我周五晚上 9 点打团」「记住频道规则：开黑前先检查麦克风」
- **检索历史记录**：「查一下上次关于服务器迁移的笔记」
- **跨平台绑定身份**（需 `memory:bind` 或 `[admin]` 管理员）：「把我的 TS 账号和 Telegram 账号绑定为同一人」

### 定时提醒

在 `settings.toml` 开启 `[schedule]` 后默认对所有人可用（受 `[default].deny_tools` 约束）：

- **一次性或周期提醒**：「10 分钟后提醒大家开会」「每天晚上 9 点在频道提醒打团」
- **查看与取消**：「看看现在有哪些定时提醒」「取消刚才那个提醒」
- **语音播报提醒**（仅 TeamSpeak 频道提醒，需开启 `[headless.tts]` 并授予 `schedule:tts` 或 `[admin]` 管理员）：「半小时后语音播报提醒喝水」

## 常见问题

- **机器人没反应？**
    -   检查是否使用了正确的前缀。
    -   检查后台日志是否有报错。
    -   确认 LLM API Key 是否正确且有余额。

- **提示「没有权限」？**
    -   检查 `config/acl.toml`（或内置默认权限），确认所需功能未被 `[default].deny_tools` 禁用，且您的 TeamSpeak 组名/ID 或 UID 已匹配 `[admin]` 或对应 `[[roles]]`（外部 IM 用户请检查 `trusted_users` 与 `trusted_role`）；若日志提示同名组冲突或未匹配，请按日志给出的可用列表改用数字组 ID。

- **音乐功能不工作？**
-   ts3audiobot 模式：确认 TS3AudioBot 是否在线，且昵称包含 `settings.toml` 中 `musicbot_name` 配置的值（默认 `TS3AudioBot`）。
-   tsmusicbot 模式：确认 TSMusicBot 是否在线，且昵称包含 `musicbot_name` 配置的值。
-   tsbot_backend 模式：确认 NeteaseTSBot 后端服务是否运行、`base_url` 是否正确；若特定音源、Spotify 桥接或已存队列返回 403/未启用，请先在 NeteaseTSBot Web 设置中开启对应功能开关。
