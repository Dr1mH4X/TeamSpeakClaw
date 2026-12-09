# Agent Note: 模型调用失败按分类路由

Status: implemented

## Problem

模型请求失败可能源于可自愈的体积/上下文超限（会话内仍有可裁剪的旧音频轮）、模型正常返回 `stop` 却无任何文本或工具输出，或真实的网关/鉴权错误。若全部以无结构的 `anyhow::Error` 字符串抛给回合层，要么无法安全触发收缩自愈，要么在回合层靠脆弱的字符串匹配判断恢复策略，且空输出会被用户误认为机器人掉线不理人。

## Decision

在 `src/llm/provider.rs` 定义闭集枚举 `LlmFailure`（`PayloadTooLarge`、`ContextWindowExceeded`、`EmptyResponse`）：

- **归类在 provider，恢复在 `router/turn.rs`**：发送前超 `MAX_REQUEST_BODY_BYTES`、HTTP 413、以及带明确体积或上下文窗口越界特征的 HTTP 400 在 provider 侧一次性归类；回合骨架仅通过 `classified_failure` 与 `LlmFailure::is_shrinkable` 做穷举匹配，不解析错误文本。
- **空完成显式报错**：流结束时既无可见文本也无工具调用则产出 `EmptyResponse`，与不可收缩失败一样向用户发送明确提示且不落库，不触发音频历史收缩。
- **响应体隔离**：HTTP 400 最多读取有界字节用于本地分类，原始网关响应体绝不拼入日志或发给用户的错误消息，防止泄漏上游回显的凭据。

## Alternatives considered

- **在 `router/turn.rs` 直接匹配 `anyhow` 错误字符串**：provider 与路由层产生隐式文案耦合，改动报错措辞即静默破坏自愈。
- **把所有 HTTP 400 一律当成可收缩错误重试**：参数格式错误或模型名错误也会白白删掉用户历史并重复发请求。
- **把 `EmptyResponse` 当作可收缩错误或静默忽略**：空输出通常由内容过滤或推理预算耗尽引起，删历史重发治标不治本，静默忽略则让用户无从知晓请求已失败。

## Consequences

新增失败类别时编译器强制要求回合层同步补齐分支；用户在网关拒绝或空输出时能收到清晰且不含敏感响应体的原因说明。收缩还原细节见 [体积重试的安全收缩与取消还原](../../implemented/bug-fix/2026-10-15-payload-retry-recovery.md)。
