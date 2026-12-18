# siwc-search

Native ChatGPT web search for agents and the command line, via [Sign in with ChatGPT](https://openai.com/chatgpt/) (SIWC). No API key, no Codex CLI, no private endpoints: it uses your eligible ChatGPT plan quota through the official [`siwc`](https://docs.rs/siwc) crate.

The installed binary and MCP tool are both named `siwc-search`, so an agent can swap in this tool as its default web search without changing tool names.

**English** | [简体中文](README.zh-CN.md)

## Why

Agent default search is often generic or gated behind extra API keys. This project turns ChatGPT's native web search into a small drop-in tool: a detailed synthesized answer with source links, structured JSON, per-result truncation, local caching and usage accounting, all through one CLI/MCP contract. The default output is answer-first Markdown; JSON is opt-in.

Unofficial tool. Use an account whose plan permits model and web search access.

## Tools

| Interface | Name | Input | Default output |
| --- | --- | --- | --- |
| CLI | `siwc-search` | `search <query>`, `--count`, `--model`, `--domain`, `--max-chars`, `--json`, `--no-cache`, `--refresh`, `-o/--output` | Answer-first Markdown with a `Sources` list; `--json` returns `{answer, results}` |
| MCP | `siwc-search` | `query`, `count`, `model`, `domain`, `max_chars`, `json`, `no_cache`, `refresh` | Single text content block with answer-first Markdown; `json=true` returns `{answer, results}` |

The `instructions` prompt steers ChatGPT to write a comprehensive, structured answer from the pages it fetched; the tool reports the model's answer as-is. Reasoning effort is fixed to `low` for the default `gpt-6.2-sol` model. `results` holds native `text_result` source hits only — no `open_page` results or fabricated scores. Exact URLs are deduplicated and result order is preserved. If no answer comes back, the output says so instead of inventing one.

**Breaking change in v0.5.0:** the default output changed from a JSON array to a Markdown answer. Pass `--json` (CLI) or `json: true` (MCP) for the structured payload.

## Setup

```powershell
# Windows: configure your actual HTTP CONNECT proxy if needed.
$env:SIWC_SEARCH_PROXY = "http://127.0.0.1:7890"
siwc-search openai login
siwc-search openai models
siwc-search search "Vision Transformer" --count 5
```

The `count` setting keeps 25 sources by default and accepts 10-50. The default model is `gpt-6.2-sol`. Pass `--model MODEL` (with an ID from `siwc-search openai models`) or set `SIWC_SEARCH_MODEL` to override it. Multiple local accounts: set `SIWC_SEARCH_ACCOUNT` to an ID from `siwc-search openai status`. Sign out with `siwc-search openai logout`; manage authorization in ChatGPT separately.

Credentials are managed by the `siwc` crate with the OS keychain, never passed in argv or MCP arguments. TLS verification remains enabled.

## MCP configuration

Run `siwc-search mcp` as a stdio server. Example client config:

```json
{
  "mcpServers": {
    "siwc-search": { "command": "siwc-search", "args": ["mcp"], "env": { "SIWC_SEARCH_PROXY": "http://127.0.0.1:7890" } }
  }
}
```

The server advertises a single tool named `siwc-search`; use that name when configuring agent tools. Its default result is a detailed Markdown answer with a `Sources` list; set `json: true` to get `{answer, results}`.

Sign in on the MCP host before use; set `SIWC_SEARCH_PROXY` in the MCP server's `env` if needed. The `model` argument overrides the default `gpt-6.2-sol`.

## Architecture

CLI-as-API: one search use case, two adapters, one contract.

```
cli.rs / commands.rs ─┐
                      ├─> search.rs ─> openai.rs (SIWC) ─> cache.rs
mcp.rs ───────────────┘
```

- `model.rs`: single source of truth for `SearchPayload` (answer + results), `SearchResult` and the local domain filter.
- `search.rs`: the only search use case shared by CLI and MCP.
- `cache.rs`: per-account/model/query cache for the unfiltered `SearchPayload`.
- `usage.rs`: append-only JSONL usage log; no fabricated cost estimates (ChatGPT quota is plan-governed).

## Other commands

- `siwc-search cache {stats|clear|path|list|show}` — manage the local response cache
- `siwc-search usage [--json] [--since --until | --last] [--group-by day|week|month]` — usage statistics
- `siwc-search config {show|path}`, `siwc-search doctor`, `siwc-search completions SHELL`

## Install

Prebuilt binaries are attached to [GitHub Releases](https://github.com/NoRegret-L/siwc-search/releases). Scoop and Homebrew manifests, if present, are published there too.

Build from source (Rust 1.89+):

```bash
cargo build --release --locked
```

## License

MIT OR Apache-2.0
