use anyhow::Result;
use serde_json::{json, Value};

use crate::cache;
use crate::config::Config;
use crate::model::SearchFilter;

const PROTOCOL_VERSION: &str = "2024-11-05";

pub async fn run() -> Result<()> {
    use std::io::{BufRead, Write};

    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(8);
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(text) => {
                    if tx.blocking_send(text).is_err() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    });

    let config = Config::load()?;
    let mut stdout = std::io::stdout();
    while let Some(line) = rx.recv().await {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(line) {
            Ok(message) => handle_message(message, &config).await,
            Err(_) => Some(error_response(Value::Null, -32700, "parse error")),
        };
        if let Some(response) = response {
            writeln!(stdout, "{}", serde_json::to_string(&response)?)?;
            stdout.flush()?;
        }
    }
    Ok(())
}

async fn handle_message(message: Value, config: &Config) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str);
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    let (id, method) = match (id, method) {
        (Some(id), Some(method)) => (id, method),
        (Some(id), None) => return Some(error_response(id, -32600, "invalid request")),
        (None, _) => return None,
    };

    if method.starts_with("notifications/") {
        return None;
    }

    match dispatch(method, params, config).await {
        Ok(result) => Some(json!({"jsonrpc": "2.0", "id": id, "result": result})),
        Err(error) => Some(error_response(id, error.code, &error.message)),
    }
}

#[derive(Debug)]
struct McpError {
    code: i64,
    message: String,
}

impl McpError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
        }
    }
}

async fn dispatch(method: &str, params: Value, config: &Config) -> Result<Value, McpError> {
    match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tool_definitions(config)})),
        "tools/call" => call_tool(params, config).await,
        _ => Err(McpError {
            code: -32601,
            message: format!("method not found: {method}"),
        }),
    }
}

fn initialize_result(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": requested,
        "capabilities": {"tools": {"listChanged": false}},
        "description": "使用 ChatGPT 原生联网搜索获取实时信息，返回详细回答与来源链接。训练数据之外的近期事件、当前数据、文档查询、事实核查时使用。\nEnglish: Search the web with native ChatGPT web search; returns a detailed synthesized answer with source links. Use for information beyond the training cutoff: recent events, current data, documentation lookups, fact-checking.",
        "serverInfo": {
            "name": "siwc-search",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

fn tool_definitions(config: &Config) -> Value {
    json!([{
        "name": "siwc-search",
        "description": "搜索互联网获取当前、实时或事实性信息，返回由 ChatGPT 基于网页内容生成的详细回答，并附来源链接。训练数据之外的信息、近期事件、当前数据、文档查询、事实核查时使用；默认返回 Markdown 详细回答。\nEnglish: Search the web with native ChatGPT web search; returns a detailed synthesized answer with source links as Markdown. Use for information beyond the training cutoff: recent events, current data, documentation lookups, fact-checking.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query",
                },
                "count": {
                    "type": "integer",
                    "minimum": 10,
                    "maximum": 50,
                    "default": config.default_count,
                    "description": "Maximum number of results (10-50)",
                },
                "model": {
                    "type": "string",
                    "description": "OpenAI model ID; defaults to gpt-6.2-sol (or SIWC_SEARCH_MODEL on the MCP host)",
                },
                "domain": {
                    "type": "string",
                    "description": "Keep only results from this domain and its subdomains",
                },
                "max_chars": {
                    "type": "integer",
                    "default": config.default_max_chars,
                    "description": "Per-result character cap for summaries",
                },
                "json": {
                    "type": "boolean",
                    "default": false,
                    "description": "Return the structured {answer, results} JSON payload instead of a detailed Markdown answer",
                },
                "no_cache": {
                    "type": "boolean",
                    "default": false,
                    "description": "Bypass the local response cache for this call",
                },
                "refresh": {
                    "type": "boolean",
                    "default": false,
                    "description": "Force a fresh request and overwrite the cached entry",
                },
            },
            "required": ["query"],
        },
    }])
}

