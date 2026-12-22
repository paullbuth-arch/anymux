# Changelog

## Unreleased

### 跨协议翻译补损（thinking 签名回填 + cache_control 注入）

- 新增 `replay` 模块：从 Anthropic 上游响应（流式与非流式）捕获带签名的 `thinking` 块，按工具调用 id / 可见文本建立索引；当 OpenAI Chat / Responses 客户端在下一轮回传历史时，自动把签名 thinking 块原样回填到发往 Anthropic 上游的消息中，不再降级成普通文本
- 翻译到 Anthropic 上游时自动注入 `cache_control: {type: ephemeral}` 断点（system、最后一个 tool、最后一条消息），请求日志记录注入数量；`routing.auto_cache_control = false` 可关闭
- 请求日志新增两条告警类型：`replayed signed thinking history for N assistant message(s)` 与 `injected N cache_control breakpoint(s)`
- `StreamEvent` 新增 `SignatureDelta`，Anthropic SSE 解析/输出支持 `signature_delta`

### 控制台精简

- 页面减到四个：总览、上游、模型、接入；移除请求观测、调试台、诊断、命令面板、侧栏折叠与主题切换，保持同一套 T3 Code 视觉令牌
- 上游弹窗精简：基础字段 + 高级选项折叠；模型页抽屉保留探测结果、能力档案与手动覆盖

### 一条命令启动（对齐 DSH 的 `dsh web` 体验）

- 无参数 `anymux` 等价于 `start --detach`：后台启动网关，等待 `/health` 就绪后自动用系统默认浏览器打开控制台并返回 shell；已在运行时不会重复启动，直接打开现有控制台
- `--detach` 现在等健康检查通过再报告成功（12s 超时），失败时打印日志路径
- 浏览器打开改用无窗口的 `cmd /C start`（Windows 加 `CREATE_NO_WINDOW`），并等待启动器完成握手；SSH 会话（`SSH_CONNECTION` / `SSH_TTY`）下自动跳过打开并改用打印 URL 提示，`--no-open` 仍可手动关闭
- 新增 `npm/` 启动器包（`npm install -g anymux` → `anymux`）：`postinstall` 按平台从 GitHub Releases 下载原生二进制，`bin/anymux.js` 透传参数；release 工作流在配置 `NPM_TOKEN` 时自动发布 npm

### 控制台视觉与交互（借鉴 T3 Code）

- 主题令牌重做：zinc 中性色 + 蓝强调色，自动跟随系统深浅色，并在顶栏提供「主题：跟随系统 / 浅色 / 深色」切换（持久化到 `localStorage`）
- 字体与图标：Inter Variable 本地打包，侧边栏与操作按钮统一使用 lucide 图标
- 轻量动效与玻璃质感：页面进入、抽屉/弹窗/命令面板淡入、按钮按压缩放、抽屉与弹窗使用 backdrop blur 玻璃层；支持 `prefers-reduced-motion`
- 命令面板：`Ctrl/Cmd+K` 打开，可搜索页面、操作与模型并回车跳转
- 快捷键：`Alt+1..7` 切换页面，`Esc` 关闭抽屉/弹窗/请求详情/命令面板
- 复制按钮内联反馈（图标 + 「已复制」），关闭按钮补齐 `×` 图标与 Esc 提示
- 深度对标 T3 Code 设计系统重写 `styles.css`：真黑深色画布 + 细颗粒噪点纹理、浅色 zinc-25、oklch 蓝主色、0.5rem 圆角与 0.25rem 间距刻度、2xs 字号层级、发丝边框卡片（`bg-card/40` 风格）、描边/主色/幽灵/危险按钮变体、胶囊状态徽章、玻璃浮层（12px blur + 1.14 饱和）、命令面板与弹窗 16px 圆角、细滚动条
- 侧边栏改为 16rem T3 工作区栏：可折叠为 52px 图标栏（状态持久化到 `anymux:sidebar`）、工作台 / 系统 分组、行悬停 / 按下 / 选中态、底部主题键与运行状态；顶栏 52px 粘性模糊条
- 模型矩阵按上游分组表头、协议徽章（原生绿 / 转换蓝 / 不支持删除线），窄屏下表格在本卡片内横向滚动，弹窗与筛选行自动换行，无页面级横向溢出

## 0.1.0 — 2026-12-18

首个可运行版本。

### 核心

- 纯 Rust 重写，单二进制（release 约 4.3MB），内嵌 Web 控制台，无 Node 运行时依赖
- 三种协议互转（Anthropic Messages / OpenAI Chat Completions / OpenAI Responses），文本与 SSE 流式双向翻译，覆盖工具调用、图片/PDF、思考内容、usage 统计
- 原生协议一致时原样透传（仅替换上游地址/key/model）；不一致时走 IR 转换
- 能力档案：内置家族基线 + 字段级来源/置信度 + 手动覆盖 + 被动学习（从上游报错自动修正 vision / structured output / effort）
- 规范化中间件：未指定 effort 自动注入默认等级、不支持等级就近 clamp、无思考能力剥离参数、上下文超限提示、图片不支持返回可读 422、`json_schema` 降级为 `json_object`
- 错误翻译（上下文超限、401/403/404/429 可读提示）与每模型并发三协议探测
- SQLite 存储：探测结果、能力档案、手动覆盖、请求日志、被动学习记录

### 服务与 CLI

- Axum 服务：`/v1/messages`、`/v1/messages/count_tokens`、`/v1/chat/completions`、`/v1/responses`、`/v1/models`
- 旁路记录 TTFT / tok/s / tokens / 实际生效 effort / 降级告警
- CLI：`start [--detach]`、`stop`、`status`、`probe [--effort --caps]`、`models`、`connect claude|codex|cursor|anthropic`、`doctor`、`autostart`
- 控制台 API + 内嵌 React 前端：总览、模型矩阵（能力档案抽屉）、上游管理、请求观测、调试台、接入工具、诊断

### 工程化

- GitHub Actions CI：Windows / Linux / macOS 矩阵，前端构建、rustfmt、clippy `-D warnings`、测试、release 构建
- 三平台发布工作流（push `v*` tag 自动打包并上传 GitHub Release）与本地打包脚本 `scripts/release.ps1`

### 已验证

- 17 个核心单测（跨协议 SSE 往返、规范化、能力 clamp、探测解析）
- mock 上游 3×3 协议矩阵、工具调用、流式
- 真实上游：190 / 77 / commandcode 探测（102 个模型可用）；Anthropic 透传、Anthropic→Chat 转换、Anthropic→Responses 转换、Responses→Anthropic 转换、Responses 透传、Chat→Anthropic 转换、Chat→Responses 转换（流式 + 非流式）
