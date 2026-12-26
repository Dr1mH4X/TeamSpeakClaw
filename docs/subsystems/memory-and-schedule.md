# 持久化记忆与定时提醒

负责可执行文件同级 `data/` 目录下的分层 Markdown 记忆、跨平台稳定身份映射、每回合热上下文注入，以及不触发 LLM 回合的确定性定时提醒存储与会话级后台调度（入口：`src/memory.rs`、`src/memory/`、`src/schedule.rs`、`src/schedule/`、`src/tools/memory.rs`、`src/tools/schedule.rs`、`src/adapter.rs`）。

## 职责

- `MemoryStore`（`src/memory/store.rs`）管理 `data/identities.json`、`data/memory/channel.md`、`data/memory/people/<person_id>.md` 与按本地日期切分的 `data/memory/notes/YYYY-MM-DD.md`；通过有界 64 条 `ProfileLruCache` 与文件 `(modified, len)`（Unix 额外含 `ino`）`FileSignature` 校验实现人工编辑的零重启热重载，并由 `src/memory/search.rs`（`execute_search`）提供多词相关性与时效加权的冷记忆检索。
- `src/memory/identity.rs` 定义跨平台稳定身份键 `PlatformKey`（`ts:<uid>` 与 `im:<connector_id>:<sender_id>`）、版本化 `IdentityIndex`（`version = 1`）与确定性 `person_id` 分配（`p_<SHA-256 前 12 位小写十六进制>`，合法字符集 `^[a-z0-9_-]{2,32}$`），显式拒绝空值、临时 `clid:*`、空白/控制/隐藏格式字符与非法路径字符。
- `MemoryTool`（`src/tools/memory.rs`）与 `ScheduleTool`（`src/tools/schedule.rs`）仅在各自存储启用时注册进 `ToolRegistry`，基础能力（`memory`、`schedule`）属默认开放常规工具，高影响子权限（`memory:bind`、`schedule:tts`）与管理员覆盖（`has_admin_override`）由 `src/permission.rs` 细粒度 ACL 约束。
- `ScheduleStore`（`src/schedule/store.rs`）持久化 `data/schedules.json` 中的定时提醒（最多 64 条活跃任务，支持 `Once`、`Daily`、`Weekly` 本地墙钟周期与 `tokio::sync::Notify` 即时唤醒）；`schedule::run`（`src/schedule/runner.rs`）由 `adapter::run_connected_session` 通过 `ScheduleRunnerGuard` 挂载在当前已连接会话生命周期内，负责到点直接投递文本与可选 TeamSpeak 语音 TTS。

## 关键路径与序列

1. **启动装配**：`main.rs` 相对 `config::data_dir()`（`exe_dir()/data/`）按 `[memory].enabled` 与 `[schedule].enabled` 分别调用 `MemoryStore::open`（校验 `identities.json` 并按 90 天保留期惰性清理过期日志）与 `ScheduleStore::open`，将可选存储注入 `ToolRegistry::with_defaults` 与 `AdapterHandles`。
2. **回合热记忆与本地时间注入**：三条入站路径（`ts_router.rs`、`im_router.rs`、`voice_router.rs`）在构造 `RuntimeContext` 时统一调用 `router::build_turn_extras`：`[schedule]` 启用时注入 `format_local_now()`（`Now: YYYY-MM-DDTHH:MM±HH:MM`），`[memory]` 启用时调用 `MemoryStore::render_hot_context` 渲染频道与当前发言人热记忆（总预算 `<= 800` 字符、频道 `<= 450` 字符、说话人 `<= 270` 字符，冠以不可信事实头并中和正文内伪造的 `[Channel]` / `[Speaker ...]` / `Memory (...)` 段落行），经 `ts_context_with_extras` 或 `im_context_with_extras` 随当回合 `user` 消息下发。
3. **记忆写入、检索与跨平台合并**：`save_channel`、`save_profile` 与 `identities.json` 写入均经同目录临时文件 + `flush`/`sync_all` + 原子 `rename` 落盘（`save_profile` 在 `identities.json` 落盘失败时回滚档案文件）；`append_note` 经 `append_line_synced` 单次写入单行 `- [HH:MM] [<tag>] <text>` 并在跨日时惰性清理过期日志；`bind_identity` 将多个平台键合并到同一 `person_id`，按实际非空内容决定迁移或将旧档案归档至 `people/.superseded/` 并通过 `previous_profiles`（带 `trust: "untrusted_memory"` 声明）返回给模型整合；`search` 仅在刷新并克隆 `IdentityIndex` 时短暂持锁，随后在无锁状态下扫描磁盘并返回前 5 条命中，且在计算注水预算时预留 JSON 信封与转义开销，使渲染文本与序列化 JSON 均不超过 1,500 字符且保留顶条汇总尾注。
4. **会话级定时提醒调度与投递**：`adapter::run_connected_session` 在 `headless::Runtime::start` 成功后通过 `ScheduleRunnerGuard::spawn` 启动 `schedule::run`（绑定会话子 `CancellationToken`）。运行器按 `next_wakeup_utc` 与 `MAX_IDLE_SLEEP_SECS`（30 秒）休眠并监听 `Notify`，并在内存中记录「已投递但落盘 `mark_delivered` 失败」的 `(id, due_at_utc)` 集合以防磁盘短暂不可写时重复补发。到点后不发起任何 LLM 回合：TeamSpeak 频道/私聊经唯一出口 `TsAdapter::send_text_message`（底层委托 `text_util::send_text_message`）发送 `[提醒] <text>`，其中 `TsPrivate { uid }` 实时查询 `list_clients` 将稳定 `uid` 解析为当前在线 `clid`；原 IM 会话（`explicit_outbound = false`）复核连接器准入与 `ConnectorState::Connected` 后调用 `send_text`，显式跨会话 IM 目标（`explicit_outbound = true`）经 `ConnectorRegistry::send_outbound` 强制校验连接器注册、`writable` 与 `allowed_chats`（未启用连接器已在 `im::start_connectors` 过滤）；TeamSpeak 频道提醒（`TsChannel`）开启 `speak_tts` 且 `[headless.tts]` 启用时，在文本送达后尽力经 `OpenAiSpeechProvider` 与 `VoiceAudioHandles` 播报音频，停机取消立即中止合成以免阻塞 `mark_delivered`。会话退出、headless 故障或 future 丢弃时，`ScheduleRunnerGuard` 先于连接器与 `TsAdapter` 完成取消并经 `join_or_abort` 回收任务。