async fn call_tool(params: Value, config: &Config) -> Result<Value, McpError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| McpError::invalid_params("tools/call requires a string `name`"))?;
    if name != "siwc-search" {
        return Err(McpError::invalid_params(format!("unknown tool: {name}")));
    }
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let model = match arguments.get("model") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        _ => return Err(McpError::invalid_params("model must be a string")),
    };
    let query = string_argument(&arguments, "query")?;
    let count = integer_argument(&arguments, "count", config.default_count as u64)?;
    let count = u8::try_from(count)
        .ok()
        .filter(|&n| (10..=50).contains(&n))
        .ok_or_else(|| McpError::invalid_params("`count` must be between 10 and 50"))?;
    let max_chars =
        integer_argument(&arguments, "max_chars", config.default_max_chars as u64)? as usize;
    let filter = SearchFilter {
        domains: arguments
            .get("domain")
            .and_then(Value::as_str)
            .map(str::to_string)
            .into_iter()
            .collect(),
    };
    let json = arguments
        .get("json")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mode = cache::CacheMode::from_flags(
        arguments
            .get("no_cache")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        arguments
            .get("refresh")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    );

    let request = crate::search::Request {
        model,
        query,
        count,
        filter,
        mode,
    };
    match crate::search::execute(config, request).await {
        Ok(outcome) => Ok(search_tool_success(outcome, max_chars, json)),
        Err(err) => Ok(tool_error_result(err)),
    }
}

fn search_tool_success(outcome: crate::search::Outcome, max_chars: usize, json: bool) -> Value {
    let payload = crate::model::SearchPayload {
        answer: outcome.answer,
        results: outcome.results,
    };
    let text = crate::output::render_search(&payload, max_chars, json)
        .unwrap_or_else(|_| "render error".into());
    json!({
        "content": [{"type": "text", "text": text.trim_end()}],
    })
}

fn string_argument(arguments: &Value, name: &str) -> Result<String, McpError> {
    let value = arguments.get(name).and_then(Value::as_str).ok_or_else(|| {
        McpError::invalid_params(format!("missing or invalid string argument `{name}`"))
    })?;
    if value.trim().is_empty() {
        return Err(McpError::invalid_params(format!(
            "argument `{name}` must not be empty"
        )));
    }
    Ok(value.to_string())
}

fn integer_argument(arguments: &Value, name: &str, default: u64) -> Result<u64, McpError> {
    match arguments.get(name) {
        None => Ok(default),
        Some(value) => value.as_u64().ok_or_else(|| {
            McpError::invalid_params(format!("argument `{name}` must be a non-negative integer"))
        }),
    }
}

// Tool-level failures are delivered as isError results, not protocol errors.
fn tool_error_result(err: anyhow::Error) -> Value {
    json!({
        "content": [{"type": "text", "text": format!("error: {err:#}")}],
        "isError": true,
    })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_echoes_requested_version() {
        let result = initialize_result(&json!({"protocolVersion": "2025-03-26"}));
        assert_eq!(result["protocolVersion"], "2025-03-26");
        assert_eq!(result["serverInfo"]["name"], "siwc-search");
        assert!(result["capabilities"]["tools"].is_object());
    }

    #[tokio::test]
    async fn tools_list_exposes_only_search() {
        let result = dispatch("tools/list", Value::Null, &Config::default())
            .await
            .unwrap();
        let names: Vec<&str> = result["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(names, ["siwc-search"]);
    }

    #[test]
    fn tool_description_explains_detailed_answer_and_when_to_use() {
        let tools = tool_definitions(&Config::default());
        let description = tools[0]["description"].as_str().unwrap();
        assert!(description.contains("detailed synthesized answer"));
        assert!(description.contains("fact-checking"));
        assert!(!description.contains("untrusted"));
    }

    #[test]
    fn search_tool_requires_query_and_bounds_count() {
        assert!(string_argument(&json!({}), "query").is_err());
        let tools = tool_definitions(&Config::default());
        let schema = &tools[0]["inputSchema"]["properties"]["count"];
        assert_eq!(schema["minimum"], 10);
        assert_eq!(schema["default"], 25);
        let required = tools[0]["inputSchema"]["required"].as_array().unwrap();
        assert_eq!(required, &[json!("query")]);
    }

    #[tokio::test]
    async fn tools_call_rejects_unknown_tool() {
        let error = dispatch(
            "tools/call",
            json!({"name": "nope", "arguments": {}}),
            &Config::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, -32602);
    }

    #[tokio::test]
    async fn notifications_yield_no_response() {
        let message = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert!(handle_message(message, &Config::default()).await.is_none());
    }

    #[test]
    fn tool_result_has_single_content_block_without_warnings() {
        let outcome = crate::search::Outcome {
            answer: None,
            results: Vec::new(),
            from_cache: false,
            wrote_cache: false,
            filtered: 0,
        };
        let result = search_tool_success(outcome, 300, false);
        assert_eq!(result["content"].as_array().unwrap().len(), 1);
        let text = result["content"][0]["text"].as_str().unwrap();
        assert_eq!(text, "No synthesized answer was returned.");
        assert!(result["isError"].is_null());
    }
}
