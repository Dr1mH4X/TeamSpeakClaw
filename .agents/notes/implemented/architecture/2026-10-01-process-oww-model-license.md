# Agent Note: OpenWakeWord 前端模型退出仓库与发行归档

Status: implemented

## Problem

唤醒门依赖的 `melspectrogram.onnx` 与 `embedding_model.onnx` 来自 openWakeWord 预训练模型，采用 CC BY-NC-SA 4.0 许可（含非商业性与相同方式共享限制），与本项目 AGPL-3.0 第 10 条「禁止附加额外权利限制」互斥。随仓库或 Release 归档分发这两个文件会制造许可证冲突。

## Decision

仓库 `models/` 与 Release 归档（`reusable-build.yml`）不再包含任何 `.onnx` 文件，`.gitignore` 忽略 `/models/*.onnx`。`models/` 仅保留 `README.md`（记录上游来源 URL、SHA-256 与 CC BY-NC-SA 4.0 独立许可说明）及跨平台校验下载脚本 `fetch-models.sh`、`fetch-models.ps1`；模型缺失时的启动报错直接指引查阅 `models/README.md`。

## Alternatives considered

- **继续随归档分发并仅补许可证声明**：不能解除 AGPL-3.0 与 CC BY-NC-SA 4.0 在同一发行物上的条款冲突。
- **挂为 GitHub Release 独立附件**：仍属项目官方分发物，非商业性限制依旧随发布传递。
- **只留文档不提供下载脚本**：两个前端文件名在代码内固定且需校验 SHA-256，保留轻量脚本能消除拼写错误与截断下载排障成本。
- **程序启动时自动联网拉取**：给启动路径引入网络/代理故障面，且与 Docker `:ro` 只读挂载 `./models:/app/models` 冲突。

## Consequences

启用语音唤醒的使用者需在部署时运行一次下载脚本（与自备唤醒词分类器同一步骤）；仓库源码与发行归档保持纯净的 AGPL-3.0 授权边界。
