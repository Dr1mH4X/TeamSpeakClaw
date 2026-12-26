# 配置加载与日志

负责从可执行文件同级目录加载并校验 `config/settings.toml` 与 `config/acl.toml`，以及初始化进程级 `tracing` 与按日轮转文件日志（入口：`src/config.rs`、`src/config/`、`src/log.rs`）。

## 职责

- `AppConfig::load_all()` 解析并做跨字段合法性校验（如唤醒门启用时必须有 STT 或 `omni_model` 输入源、`tsbot_backend` 必须提供 `base_url`、`[[im_connectors]]` 凭据与白名单约束、`[[mcp_servers]]` 经 `validate_mcp_servers` 校验本地与云端字段互斥、shell 命令行拆分、云端域名服务名推导与全局唯一性、OAuth 凭据成对配置及安全网络 IP 策略）。
- `log::init_tracing()` 统一装配控制台与文件双 sink，叠加 HTTP/ONNX/DNS 第三方噪声抑制，并按 `max_log_days` 定期清理旧日志；交互终端 rich 模式下抑制控制台日志刷屏，仅向 `ui.rs` 汇总告警与错误计数。

## 关键路径与序列

`main.rs` 解析 CLI 参数并初始化 `Ui` 后立即调用 `AppConfig::load_all()`，任一文件缺失或校验失败直接终止启动；随后一次性安装全局 `tracing` 订阅者并提示 `omni_model` 与 `stt.enabled` 同时开启的忽略关系。

## 不变量

- 配置、模型与日志目录均相对 `exe_dir()` 解析，不依赖启动时的当前工作目录（`std::env::current_dir` 由 Clippy 禁用）。
- 配置缺失或非法时启动期立即报错退出，不在运行期静默回退默认值。
- API key、访问令牌、MCP OAuth `client_secret` / 动态 `access_token` 与命令行敏感环境变量等凭据字段禁入日志输出。
- 第三方噪声抑制级别跟随各 sink 的有效全局级别收紧（`RUST_LOG=""` 等价全局 `off` 时一并静默），不压制真实的第三方 `warn`/`error`（除非全局级别更严）。

## 相关决策

- [提示词改为代码内有序段落装配](../../.agents/notes/implemented/architecture/2026-10-12-code-owned-prompt-composition.md)
- [外部 MCP 客户端接入与回合内按需工具加载](../../.agents/notes/implemented/feature/2026-12-26-mcp-client-on-demand-tools.md)
