# anymux

本地万能协议转接头 —— **任何工具 × 任何模型**。

工具发的协议（Anthropic Messages / OpenAI Chat Completions / OpenAI Responses）和模型原生支持的协议不一致时，anymux 在本地自动转换（能原生透传就原样透传），并按模型能力档案修正思考等级、上下文、多模态、结构化输出等配置。纯 Rust 单二进制，前端内嵌，无 Node 运行时依赖。

## 构建

```bash
cd ui && npm install && npm run build   # 仅构建期需要 Node
cd .. && cargo build --release          # 产物 target/release/anymux(.exe)
```

Windows 上如果用 git-bash 触发 cargo，项目内 `.cargo/config.toml` 已关闭 http 代理；需要 `cargo build --offline` 首次拉完依赖后可用。

## 快速开始

一条命令启动并在浏览器打开控制台（和 `dsh web` 一样的体验）：

```bash
npm install -g anymux  # 安装 npm 启动器（首次会从 GitHub Releases 下载原生二进制）
anymux                 # 后台启动网关，自动打开 http://127.0.0.1:3500/ui；已在运行则直接打开
```

也可以直接使用下载/编译的 `anymux` 可执行文件：

```bash
anymux                # 同上：后台启动 + 自动打开浏览器
anymux start          # 前台启动（Ctrl+C 停止），同样自动打开浏览器
anymux start --detach # 后台启动
anymux start --no-open # 不打开浏览器（SSH 会话下也会自动跳过）
anymux stop
anymux status
```

npm 包在 `npm/` 目录：`package.json` 的 `postinstall` 按平台从 GitHub Releases 下载
`anymux` 二进制到 `vendor/`，`bin/anymux.js` 只是把参数原样转交给它。推 `v*` tag 时
release 工作流会在设置了 `NPM_TOKEN` 的情况下自动发布。

也可以在控制台里完成：添加上游 → 自动探测 → 接入工具。数据目录默认 `%APPDATA%/anymux`（Linux/macOS 为 `~/.config/anymux`），可用 `--home <dir>` 或环境变量 `ANYMUX_HOME` 指定。

## 命令

| 命令 | 说明 |
|---|---|
| `anymux`（无参数） | 后台启动网关并打开浏览器控制台（等价于 `start --detach`） |
| `anymux start [--detach] [--no-open]` | 启动网关与 Web 控制台；`--detach` 后台运行并等待就绪后打开浏览器 |
| `anymux stop` | 停止后台实例 |
| `anymux status` | 查看运行状态与端点 |
| `anymux probe [--provider a,b] [--force] [--effort] [--caps]` | 探测上游 `/v1/models`，并发测试每个模型的三种协议；`--effort` 实测思考等级，`--caps` 实测视觉/结构化输出 |
| `anymux models` | 列出路由模型、原生协议与能力档案 |
| `anymux connect claude [--print]` | 生成并写入 Claude Code 配置（`--print` 只打印） |
| `anymux connect codex\|cursor\|anthropic [--print]` | 输出对应工具配置片段 |
| `anymux doctor` | 环境诊断 |
| `anymux autostart enable\|disable\|status` | 登录自启（Windows 计划任务 / macOS LaunchAgent / systemd user） |

## 端点

- Anthropic 客户端：`http://127.0.0.1:3500`（`/v1/messages`、`/v1/messages/count_tokens`）
- OpenAI 客户端：`http://127.0.0.1:3500/v1`（`/v1/chat/completions`、`/v1/responses`、`/v1/models`）
- 认证：`Authorization: Bearer <token>` 或 `x-api-key: <token>`；token 在数据目录 `config.toml` 的 `server.token`
- 控制台：`http://127.0.0.1:3500/ui`（仅回环可访问）

模型命名：`<前缀><协议后缀>/<上游模型>`，后缀 `a` = Anthropic、`c` = Chat、`r` = Responses。也接受 `<前缀>/<模型>` 或裸模型名（自动按探测到的最佳协议路由）。

## 请求链路

