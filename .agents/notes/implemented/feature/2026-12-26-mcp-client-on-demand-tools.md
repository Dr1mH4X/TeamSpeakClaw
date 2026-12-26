# Agent Note: 外部 MCP 客户端接入与回合内按需工具加载

Status: implemented

## Problem

TeamSpeakClaw 内置工具覆盖通信、管理、联网搜索、网页抓取、音乐与语音回放，但用户仍希望按需复用外部 MCP（Model Context Protocol）生态中的工具（本地文件系统、知识库、代码检索、自托管与云端服务等），而不必为每项外部能力在主仓库硬编码 Rust 工具与配置结构。若直接把全部已连接 MCP 服务器的全部工具全量注入每轮请求，常驻工具 schema 体积会迅速超过 8,000 字符上限，在闲聊与常规回合持续浪费前缀 token，并引入跨服务器重名冲突与不合规函数名风险。同时，外部 MCP 子进程与远程 HTTP/SSE 服务属于不可信外部边界：子进程异常可能挂死或遗留孤儿进程组，远程端点存在云元数据探测与凭据泄漏风险，云端 MCP 服务常要求 OAuth 2.0 鉴权，非文本二进制结果（base64 图像/音频/嵌入资源）与提示词注入载荷会污染上下文，且单个外部服务器抖动不能中断 TeamSpeak 主会话或语音插话取消链路。

## Decision

