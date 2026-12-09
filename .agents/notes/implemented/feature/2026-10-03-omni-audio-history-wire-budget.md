# Agent Note: omni 音频历史的 wire 体积预算与会话自愈

Status: implemented

## Problem

`omni_model` 开启时，每条语音最长可达 13.2 秒（12s 语音 + 1.2s VAD 静音尾，16kHz 单声道 16-bit WAV 约 422 KiB，base64 与 JSON 封装后约 550 KiB）。仅靠单会话 50 MiB 存储上限与轮数上限存在三处故障：

1. **网关默认体积拒绝**：示例 `max_context_turns = 3` 下稳态 4 段音频约 2.15 MiB，第二轮即超过常见反向代理默认 `1m` 请求体上限。
2. **内存放大**：单会话 50 MiB × 1000 会话最坏占 50 GiB，且请求序列化瞬时约有 5.3 倍缓冲开销。
3. **413 永久锁死**：历史只在回合成功后追加；一旦网关返回 413，回合报错不落库、历史不变，同一 UID 后续所有语音和文字消息都会重复拼出超限请求而永久报错，直到进程重启。

## Decision

采用「存储预算 + wire 装配视图预算 + 拒绝后单次收缩自愈」分层机制：

- **两层预算分离**（`src/llm/context.rs`、`src/llm/provider.rs`）：存储层限制单会话 `MAX_AUDIO_HISTORY_BYTES = 8 MiB`、全局合计 `MAX_AUDIO_HISTORY_BYTES_TOTAL = 256 MiB`；请求装配层 `history_for_wire` 按精确的 base64 + JSON 开销（由单测对 `serde_json::to_vec` 逐字节校验）将历史裁剪进 `MAX_WIRE_AUDIO_BYTES = 2 MiB`（不篡改底层存储，且最新一轮音频永不丢弃）；发送前另设 `MAX_REQUEST_BODY_BYTES = 64 MiB` 总请求体护栏。
- **可收缩失败自愈**（`src/router/turn.rs`）：尚未执行过工具的体积或上下文窗口拒绝（见 [模型调用失败按分类路由](../../implemented/architecture/2026-10-15-llm-failure-taxonomy.md)）触发 `shrink_for_rejection_retry` 删除最早可删可见音频轮及整个不可见前缀后重试 1 次；取消还原规则见 [体积重试的安全收缩与取消还原](../../implemented/bug-fix/2026-10-15-payload-retry-recovery.md)。

## Alternatives considered

- **直接把存储上限压低到 2 MiB 替代装配裁剪**：会过早永久销毁历史，而许多网关能承受更大体积或用户后续切换纯文本对话。
- **暴露 wire 字节上限为用户配置项**：用户难以换算 WAV → base64 → JSON 膨胀率，2 MiB 默认值配合 413 自动收缩即可自适应 1 MiB 窄网关而无需手调配置。
- **不区分工具是否已执行，一律整回合收缩重放**：会导致已成功的 `send_message` / `kick_client` 等副作用被重复执行。

## Consequences

默认 2 MiB wire 预算可容纳约 3 个完整音频段；遇到 1 MiB 窄网关时首轮 413 自动收缩为仅当前轮音频并在一次重试内自愈，同一会话不会再因历史音频体积锁死。
