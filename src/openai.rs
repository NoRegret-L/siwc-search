//! Native SIWC authorization and web search. No Codex CLI or private endpoints.
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use siwc::{plan::ResponseRequest, store::Keychain, Account, AppName, Client, Https};
use url::Url;

use crate::cache::{self, Cache, CacheMode, Cached};
use crate::cli::OpenaiCommand;
use crate::model::{SearchPayload, SearchResult};

fn client() -> Result<Client> {
    let store = Keychain::open_sealed("io.github.siwc-search", "siwc-search")?;
    let proxy = std::env::var("SIWC_SEARCH_PROXY").ok();
    let https = match proxy.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(proxy) => Https::builder().proxy(proxy)?.build()?,
        None => Https::new()?,
    };
    Ok(Client::builder(AppName::new("siwc-search")?, store, https)
        .resend_after_server_error(false)
        .build())
}

fn account(client: &Client) -> Result<Account> {
    select_account(client.accounts()?)
}

fn select_account(accounts: Vec<Account>) -> Result<Account> {
    if let Ok(id) = std::env::var("SIWC_SEARCH_ACCOUNT") {
        return accounts
            .into_iter()
            .find(|a| a.id().to_string() == id)
            .context("SIWC_SEARCH_ACCOUNT not found; run siwc-search openai status");
    }
    match accounts.as_slice() {
        [] => bail!("no ChatGPT account; run siwc-search openai login"),
        [_] => Ok(accounts.into_iter().next().expect("one account")),
        _ => bail!(
            "multiple ChatGPT accounts; set SIWC_SEARCH_ACCOUNT using siwc-search openai status"
        ),
    }
}

const DEFAULT_MODEL: &str = "gpt-6.2-sol";

/// Instructions that steer the model toward a comprehensive final answer.
/// Adapted from websearch-deepseek's SEARCH_SYSTEM_PROMPT: the tool-call-XML
/// rule is dropped because the Responses API never emits XML.
const SEARCH_INSTRUCTIONS: &str = concat!(
    "You are a web search assistant. Follow these rules strictly:\n",
    "1. Use web_search to find relevant, up-to-date information for the user's query.\n",
    "2. After receiving search results, write a comprehensive, well-structured answer in plain text based on what you found. Include specific details, dates, and facts.\n",
    "3. Do NOT call web_search again after you have results.\n",
    "4. Answer in the same language the user used in their query.\n",
    "5. If search results are poor or irrelevant, explain why and suggest better keywords.\n",
    "Your response must be the final answer, not another search request."
);

fn model(explicit: Option<&str>) -> Result<String> {
    let model = explicit
        .map(str::to_owned)
        .or_else(|| std::env::var("SIWC_SEARCH_MODEL").ok())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL.to_string());
    Ok(model.trim().to_owned())
}

pub async fn command(command: OpenaiCommand) -> Result<i32> {
    tokio::task::spawn_blocking(move || command_blocking(command)).await?
}

fn command_blocking(command: OpenaiCommand) -> Result<i32> {
    let client = client()?;
    match command {
        OpenaiCommand::Login => {
            let accounts = client.accounts()?;
            let sign_in = if accounts.is_empty() {
                client.add_account()?
            } else {
                client.sign_in_again(account(&client)?.id())?
            };
            if sign_in.open_browser().is_err() {
                eprintln!(
                    "Open this local sign-in link in your browser: {}",
                    sign_in.start_link()
                );
            }
            let signed_in = sign_in.finish(Duration::from_secs(300))?.into_account();
            signed_in.check_plan_use()?;
            eprintln!("Signed in to ChatGPT. Uses your ChatGPT plan quota.");
        }
        OpenaiCommand::Status => {
            for account in client.accounts()? {
                println!(
                    "{}\t{}",
                    account.id(),
                    if account.check_plan_use().is_ok() {
                        "plan authorized"
                    } else {
                        "plan not authorized"
                    }
                );
            }
        }
        OpenaiCommand::Models => {
            let account = account(&client)?;
            account.check_plan_use()?;
            for model in client.models(account.id())?.iter() {
                println!("{}\t{}", model.id(), model.display_name());
            }
            eprintln!("default model: {DEFAULT_MODEL}");
        }
        OpenaiCommand::Logout => {
            let account = account(&client)?;
            let _ = client.sign_out(account.id())?;
            eprintln!("Signed out locally. Manage application authorization in ChatGPT.");
        }
    }
    Ok(0)
}