- **协议栈选型与 `reqwest` 0.12 自定义传输适配**（`Cargo.toml`、`src/mcp/http_transport.rs`）：引入 `rmcp` 并仅启用 `client`、`transport-child-process`、`transport-streamable-http-client`（关闭默认特性及内置 `reqwest` 特性），复用其协议版本协商、分页 `tools/list`、`tools/list_changed`、`Mcp-Session-Id` 会话管理与跨平台进程树清理能力；在 `src/mcp/http_transport.rs` 中基于仓库既有的 `reqwest` 0.12（`rustls` + `ring`）实现 `McpHttpClient`（`StreamableHttpClient`）与 `McpDnsResolver`（`reqwest::dns::Resolve`），避免拉入 `reqwest` 0.13 与 `aws-lc-rs`/`cmake` 导致 `rustls` 双加密提供者冲突，并获得逐请求 DNS 校验、连接地址钉扎、显式非 2xx 拒绝（拦截 3xx 重定向）与有界响应读取控制权。
- **3+3 最小配置面、自动推断与网络/进程安全边界**（`src/config/mcp.rs`、`src/mcp/redact.rs`）：`[[mcp_servers]]` 配置出现即启用，内置 15s 启动超时（`STARTUP_TIMEOUT_SECS`）、30s 单次调用超时（`TOOL_CALL_TIMEOUT_SECS`）与常驻故障隔离重连，本地与云端各保留 3 个互斥字段并由 `McpServerConfig::transport` 自动推断传输方式：本地 `stdio` 仅含 `name`（`^[A-Za-z0-9_-]{1,32}$`）、可选摘要 `description`（呈现在 `mcp_tools` `list` 服务器摘要）与单行 `command`（由 `parse_stdio_command` 按 POSIX shell 规则拆分前导 `KEY=VAL` 环境变量、可执行程序与参数，支持单/双引号与转义）；云端 `streamable-http` 仅含 `url`（`normalize_mcp_http_url` 对无协议前缀自动补全 `https://`，`derive_cloud_server_name` 按域名推导唯一服务名并在超长时附加 SHA-256 后缀）与成对可选的 `client_id` / `client_secret`。`is_allowed_mcp_ip` 放行公网、回环（`127.0.0.0/8`、`::1`）与私网段（RFC1918、IPv6 ULA），同时无条件拦截未指定地址（`0.0.0.0`、`::`）、链路本地地址（`169.254.0.0/16`、`fe80::/10`，含云元数据 `169.254.169.254`）、组播、广播与保留地址。`stdio` 经 `TokioChildProcess` 将 `stderr` 导向异步脱敏管道以免破坏终端 UI，并在停机时清理整棵子进程树；`SecretRedactor` 按最长优先在截断前将本地敏感环境变量值、云端 `client_secret` 与运行期动态令牌替换为 `[REDACTED]`。
- **无头 OAuth 2.0 `client_credentials` 自动发现与刷新**（`src/mcp/oauth.rs`、`src/mcp/http_transport.rs`）：云端 MCP 同时配置 `client_id` 与 `client_secret` 时装配 `OAuthTokenProvider`，复用与传输层相同的 `McpDnsResolver`、禁代理与禁重定向策略完成 RFC 9728 受保护资源元数据发现与 RFC 8414 / OIDC 授权服务器元数据发现（当 MCP 端点为 `https` 时要求元数据与 `token_endpoint` 同样为 `https`），通过 `grant_type=client_credentials` 换取并缓存 Bearer 令牌，在过期前主动刷新，并在 `McpHttpClient` 收到 HTTP 401 时解析 `WWW-Authenticate`（`resource_metadata` 与 `scope`）强制刷新后单次重试；动态获取的 `access_token` 经 `SecretRedactor::add_runtime_secret` 实时加入脱敏集，确保全链路日志与错误不泄漏令牌。
- **单服务器故障隔离、双阶段刷新与取消语义**（`src/mcp/supervisor.rs`）：`McpManager` 并发初始化全部已配置服务器；单服务器启动或运行期异常恒按故障隔离处理，仅将该服务器转入 `McpServerState::Reconnecting` 并按 2s..=60s 指数退避后台重连，不中断启动或干扰主会话与其他服务器。初始化与 `tools/list_changed` 均走两阶段刷新（先限时拉取全量目录、规范化命名并检验无重复公开名与合法 `object` schema，成功后再原子替换快照与映射索引），失败时保留旧快照。`McpManager::call_tool` 在 `tokio::select!` 中并行等待 `TOOL_CALL_TIMEOUT_SECS` 与回合 `CancellationToken`：回合取消返回 `McpCallError::Cancelled` 且不将服务器标记为不健康，超时或致命传输错误才通过零丢弃通知触发该服务器重连。
- **防碰撞命名、回合内按需加载与三重 ACL**（`src/mcp/naming.rs`、`src/tools/mcp.rs`、`src/tools.rs`、`src/permission.rs`）：`public_tool_name` 将外部工具映射为 `mcp__<server>__<raw_tool>`，遇到非法字符或长度超过 64 字符时规范化截断并追加 `SHA-256(<server>\0<raw_tool>)` 前 12 位小写十六进制哈希，调用上游时严格使用原始 `raw_name`。复用 `TurnToolState`（统一追加表 `LoadedTurnTool`）按需加载机制，仅常驻单一 `McpTools`（`mcp_tools`，`list` / `load` 经 `execute_in_turn` 处理）入口，将回合内加载的 MCP 工具确定性追加在常驻 schema 列表末尾并在回合结束释放。`src/permission.rs` 提供 `is_mcp_tool_allowed`、`has_any_mcp_permission` 与 `is_mcp_server_visible`，支持 `*`、`mcp:<server>:*` 与 `mcp:<server>:<raw_tool>`（拒绝裸写 `"mcp_tools"`），并在 `mcp_tools` 暴露/`list` 目录及服务器状态过滤、`load` 原子校验与 `execute_tool_in_turn` 执行期实施三重 ACL 校验，未加载前直接调用一律拒绝。
- **非文本降级与不可信外部结果隔离**（`src/mcp/content.rs`、`src/tools.rs`）：`image`、`audio`、`resource` 内容块一律降级为简短占位描述，禁止透传 base64 载荷；文本与结构化内容经本地控制字符清洗后由 `McpCallOutput::into_untrusted_envelope` 包装为 `trust: "untrusted_external"` JSON 信封，直接复用 `ToolRegistry` 的 `MAX_TOOL_OUTPUT_CHARS`（20,000 字符）外层保形截断逻辑。

## Alternatives considered

