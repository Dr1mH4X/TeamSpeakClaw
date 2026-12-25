# Agent Note: 网页表格转换与连接状态修复

Status: implemented

## Problem

`web_fetch` 的 HTML 表格转换若使用后代选择器收集 `tr`/`td` 并在单元格内重置递归深度，会让多层嵌套表格发生指数级重复输出并绕过 `MAX_DEPTH` 限制；同时仅在 `<table>` 根节点检查隐藏属性会漏掉带 `hidden`、`aria-hidden`、`display:none` 或 `visibility:hidden` 的行组与单元格，将页面隐藏诱导文本带入模型上下文。此外，终端状态栏曾把「管理态 headless 运行时创建成功」直接当作语音已连接，导致语音未开启或后台组件未齐备时误报已连接。

## Decision

- **直接父子表格遍历与 CSS 词法级隐藏过滤**（`src/tools/web_fetch/html.rs`）：`render_table` 仅遍历直接子级行组、行与单元格，逐节点执行 `should_skip` 并跨层传递共享递归深度；嵌套在单元格内的子表格展平为纯文本并转义 `|`。`style_declares_hidden` 按 CSS 词法忽略引号、转义、括号与注释内的分号，依 `!important` 与后写优先判定最终生效的 `display` / `visibility`。
- **真实就绪态驱动状态栏**（`src/adapter.rs`、`src/adapter/lifecycle.rs`）：语音状态仅在 `BridgeReadiness` 的 Service、Stream、Actor 三者全 Up 时显示 Connected（配合 `has_been_ready` 闩区分启动中 Connecting 与断流后 Down，锁内串行发布防乱序覆盖）；外部 IM 连接器状态经 `observe_im_connectors` 实时汇总展示（见 [通用多平台 IM 连接器架构与故障隔离](../../implemented/architecture/2026-12-25-im-connector-architecture.md)）。相关外部内容隔离见 [网页搜索与抓取按 dsh 形态渲染不可信内容](../../implemented/feature/2026-10-18-web-fetch-and-untrusted-web-results.md)。

## Alternatives considered

- **保留后代选择器并加节点访问计数**：仍需做无谓子树扫描，且结构归属不如直接父子遍历清晰。
- **一律丢弃 HTML 表格或引入重型第三方转换库**：前者丢失常见网页表格信息，后者增加依赖面并改变既有 Markdown 方言。
- **仅在状态栏外层补一个 `voice_features_enabled` 判断**：只能修掉全关时的静态误报，无法反映运行期 gRPC 流断开重连的真实状态。

## Consequences

嵌套表格在线性工作量与共享深度上限内输出单份展平文本，隐藏结构节点被严格剥离；终端状态栏如实反映语音桥三组件聚合就绪度与外部 IM 连接器聚合状态。
