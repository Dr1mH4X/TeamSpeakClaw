# MCP 客户端运行时

负责接入外部 MCP（Model Context Protocol）服务器，管理本地 `stdio` 子进程与云端 Streamable HTTP 连接（含无头 OAuth 2.0 `client_credentials` 鉴权）、单服务器故障隔离重连、两阶段工具目录刷新、防碰撞公开工具命名与外部返回内容隔离（入口：`src/mcp.rs`、`src/mcp/`、`src/config/mcp.rs`、`src/tools/mcp.rs`）。

## 职责

- `src/config/mcp.rs` 定义 6 字段 `McpServerConfig`（本地 MCP 使用 `name`、`description`、`command`；云端 MCP 使用 `url`、`client_id`、`client_secret`；配置出现即启用，由 `McpServerConfig::transport` 按 `command` / `url` 互斥推断内部枚举 `McpTransport`）与内置超时常量（`TOOL_CALL_TIMEOUT_SECS` 30s、`STARTUP_TIMEOUT_SECS` 15s）；在 `validate_mcp_servers` 中执行 POSIX shell 命令与前导 `KEY=VAL` 环境变量拆分（`parse_stdio_command`）、云端 URL 规范化（`normalize_mcp_http_url`，无协议前缀自动补全 `https://`）、域名推导服务名（`derive_cloud_server_name` / `McpServerConfig::resolved_name`）、本地与云端共享的全局服务名唯一性校验、OAuth 凭据成对校验及网络 IP 安全策略判定（`is_allowed_mcp_ip`）。
- `src/mcp/oauth.rs` 实现 `OAuthTokenProvider`，在云端 MCP 成对配置 `client_id` 与 `client_secret` 时自动执行无头 OAuth 2.0 `client_credentials` 鉴权：复用同一 `McpDnsResolver`（当 MCP 端点为非 `localhost`/`*.localhost` 域名或公网 IP 时开启公网专用 `is_public_ip` 校验）、禁代理与禁重定向策略，完成 RFC 9728 受保护资源元数据发现、RFC 8414 / OIDC 授权服务器元数据发现、Bearer `token_type` 校验、令牌缓存、过期前主动刷新以及失败不污染状态的 401 原子刷新，并将动态获取的 `access_token` 注册到 `SecretRedactor`。
- `src/mcp/http_transport.rs` 基于 `rmcp`（仅启用 `client`、`transport-child-process`、`transport-streamable-http-client`）并以仓库既有的 `reqwest` 0.12 实现 `McpHttpClient`（`StreamableHttpClient`）、`McpDnsResolver`（`reqwest::dns::Resolve`）与 `McpSseRetryPolicy`（`SseRetryPolicy`），提供逐请求 DNS 校验与连接地址钉扎、无条件拦截全部 `3xx` 重定向（保留适用非 2xx JSON-RPC 错误解析与 `delete_session` 404/405 幂等）、`WORKER_RESERVED_HEADERS`（含 `authorization`）保留头拦截、OAuth Bearer 注入、401 `WWW-Authenticate` 触发的令牌刷新与单次重试，以及超限 SSE 事件立即终止重连与有界重试策略。
- `src/mcp/supervisor.rs`（经 `src/mcp.rs` 导出）提供 `McpManager` 监管全部已配置 MCP 服务器：负责 `stdio` 子进程派生与进程树清理、`streamable-http` 会话建立与清理、常驻故障隔离的后台指数退避重连、两阶段 Fetch -> Swap 工具目录刷新（响应 `tools/list_changed`）、在 `McpServerStatus` 中暴露服务器摘要 `description`，以及受内置超时与回合取消约束的工具执行。
- `src/mcp/naming.rs`（`public_tool_name`）、`src/mcp/redact.rs`（`SecretRedactor`）与 `src/mcp/content.rs`（`McpCallOutput::into_untrusted_envelope`）分别保证公开工具名合法无碰撞、静态凭据与运行期动态令牌全链路脱敏以及外部结果以不可信数据信封交付模型。

