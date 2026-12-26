# 配置加载与日志

负责从可执行文件同级目录加载并校验 `config/settings.toml` 与可选的 `config/acl.toml`，以及初始化进程级 `tracing` 与按日轮转文件日志（入口：`src/config.rs`、`src/config/`、`src/log.rs`）。

## 职责

- `AppConfig::load_all()` 加载 `config/settings.toml` 与可选的 `config/acl.toml`（`AclConfig::load_optional`），并在 `AppConfig::validate_with_acl()` 中执行跨文件与跨字段合法性校验（如唤醒门启用时必须有 STT 或 `omni_model` 输入源、`tsbot_backend` 必须提供 `base_url`、`[[im_connectors]]` 凭据、白名单与 `trusted_role` 角色引用约束、`[[mcp_servers]]` 经 `validate_mcp_servers` 校验本地与云端字段互斥、shell 命令行拆分、云端域名服务名推导与全局唯一性、OAuth 凭据成对配置及安全网络 IP 策略）。
- `src/config/acl.rs` 以 `[default]`、`[admin]`、`[[roles]]` 三段强类型结构（全结构体启用 `deny_unknown_fields`）解析权限策略：`acl.toml` 缺失（`NotFound`）时回退至内置安全默认策略（常规工具默认开放、`[admin].server_groups = ["Server Admin"]`、默认不授予任何 MCP 权限）并记录 `info` 摘要；文件存在时在启动期静态校验全部工具名、MCP 授权模式、角色名格式与保留名（`admin`/`default`）以及组匹配器（正整数 ID、组名与仅限 `channel_groups` 的 `@default_channel_admin` 别名），遇到语法错误、未知字段或历史配置格式时立即报错并给出迁移提示。
- `log::init_tracing()` 统一装配控制台与文件双 sink，叠加 HTTP/ONNX/DNS 第三方噪声抑制，并按 `max_log_days` 定期清理旧日志；交互终端 rich 模式下抑制控制台日志刷屏，仅向 `ui.rs` 汇总告警与错误计数。

## 关键路径与序列

`main.rs` 解析 CLI 参数并初始化 `Ui` 后立即调用 `AppConfig::load_all()`：`settings.toml` 缺失或非法、`acl.toml` 存在但校验失败或含未知/历史字段、或任一 `[[im_connectors]].trusted_role` 既非 `"admin"` 也未定义于 `[[roles]].name` 时直接终止启动；`acl.toml` 缺失时使用内置默认策略继续启动。随后一次性安装全局 `tracing` 订阅者、记录默认 ACL 策略摘要，并提示 `omni_model` 与 `stt.enabled` 同时开启的忽略关系。

## 不变量

- 配置、模型与日志目录均相对 `exe_dir()` 解析，不依赖启动时的当前工作目录（`std::env::current_dir` 由 Clippy 禁用）。
- `settings.toml` 缺失或非法时启动期立即报错退出；`acl.toml` 仅在明确不存在（`ErrorKind::NotFound`）时采用内置安全默认策略，文件存在但不可读、语法错误、含未知或历史字段、或静态工具名/别名/角色引用校验失败时必须 fail-fast 退出，禁止静默回退默认值。
- API key、访问令牌、MCP OAuth `client_secret` / 动态 `access_token` 与命令行敏感环境变量等凭据字段禁入日志输出。
- 第三方噪声抑制级别跟随各 sink 的有效全局级别收紧（`RUST_LOG=""` 等价全局 `off` 时一并静默），不压制真实的第三方 `warn`/`error`（除非全局级别更严）。

## 相关决策

- [提示词改为代码内有序段落装配](../../.agents/notes/implemented/architecture/2026-10-12-code-owned-prompt-composition.md)
- [外部 MCP 客户端接入与回合内按需工具加载](../../.agents/notes/implemented/feature/2026-12-26-mcp-client-on-demand-tools.md)