```
客户端 → /v1/messages | /v1/chat/completions | /v1/responses
  → 鉴权 & 模型解析
  → 原生协议一致：透传（只替换上游 URL/key/model）
  → 不一致：解析为 IR → 能力规范化（补默认 effort / clamp / 多模态检查 / json_schema 降级）
           → 目标协议序列化 → SSE 流式翻译
  → 旁路观测：TTFT、tokens/s、usage、思考等级、降级告警 → SQLite
  → 上游 4xx：被动学习（如 vision=false）并翻译报错（上下文超限给出可读提示）
```

## 控制台

- **总览**：状态、端点复制、快速探测、最近请求、协议矩阵速览
- **模型矩阵**：按上游分组，逐模型显示三种协议的原生/转换徽章、上下文、思考等级、能力 chips；点击打开能力档案抽屉（字段级来源/置信度、真实请求实测、手动覆盖、被动学习记录）
- **上游**：模板化添加/编辑/删除/重探
- **请求观测**：KPI、按模型统计、实时请求流、请求详情（协议路径、思考等级改写、告警、错误翻译）
- **调试台**：选模型 + 模拟入站协议 + 思考等级，走真实代理链路并展示实际路由
- **接入工具**：Claude Code 一键写入（自动备份原 settings.json）、Codex/Cursor/通用片段复制
- **诊断**：配置、token、上游密钥、探测、数据库、监听检查

## 配置

`<home>/config.toml` 由控制台维护，也可手改：

```toml
[server]
host = "127.0.0.1"
port = 3500
token = "amx_..."

[[providers]]
id = "mygateway"
name = "My Gateway"
base_url = "http://192.168.1.10:3000"
prefix = "mg"
api_key = "sk-... 或 env:MY_KEY"
auth = "auto"            # auto 同时发送 x-api-key 与 Bearer；也可落为 bearer / x-api-key
models = []              # 空 = 探测时从上游 /v1/models 拉取
protocol_order = []      # 可选探测偏好顺序
enabled = true
```

## 已验证矩阵（真实上游 + 模拟上游）

| 入站 → 出站 | 实测对象 | 结果 |
|---|---|---|
| Anthropic → Anthropic（透传） | 190 / deepseek-v4.1-flash-1214 | ✅ 流式 + thinking + usage |
| Anthropic → OpenAI Chat（转换） | commandcode / deepseek-v4.1-flash-fast | ✅ 流式 + effort 自动注入 |
| Anthropic → OpenAI Responses（转换） | 190 / glm-5.3 | ✅ 流式 + effort 自动注入 |
| OpenAI Responses → OpenAI Responses（透传） | 190 / glm-5.3 | ✅ 流式 + usage 捕获 |
| OpenAI Responses → Anthropic（转换） | 190 / MiniMax-M2.5 | ✅ 流式 + reasoning 事件 |
| OpenAI Chat → Anthropic（转换） | 190 / deepseek-v4.1-flash-1214 | ✅ 非流式 + usage |
| OpenAI Chat → OpenAI Responses（转换） | 190 / glm-5.3 | ✅ 流式 + 非流式 + effort 自动注入 |
| 3×3 全组合 / 工具调用 / 图片 | `tests/mock_upstream.mjs` | ✅ 单测 + 集成手动验证 |
| 能力规范化 | 单测 | ✅ effort 注入/clamp/剥离、vision 422、json_schema 降级 |

> 说明：Responses 入站 → Chat 出站（转换）目前也在真实上游上验证了（Responses 协议测试时 190 的 Chat 端点不可用）；若后续上游同时支持两种协议，可复用现有 `probe_model_full` 矩阵。

## 测试

```bash
cargo test --offline                          # 核心转换/规范化/SSE 单测
node tests/mock_upstream.mjs 4010             # 协议受限的模拟上游
```

## 发布

- CI（`.github/workflows/ci.yml`）：Windows / Linux / macOS 三平台执行前端构建、`cargo fmt --check`、`clippy -D warnings`、测试、release 构建
- 发布（`.github/workflows/release.yml`）：推送 `v*` tag 后自动构建三平台二进制（`x86_64-unknown-linux-gnu`、`aarch64-apple-darwin`、`x86_64-pc-windows-msvc`），打包为 `tar.gz` / `zip` 并上传到 GitHub Release
- 本机快速打包：`pwsh -NoProfile -File scripts/release.ps1`（产物在 `dist/`）

## 许可

MIT OR Apache-2.0
