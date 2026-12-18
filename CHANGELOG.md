# Changelog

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
