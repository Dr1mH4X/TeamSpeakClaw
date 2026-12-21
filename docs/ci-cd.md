# CI/CD

所有 GitHub Actions 定义位于 `.github/workflows/`，具体步骤与矩阵参数以 YAML 为准。

| Workflow | 触发条件 | 核心职责 |
|---|---|---|
| `ci.yml` | push/PR 到 `main`/`master`、手动 | 始终运行 `quality`（`fmt`、全量单测与 `repo_rules`、`clippy -D warnings`）；仅在二进制构建输入变更或手动触发时调用 `reusable-build.yml` 构建三平台产物 |
| `release.yml` | 推送 `v*` tag | 运行 `quality`，构建 Windows/Linux/macOS 归档与 GHCR 镜像，校验并以 `docs/release/<tag>.md` 创建 GitHub Release（`-beta` 标为预发布） |
| `deploy-website.yml` | `website/**` 变更或手动 | `bun install --frozen-lockfile` 与 `bun --bun run build`，在 `main` 分支部署 GitHub Pages |
| `docker-sha.yml` / `cleanup-untagged.yml` | 手动 | 按当前 commit 推送 SHA 镜像 / 清理 GHCR 未打标镜像版本 |
| `reusable-{meta,build,docker}.yml` | `workflow_call` | 版本号推导（tag 去 `v` 或 `0.0.0-dev.<sha>`）、三平台打包（改写发版 `Cargo.toml` 版本）、GHCR 镜像推送 |

## 制品边界

- 三平台发行包只包含 `teamspeakclaw` 二进制、`examples/config/{settings,acl}.toml` 与 `models/` 下载清单脚本（`README.md`、`fetch-models.sh`、`fetch-models.ps1`）。
- 发行包与 GHCR 镜像均不包含任何 `.onnx` 唤醒模型或本地 STT 模型；使用者按 [models/README.md](../models/README.md) 自行下载并在宿主目录或 `./models:/app/models` 挂载提供。
