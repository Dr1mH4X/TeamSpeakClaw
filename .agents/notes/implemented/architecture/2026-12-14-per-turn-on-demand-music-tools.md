# Agent Note: tsbot_backend 进阶音乐子工具的回合内按需加载与出站收敛

Status: implemented

## Problem

NeteaseTSBot 后端提供 39 个动作与 47 个扁平参数；若将全部动作与参数塞进常驻 `music_control` 单一工具 schema，仅音乐工具一项紧凑 JSON 就达 6,650 字符（占全开 10 工具总 schema 的 61.3%，超过 system 提示词与其余 9 个工具之和），既在闲聊回合持续消耗前缀 token，也增加中小模型在多个 ID 与上限字段间错选参数的概率。同时，无统一字符上限的工具输出与上游非 2xx 错误体会直接放大上下文体积，且将全部 HTTP 动作统一设为 30s 超时会在后端异常时长时间占用会话锁与并发槽位。

## Decision

- **常驻高频核心与按需进阶分组**（`src/tools/music.rs`）：`tsbot_backend` 的常驻 `music_control` 仅保留 16 个高频播控/检索/点歌/分享解析动作与 `load_modules` 入口，并在工具描述中以单行目录列出四个进阶模块（`music_sources`、`music_queue`、`music_saved_queues`、`music_extras`）；其余 23 个低频动作拆分到四个高内聚子工具中，并复用 `src/tools/music/tsbot_http.rs` 的 `TsBotCommand` 强类型反序列化与校验。直接向 `music_control` 传入进阶动作名时返回明确纠偏报错，指明所属模块与 `load_modules` 调用方式。破坏性动作（`queue_clear`、`delete_saved_queue` 与显式传 `overwrite=true` 的 `save_queue`）在对应子工具和参数描述中显式注明后果与用户明确授权约束，且 `save_queue` 未传 `overwrite` 时由客户端默认显式发送 `overwrite=false` 避免静默覆盖。
- **回合内动态可见性接缝**（`src/llm/tool_loop.rs`、`src/tools.rs`、`src/router/turn.rs`）：`ToolExecutor` 将 `tool_schemas(&self)` 定义为必需方法，`run_tool_loop` 在每轮迭代开始时读取当前有效工具列表；`TurnExecutor` 持有单回合作用域的 `TurnToolState`，通过 `ToolRegistry::to_tool_schemas_for_turn` 与 `ToolRegistry::execute_tool_in_turn` 维护已加载模块。新加载的子工具按确定性顺序追加在初始有序工具之后以保护前缀缓存，回合结束随 `TurnExecutor` 释放，下一用户回合恢复精简常驻集合。四个子工具不进入 `DEFAULT_TOOLS` 与 `acl.toml`，严格要求 `is_tool_allowed("music_control", allowed_tools)` 与 `backend == "tsbot_backend"` 同时成立，且加载前直接调用子工具一律拒绝。
- **统一输出预算与分级 HTTP 超时**（`src/tools.rs`、`src/tools/music/tsbot_http.rs`）：`ToolRegistry::execute_tool_in_turn` 对所有工具输出与错误文本实施 20,000 UTF-8 字符安全上限并附带缩小查询范围提示（仅对 `trust == "untrusted_external"` 的 `web_search` / `web_fetch` JSON 信封优先收缩 `result` 保持外层 JSON 合法，保留 `web_fetch::TRUNCATION_FOOTER` 并剥离二次截断后会失真的 `web_search` 条数尾注）；`tsbot_http` 在保留 4 MiB 流式读取上限的同时将非 2xx 错误体截断至 2,000 字符，并将超时拆分为常规 15s 与慢解析 30s（仅 `resolve_share`、`queue_ytdlp`、`queue_bilibili_collection` 与 `search(source="ytdlp")` 使用 30s）。

## Alternatives considered

- **将四个进阶分组直接注册为 `DEFAULT_TOOLS` 顶层工具**：虽然能让各工具参数高内聚，但会破坏既有 `acl.toml` 中 `allowed_tools = ["music_control"]` 的零配置兼容，且常驻前缀总体积仍包含全部 39 个动作的参数定义。
- **启动时探测 NeteaseTSBot `/features` 动态裁剪 schema**：会在进程启动期引入对音乐后端存活状态的强耦合，无法反映运行期后端能力切换，也无助于降低已开启全部音源时的常驻前缀体积。
- **在工具层引入通用的跨工具动态插件注册框架**：当前仅有 `tsbot_backend` 音乐工具存在大动作集按需拆分需求；保持 `TurnToolState` 与 `ToolExecutor::tool_schemas` 的最小接缝更符合克制抽象准则。

## Consequences

- 全开 10 工具状态下，`tsbot_backend` 的常驻 `music_control` schema 由 6,650 字符降至 2,403 字符（降低 63.9%），全开工具总 schema 由 10,852 字符降至 6,605 字符（降低 39.1%），`system_prompt()` 保持 952 字符不变，且 `ts3audiobot`、`tsmusicbot` 与既有配置文件结构完全不受影响。
- 模型在单回合内首次使用进阶音乐能力需多执行一次 `load_modules` 工具调用；该一次性延迟只发生在低频进阶路径，并换取所有常规与闲聊回合的前缀精简。
- 任意工具的超长返回与上游 HTTP 异常体均受固定 UTF-8 字符上限保护，避免撑爆单轮工具消息体积。