pub fn search(
    query: &str,
    explicit_model: Option<&str>,
    cache: Option<&Cache>,
    mode: CacheMode,
) -> Result<Cached<SearchPayload>> {
    let model = model(explicit_model)?;
    let client = client()?;
    let accounts = client.accounts()?;
    let account = select_account(accounts)?;
    account.check_plan_use()?;
    cache::search(
        cache,
        &account.id().to_string(),
        &model,
        query,
        mode,
        || {
            let request = ResponseRequest::from_json(&request_body(&model, query).to_string())?;
            let mut stream = StreamOutput::default();
            for event in client.stream_response(account.id(), &request)? {
                stream.observe(serde_json::from_str(event?.json())?)?;
            }
            stream.finish()
        },
    )
}

fn request_body(model: &str, query: &str) -> Value {
    json!({
        "model": model,
        "input": [{"role": "user", "content": query}],
        "instructions": SEARCH_INSTRUCTIONS,
        "reasoning": {"effort": "low"},
        "tools": [{"type": "web_search"}],
        "tool_choice": "required",
        "include": ["web_search_call.action.sources", "web_search_call.results"],
        "store": false,
        "stream": true
    })
}

#[derive(Default)]
struct StreamOutput {
    done: BTreeMap<u64, Value>,
    terminal: Option<Value>,
    answer: Option<String>,
}