## 关键路径与序列

1. 进程启动时 `McpManager::start` 按内置 `STARTUP_TIMEOUT_SECS`（15s）并发初始化全部已配置服务器：本地 `stdio` 经 `parse_stdio_command` 拆分前导 `KEY=VAL` 环境变量、可执行程序与参数后由 `TokioChildProcess` 派生子进程，并将 `stderr` 接入异步排水任务（脱敏截断写入 `tracing::debug`）；云端 `streamable-http` 经 `normalize_mcp_http_url` 规范化端点并挂载 `McpHttpClient`（成对配置 `client_id` / `client_secret` 时附加 `OAuthTokenProvider`）完成初始化握手。启动失败恒采用故障隔离策略，不中断进程启动：记录脱敏告警、将该服务器标记为 `Reconnecting` 并派生后台指数退避重连任务（2s 起步至 60s 封顶，响应停机取消）。
2. 云端 MCP 启用 OAuth 2.0 时，`McpHttpClient` 在发起 POST/SSE/DELETE 请求前向 `OAuthTokenProvider` 获取缓存的 `Authorization: Bearer <token>`（首次或临近过期时按 RFC 9728 -> RFC 8414 / OIDC 发现 `token_endpoint` 并以 `grant_type=client_credentials` 换取令牌）；若服务端返回 HTTP 401，解析 `WWW-Authenticate` 中的 `resource_metadata` 与 `scope` 强制刷新令牌并仅重试一次，刷新或重试仍失败则返回脱敏错误。
3. 会话建立或收到 `tools/list_changed` 通知时触发两阶段目录刷新：阶段一限时拉取全量工具列表，逐项经 `public_tool_name` 映射为 `mcp__<server>__<raw_tool>`、校验服务器内无重复公开名并规范化 `input_schema` 为 `object`；阶段二仅在阶段一全部成功时原子替换该服务器工具快照与 `public_name -> (server_name, raw_name)` 索引，任一步失败均保留旧快照不变。
4. 回合内调用已加载 MCP 工具时，`McpManager::call_tool` 将公开名还原为原始 `raw_name` 发起上游调用，并在 `tokio::select!` 中并行等待内置 `TOOL_CALL_TIMEOUT_SECS`（30s）与回合 `CancellationToken`：回合取消直接返回 `McpCallError::Cancelled` 而不将该服务器判为不健康；超时或致命传输错误通过零丢弃通知关闭旧会话并触发该服务器后台重连，同时返回脱敏错误；调用成功则将非文本块降级为占位描述并包装为 `untrusted_external` JSON 信封，由 `ToolRegistry::execute_tool_in_turn` 按 `MAX_TOOL_OUTPUT_CHARS` 实施外层保形截断。
5. 进程停机时 `McpManager::shutdown` 取消内部令牌并限时等待全部监管任务调用 `RunningService` 优雅关闭路径，释放 `stdio` 子进程树并终止 HTTP 会话，防止遗留孤儿进程。

## 不变量