## 不变量

- 持久化数据目录恒相对 `exe_dir()` 解析为 `data/`，默认 `[memory].enabled = false` 与 `[schedule].enabled = false`，关闭时零文件写入、零工具注册与零热上下文开销。
- 热记忆仅进入当前回合 `user` 消息的 `RuntimeContext`，绝不写入 `ContextWindow` 对话历史，也不修改静态 `prompt::system_prompt()`；频道与发言人记忆均为空时完整省略，不输出占位符。
- 磁盘文件热重载与写入互斥串行于 `MemoryStore` 与 `ScheduleStore` 内部状态锁下（`MemoryStore::search` 扫描不持锁）；两者所有文件读写均经 `symlink_metadata` 拒绝符号链接与非普通文件并强制字节上限（`identities.json <= 1 MiB`、`schedules.json <= 1 MiB`、`channel.md`/档案 `<= 64 KiB`、日志 `<= 512 KiB`），且写入均经随机 UUID 临时文件 + `flush`/`sync_all` + 原子 `rename`（Unix 同步父目录）落盘。`ScheduleStore::open` 校验每条任务的唯一 `id`、墙钟时间、文本与目标不变量；`MemoryStore` 缓存仅依据文件签名复用，人工编辑或删除磁盘文件后在下一次读取或热上下文渲染时立即生效；`get_profile` 等只读操作绝不在磁盘创建新文件或绑定记录，且仅在调用者为本人或持有 `memory:bind`/命中 `[admin]` 时返回 `bound_keys`。
- 临时 TeamSpeak `clid:*` 绝不进入 `identities.json` 与 `schedules.json`：`bind_identity`、修改他人档案及使用他人 `person_id` 标记日志均强制要求 `memory:bind` 或命中 `[admin]`，显式传入空白 `person_id` 直接报错拒绝，且仅提供 1 个平台键时必须显式给出 `person_id`；`ScheduleTool` 的创建与非管理员取消要求稳定 `PlatformKey`，`list` 按调用者归属过滤（仅管理员覆盖 `has_admin_override` 可查看全部）并附带 `trust: "untrusted_schedule"` 与不可信数据声明。
- 定时提醒是纯确定性投递机制：到点绝不触发 LLM 回合，不实现随机语音插话；`delay_seconds` 与 `due_at` 统一受 10 秒至 10 年边界约束；`TsPrivate` 目标不在线或连接器暂时断开时仅在 10 分钟宽限窗口（`MISSED_GRACE_SECS = 600`）内按 30 秒间隔（`RETRY_INTERVAL_SECS = 30`）重试，超过宽限窗口的一次性任务转为 `Expired` 且不发送，周期任务直接按本地墙钟推进至下一次未来触发时刻（兼容夏令时回拨与春跳空洞），绝不在停机恢复后补发堆积风暴。
- 已完成、已取消（按 `cancelled_at_utc` 计时）与已过期的提醒记录保留 24 小时（`COMPLETED_RETENTION_SECS = 86_400`）后在后续调度周期自动清理，且非活跃历史与活跃任务总数受 `MAX_TOTAL_SCHEDULES = 256` 硬上限裁剪；非活跃记录不占用 64 条活跃任务配额。
- 显式跨会话 IM 定时提醒在创建期（`ScheduleTool` 校验 `enabled && writable && allowed_chats`）与投递期（`ConnectorRegistry::send_outbound` 校验连接器已注册、`writable` 与 `allowed_chats`，未启用连接器由 `im::start_connectors` 排除）双重 fail-closed 校验；`speak_tts` 严格限定 TeamSpeak 频道目标（`TsChannel`，拒绝 `TsPrivate` 以免在语音频道公放私聊提醒）且必须同时满足 `headless.tts.enabled = true` 与 `schedule:tts` 或命中 `[admin]` 权限。

## 相关决策

- [持久化记忆、跨平台身份映射与确定性定时提醒](../../.agents/notes/implemented/feature/2026-12-26-persistent-memory-and-schedule.md)
- [TS 调用者身份键：准入键与会话键分离](../../.agents/notes/implemented/bug-fix/2026-10-15-ts-caller-identity-keys.md)
- [通用多平台 IM 连接器架构与故障隔离](../../.agents/notes/implemented/architecture/2026-12-25-im-connector-architecture.md)
