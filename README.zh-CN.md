# siwc-search

通过 Sign in with ChatGPT（SIWC）调用 ChatGPT 原生联网搜索，供 agent 与命令行使用。不需要 API Key，不需要 Codex CLI，不访问私有端点：使用官方 [`siwc`](https://docs.rs/siwc) 库走符合条件的 ChatGPT 套餐额度。

安装后的二进制与 MCP 工具都叫 `siwc-search`，agent 可以直接把它当作默认联网搜索工具，无需改工具名。

**English** | [简体中文](README.zh-CN.md)

## 为什么做这个

agent 默认联网搜索往往比较通用，或需要额外 API Key。本项目把 ChatGPT 原生联网搜索封装成一个可直接替换的小工具：详细回答加来源链接、结构化 JSON、逐条截断、本地缓存、用量统计，CLI 与 MCP 共用一套契约。默认输出是答案优先的 Markdown，JSON 需主动开启。

非官方工具。请使用套餐允许模型与联网搜索的账号。

## 工具

| 接口 | 名称 | 输入 | 默认输出 |
| --- | --- | --- | --- |
| CLI | `siwc-search` | `search <query>`、`--count`、`--model`、`--domain`、`--max-chars`、`--json`、`--no-cache`、`--refresh`、`-o/--output` | 答案优先的 Markdown + `Sources` 列表；`--json` 返回 `{answer, results}` |
| MCP | `siwc-search` | `query`、`count`、`model`、`domain`、`max_chars`、`json`、`no_cache`、`refresh` | 单个文本块，内容是答案优先的 Markdown；`json=true` 返回 `{answer, results}` |

`instructions` 提示词引导 ChatGPT 基于抓取到的网页写出全面、结构化的回答，工具原样返回模型答案。默认模型 `gpt-6.2-sol` 的思考等级固定为 `low`。`results` 只保留原生 `text_result` 来源，不含 open_page，也不伪造评分。URL 精确去重，保留原始顺序。没有答案时会明确说明，不编造。

**v0.5.0 破坏性变更：** 默认输出由 JSON 数组改为 Markdown 详细回答。需要结构化输出时使用 `--json`（CLI）或 `json: true`（MCP）。

## 准备

```powershell
# Windows：按需配置实际 HTTP CONNECT 代理。
$env:SIWC_SEARCH_PROXY = "http://127.0.0.1:7890"
siwc-search openai login
siwc-search openai models
siwc-search search "Vision Transformer" --count 5
```

`count` 默认保留 25 条来源，范围 10-50。默认模型是 `gpt-6.2-sol`。用 `--model MODEL`（ID 来自 `siwc-search openai models`）或设置 `SIWC_SEARCH_MODEL` 可覆盖。多账户时用 `SIWC_SEARCH_ACCOUNT` 指定 `siwc-search openai status` 里的 ID。`siwc-search openai logout` 退出本地授权；应用授权需在 ChatGPT 中单独管理。

凭据由 SIWC 库与系统密钥链管理，不进入命令参数或 MCP 参数；TLS 校验始终开启。

## MCP 配置

`siwc-search mcp` 是 stdio 服务器。示例配置：

```json
{
  "mcpServers": {
    "siwc-search": { "command": "siwc-search", "args": ["mcp"], "env": { "SIWC_SEARCH_PROXY": "http://127.0.0.1:7890" } }
  }
}
```

在 MCP 主机上先完成登录。服务器只提供一个名为 `siwc-search` 的工具，配置 agent 时使用该名称。它默认返回带 `Sources` 列表的 Markdown 详细回答；设 `json: true` 可获取 `{answer, results}`。`model` 参数可覆盖默认模型 `gpt-6.2-sol`。

## 架构

CLI-as-API：单核心、双入口、单契约。

```
cli.rs / commands.rs ─┐
                      ├─> search.rs ─> openai.rs (SIWC) ─> cache.rs
mcp.rs ───────────────┘
```

- `model.rs`：`SearchPayload`（答案 + 结果）、`SearchResult` 与本地域名过滤的唯一定义。
- `search.rs`：CLI 与 MCP 共用的唯一搜索用例。
- `cache.rs`：按账户/模型/查询隔离的未过滤 `SearchPayload` 缓存。
- `usage.rs`：追加式 JSONL 用量日志；不做费用估算（ChatGPT 额度由套餐决定）。

## 其他命令

- `siwc-search cache {stats|clear|path|list|show}` — 管理本地缓存
- `siwc-search usage [--json] [--since --until | --last] [--group-by day|week|month]` — 用量统计
- `siwc-search config {show|path}`、`siwc-search doctor`、`siwc-search completions SHELL`

## 安装

预编译二进制见 [GitHub Releases](https://github.com/NoRegret-L/siwc-search/releases)。

源码编译（Rust 1.89+）：

```bash
cargo build --release --locked
```

## 许可

MIT OR Apache-2.0