- `rmcp` 禁用默认特性与内置 `reqwest` 特性，`streamable-http` 传输与 OAuth 发现/令牌请求始终复用仓库 `reqwest` 0.12（`rustls` + `ring`），不引入 `reqwest` 0.13 或 `aws-lc-rs`。
- `[[mcp_servers]]` 严格区分本地（`name`、`description`、`command`）与云端（`url`、`client_id`、`client_secret`）两类互斥配置，配置出现即启用；云端服务名由规范化 URL 的主机名确定性推导（小写化、非法字符转 `_`、超 32 字符截取前缀加 8 位 SHA-256 哈希），并与本地 `name` 共享全局唯一命名空间。
- `streamable-http` 传输与 `OAuthTokenProvider` 共用 fail-closed DNS 钉扎策略：禁用代理与自动重定向（`POST`/`GET`/`DELETE` 均无条件拒绝全部 `3xx` 响应，`POST` 仅在非 `3xx` 的适用 `application/json` 响应上保留 JSON-RPC 错误解析，`DELETE` 接受 `404`/`405` 幂等返回），每次请求解析全部 DNS 地址并要求全部通过 `is_allowed_mcp_ip` 校验且钉扎到已校验 IP；放行公网、回环（`127.0.0.0/8`、`::1`）与私网（RFC1918、IPv6 ULA `fc00::/7`），无条件拒绝未指定地址（`0.0.0.0`、`::`）、链路本地地址（`169.254.0.0/16`、`fe80::/10`，含云元数据 `169.254.169.254`）、组播、广播与保留地址；当云端 MCP 端点为 `https` 时，OAuth 发现与 `token_endpoint` 同样强制要求 `https` 且禁止 URL 内嵌凭据；当云端 MCP 端点为公网 IP 或非 `localhost`/`*.localhost` 域名时，OAuth 发现与令牌端点进一步强制仅允许公网 IP（`is_public_ip` 静态校验与 `public_only` DNS 钉扎），仅当 MCP 端点本身为回环/私网 IP 字面量或 `localhost`/`*.localhost` 时才允许私网/回环 OAuth 端点。OAuth 401 刷新仅在发现与换票均成功且 `token_type` 缺省或为 `Bearer` 后才原子提交 `discovered`、`learned_scope` 与 `cached_token`。
- `stdio` 子进程 `stderr` 必须重定向到独立异步有界管道（单行原始字节在 `STDERR_LINE_MAX_BYTES = 16 KiB` 截断丢弃至换行后再按 512 字符执行 `redact_and_bound` 写入调试日志），不得直写父进程终端破坏交互 UI；子进程退出与进程停机路径必须启用跨平台进程树清理。
- 公开工具名恒满足 `^[A-Za-z0-9_-]{1,64}$`：以 `mcp__<server>__<raw_tool>` 构造，出现非法字符、总长超过 64 字符或存在 `__` / 边界 `_` 分隔歧义时规范化截断并追加 `SHA-256(<server>\0<raw_tool>)` 前 12 位小写十六进制哈希防碰撞；同服务器内出现公开名冲突时整批拒绝目录替换；调用上游协议时恒传递原始 `raw_name`。
- 非文本内容块（`image`、`audio`、`resource`）一律降级为简短占位文本（`resource_link` 渲染为清洗后的名称与 URI），严禁将 base64 或原始二进制载荷透传给模型；文本与结构化内容经本地控制字符清洗后统一包装为 `trust: "untrusted_external"` JSON 信封；本地敏感环境变量值、云端 `client_secret` 与动态获取的 OAuth `access_token`（`SecretRedactor` 按完整令牌组原子 FIFO 保留 64 枚动态令牌）均在按输出上限截断前按最长优先替换为 `[REDACTED]`（覆盖成功与错误工具输出、日志、已入缓冲的 `stderr`、`WWW-Authenticate`、`Content-Type` 与错误文本）；`WORKER_RESERVED_HEADERS` 拦截 `authorization` 等保留头且 Bearer 认证头总在自定义头之后写入。
- 单个 MCP 服务器的启动失败、运行期断连、OAuth 刷新失败、目录刷新失败或调用超时严格隔离于该服务器实例，绝不中断 TeamSpeak 主会话、IM 连接器或其他 MCP 服务器；回合取消（如语音插话）绝不将服务器标记为不健康或触发重连。

## 相关决策

- [外部 MCP 客户端接入与回合内按需工具加载](../../.agents/notes/implemented/feature/2026-12-26-mcp-client-on-demand-tools.md)
- [tsbot_backend 进阶音乐子工具的回合内按需加载与出站收敛](../../.agents/notes/implemented/architecture/2026-12-14-per-turn-on-demand-music-tools.md)
- [网页搜索与抓取按 dsh 形态渲染不可信内容](../../.agents/notes/implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)