- **启用 `rmcp` 内置 `transport-streamable-http-client-reqwest` 与 `reqwest` 特性**：会同时引入 `reqwest` 0.13 与 `aws-lc-rs`/`cmake`，使 `rustls` 0.23 并存 `ring` 与 `aws-lc-rs` 两个提供者并破坏依赖默认提供者的连接路径（如 Satori `wss://`），且无法直接嵌入逐请求 DNS 钉扎与安全网络校验逻辑。
- **为每种传输方式暴露底层细粒度参数（手动指定传输类型、环境变量映射、超时与自定义 HTTP 请求头）**：显著增加配置项与跨字段非法组合面，静态手写请求头也更容易在配置与日志中泄漏长期凭据；采用单行 POSIX shell 命令、云端域名自动推导服务名、内置默认超时与标准 OAuth 2.0 `client_credentials` 即可覆盖本地与云端接入需求。
- **在无头守护进程中实现交互式浏览器 OAuth 授权码（PKCE）流程**：TeamSpeakClaw 以单二进制或容器无头运行，不具备稳定公网回调域名与交互浏览器会话；无头 `client_credentials` 流程配合 RFC 9728 / RFC 8414 自动发现无需人工介入与额外依赖，且自动处理短期令牌轮换。
- **启动时将全部 MCP 服务器的工具直接全量注册进常驻 `ToolRegistry`**：常驻 schema 体积随外部服务器数量无界膨胀，很快突破 8,000 字符预算并在闲聊回合持续浪费前缀 token，也会在 `tools/list_changed` 刷新时破坏提示词前缀缓存稳定性。
- **手写极简 JSON-RPC 2.0 MCP 客户端**：虽然零新增 crate，但需自行实现并长期维护跨平台子进程组回收、NDJSON 帧解析、请求 ID 关联、协议版本协商、分页 `tools/list`、SSE 事件流解析与 `Mcp-Session-Id` 失效重连，协议漂移与边界缺陷风险明显高于裁剪特性后的 `rmcp`。
- **对所有调用者常驻暴露 `mcp_tools`、仅在执行阶段拦截未授权工具**：会令无 MCP 权限的普通用户在每轮对话平白消耗 812 字符的常驻工具 schema，并向未授权用户暴露外部 MCP 接入面；仅在拥有 `*` 或任一 `mcp:*` 权限时暴露入口可同时守住最小权限与上下文预算。

## Consequences

- 常驻工具 schema 预算保持受控：`mcp_tools` 紧凑 JSON 为 812 字符（低于 1,000 字符单工具上限），全开 11 工具最坏组合（`tsbot_backend`、Exa 搜索、2 个可写 IM 连接器与已配置 MCP 服务器）总 schema 为 7,320 字符（较 10 工具基线 6,507 字符增加 813 字符，低于 8,000 字符硬上限；`Parallel` 变体为 7,064 字符）；`system_prompt()` 维持 952 字符不变；未配置或未授权 MCP 时零额外常驻开销。
- 配置面保持本地 3 字段与云端 3 字段，降低部署配置复杂度；代价是所有服务器共用内置超时（15s 启动 / 30s 调用）与故障隔离策略，且云端鉴权限定为免鉴权或标准 OAuth 2.0 `client_credentials`。
- 模型在单回合内首次使用外部 MCP 工具需多执行一次 `mcp_tools` 的 `list`/`load` 调用，该一次性往返延迟换取常规与闲聊回合的前缀精简与缓存稳定。
- 引入裁剪特性后的 `rmcp` 会增加少量纯 Rust 传递依赖（如 `process-wrap`、`sse-stream`、`serde_path_to_error`、`jiff`），零 `reqwest` 0.13 与零 `aws-lc-rs`/`cmake` 构建依赖；OAuth 2.0 直接复用仓库已有 HTTP/URL/Base64 依赖，不引入额外 crate。
- 关联决策：[tsbot_backend 进阶音乐子工具的回合内按需加载与出站收敛](../../implemented/architecture/2026-12-14-per-turn-on-demand-music-tools.md)、[网页搜索与抓取按 dsh 形态渲染不可信内容](../../implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)、[通用多平台 IM 连接器架构与故障隔离](../../implemented/architecture/2026-12-25-im-connector-architecture.md)。