impl StreamOutput {
    fn observe(&mut self, event: Value) -> Result<()> {
        match event["type"].as_str() {
            Some("response.output_item.done") => {
                if let Some(index) = event["output_index"].as_u64() {
                    if event["item"].is_object() {
                        let item = event["item"].clone();
                        if item["type"] == "message" {
                            if let Some(text) = answer_text(&item) {
                                self.answer = Some(text);
                            }
                        }
                        self.done.insert(index, item);
                    }
                }
            }
            Some("response.completed") => {
                if event["response"]["status"] != "completed" || self.terminal.is_some() {
                    bail!("invalid terminal response");
                }
                self.terminal = Some(event);
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self) -> Result<SearchPayload> {
        let terminal = self.terminal.context("missing response.completed")?;
        let mut output = terminal["response"]["output"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        // SIWC may return an empty terminal output. Use completed SSE items,
        // retaining the original stream order and merging missing fields by ID.
        let terminal_empty = output.is_empty();
        for item in self.done.into_values() {
            let id = item["id"].as_str();
            if let Some(existing) =
                id.and_then(|id| output.iter_mut().find(|x| x["id"].as_str() == Some(id)))
            {
                fill_missing(existing, &item);
            } else if id.is_some() || terminal_empty {
                output.push(item);
            }
        }
        // The final message may arrive in the terminal output instead of a done event.
        let answer = self.answer.or_else(|| {
            output
                .iter()
                .rev()
                .find(|item| item["type"] == "message")
                .and_then(answer_text)
        });
        Ok(SearchPayload {
            answer: answer.filter(|text| !text.trim().is_empty()),
            results: search_results(&output)?,
        })
    }
}

/// Extract the model's answer from a completed `message` output item.
fn answer_text(item: &Value) -> Option<String> {
    item["content"]
        .as_array()?
        .iter()
        .filter(|block| block["type"] == "output_text")
        .filter_map(|block| block["text"].as_str())
        .map(str::trim)
        .find(|text| !text.is_empty())
        .map(str::to_owned)
}

fn fill_missing(target: &mut Value, fallback: &Value) {
    if target.is_null() {
        *target = fallback.clone();
    } else if let (Some(target), Some(fallback)) = (target.as_object_mut(), fallback.as_object()) {
        for (key, value) in fallback {
            fill_missing(target.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}

fn search_results(output: &[Value]) -> Result<Vec<SearchResult>> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let mut searched = false;
    let mut raw_available = false;
    for item in output {
        if item["type"] != "web_search_call"
            || item["status"] != "completed"
            || item["action"]["type"] != "search"
        {
            continue;
        }
        searched = true;
        let Some(raw) = item["results"].as_array() else {
            continue;
        };
        raw_available = true;
        for hit in raw {
            if hit["type"] != "text_result" {
                continue;
            }
            let Some(url) = hit["url"].as_str() else {
                continue;
            };
            let Ok(parsed) = Url::parse(url) else {
                continue;
            };
            if !matches!(parsed.scheme(), "http" | "https")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || !seen.insert(url.to_owned())
            {
                continue;
            }
            let title = hit["title"].as_str().unwrap_or_default().to_owned();
            let summary = hit["snippet"].as_str().map(clean_snippet);
            results.push(SearchResult {
                title,
                url: url.to_owned(),
                summary,
            });
        }
    }
    if !searched || !raw_available {
        bail!("OpenAI did not return completed native search results; no results were fabricated");
    }
    Ok(results)
}

// Strip only the leading machine citation token, not arbitrary page content.
fn clean_snippet(text: &str) -> String {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("\u{e200}cite\u{e202}") {
        if let Some((_, content)) = rest.split_once('\u{e201}') {
            return content.trim_start().to_owned();
        }
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(index: u64, item: Value) -> Value {
        json!({"type":"response.output_item.done", "output_index":index, "item":item})
    }

    fn terminal(output: Value) -> Value {
        json!({"type":"response.completed","response":{"status":"completed","output":output}})
    }

    fn search_item(results: Value) -> Value {
        json!({"id":"ws_test","type":"web_search_call","status":"completed",
            "action":{"type":"search"},"results":results})
    }

    #[test]
    fn recovers_native_search_from_empty_terminal() {
        let mut stream = StreamOutput::default();
        let hit = json!({"type":"text_result","title":"Example","url":"https://example.com",
            "snippet":"\u{e200}cite\u{e202}ref\u{e201} [wordlim: 200] text"});
        stream
            .observe(done(0, search_item(json!([hit, hit]))))
            .unwrap();
        stream
            .observe(done(
                1,
                json!({"id":"open","type":"web_search_call",
            "status":"completed","action":{"type":"open_page"},"results":[
                {"type":"text_result","url":"https://example.org"}]}),
            ))
            .unwrap();
        stream.observe(terminal(json!([]))).unwrap();
        let payload = stream.finish().unwrap();
        assert_eq!(payload.results.len(), 1);
        assert_eq!(
            payload.results[0].summary.as_deref(),
            Some("[wordlim: 200] text")
        );
    }

    #[test]
    fn terminal_and_stream_merge_without_duplicates() {
        let mut stream = StreamOutput::default();
        stream
            .observe(done(
                0,
                search_item(json!([
                    {"type":"text_result","url":"https://example.com"}
                ])),
            ))
            .unwrap();
        stream
            .observe(terminal(json!([{"id":"ws_test","type":"web_search_call",
            "status":"completed","action":{"type":"search"}}])))
            .unwrap();
        assert_eq!(stream.finish().unwrap().results.len(), 1);
    }

    #[test]
    fn absent_raw_results_and_incomplete_stream_are_errors() {
        let item =
            json!({"type":"web_search_call","status":"completed","action":{"type":"search"}});
        assert!(search_results(&[item]).is_err());
        assert!(search_results(&[search_item(json!([]))])
            .unwrap()
            .is_empty());
        assert!(StreamOutput::default().finish().is_err());
    }

    #[test]
    fn answer_text_requires_a_nonempty_output_text_block() {
        let message = json!({"type": "message", "content": [
            {"type": "output_text", "text": "  answer  "}
        ]});
        assert_eq!(answer_text(&message).as_deref(), Some("answer"));
        assert!(answer_text(&json!({"type": "message", "content": []})).is_none());
    }

    #[test]
    fn finish_captures_message_answer_from_done_events() {
        let mut stream = StreamOutput::default();
        stream.observe(done(0, search_item(json!([])))).unwrap();
        stream
            .observe(done(
                1,
                json!({"id":"msg","type":"message","status":"completed","content":[
                    {"type":"output_text","text":"synthesized answer"}
                ]}),
            ))
            .unwrap();
        stream.observe(terminal(json!([]))).unwrap();
        let payload = stream.finish().unwrap();
        assert_eq!(payload.answer.as_deref(), Some("synthesized answer"));
        assert!(payload.results.is_empty());
    }

    #[test]
    fn request_uses_native_search_and_no_storage() {
        let body = request_body("test-model", "test");
        assert_eq!(body["tool_choice"], "required");
        assert_eq!(body["tools"][0]["type"], "web_search");
        assert_eq!(body["store"], false);
        assert_eq!(body["stream"], true);
        assert_eq!(body["reasoning"]["effort"], "low");
        assert!(body["instructions"]
            .as_str()
            .unwrap()
            .contains("comprehensive"));
    }
}
