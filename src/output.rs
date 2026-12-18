use std::path::Path;

use anyhow::{Context, Result};

use crate::model::SearchPayload;
use crate::usage::{GroupBy, Summary};

/// Write rendered output to stdout, or overwrite the given file.
/// The "wrote" notice goes to stderr so stdout stays pure data.
pub fn emit(text: &str, output: Option<&Path>) -> Result<()> {
    match output {
        Some(path) => {
            std::fs::write(path, text)
                .with_context(|| format!("failed to write {}", path.display()))?;
            eprintln!("wrote {}", path.display());
            Ok(())
        }
        None => {
            print!("{text}");
            Ok(())
        }
    }
}

pub fn search_value(payload: &SearchPayload, max_chars: usize) -> serde_json::Value {
    let items: Vec<serde_json::Value> = payload
        .results
        .iter()
        .map(|item| {
            let mut entry = serde_json::json!({"title": item.title, "url": item.url});
            if let Some(summary) = &item.summary {
                entry["summary"] = serde_json::json!(truncate(summary, max_chars));
            }
            entry
        })
        .collect();
    serde_json::json!({
        "answer": payload.answer,
        "results": items,
    })
}

pub fn render_search(payload: &SearchPayload, max_chars: usize, json: bool) -> Result<String> {
    if json {
        return Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&search_value(payload, max_chars))?
        ));
    }
    let mut out = String::new();
    if let Some(answer) = payload
        .answer
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        out.push_str(answer);
        out.push_str("\n\n---\n\n");
    }
    if payload.results.is_empty() {
        if out.is_empty() {
            return Ok("no results\n".to_string());
        }
        return Ok(out);
    }
    for (index, item) in payload.results.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", index + 1, item.title));
        out.push_str(&format!("   {}\n", item.url));
        if let Some(summary) = &item.summary {
            out.push_str(&format!("   {}\n", truncate(summary, max_chars)));
        }
        out.push('\n');
    }
    Ok(out)
}

pub fn render_usage(summary: &Summary, json: bool) -> Result<String> {
    crate::usage::render(summary, json)
}

pub fn render_usage_buckets(
    buckets: &std::collections::BTreeMap<String, Summary>,
    json: bool,
) -> Result<String> {
    crate::usage::render_buckets(buckets, json)
}

pub fn parse_group_by(value: &str) -> Result<GroupBy> {
    GroupBy::parse(value)
}

fn truncate(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (count, ch) in text.chars().enumerate() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SearchResult;

    fn hit(url: &str, summary: Option<&str>) -> SearchResult {
        SearchResult {
            title: "Title".into(),
            url: url.into(),
            summary: summary.map(str::to_string),
        }
    }

    #[test]
    fn json_uses_shared_contract_and_applies_max_chars() {
        let payload = SearchPayload {
            answer: Some("answer".into()),
            results: vec![hit("https://a.example", Some("abcdefghij"))],
        };
        let text = render_search(&payload, 4, true).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["answer"], "answer");
        assert_eq!(value["results"][0]["summary"], "abcd…");
        assert_eq!(value["results"][0]["url"], "https://a.example");
    }

    #[test]
    fn text_render_lists_results_without_provenance() {
        let payload = SearchPayload {
            answer: None,
            results: vec![hit("https://a.example", Some("summary"))],
        };
        let text = render_search(&payload, 300, false).unwrap();
        assert!(text.contains("1. Title"));
        assert!(text.contains("https://a.example"));
        assert!(!text.contains("providers"));
    }

    #[test]
    fn text_render_puts_answer_before_sources() {
        let payload = SearchPayload {
            answer: Some("synthesized answer".into()),
            results: vec![hit("https://a.example", None)],
        };
        let text = render_search(&payload, 300, false).unwrap();
        let answer = text.find("synthesized answer").unwrap();
        let sources = text.find("1. Title").unwrap();
        assert!(answer < sources);
    }

    #[test]
    fn truncate_handles_zero() {
        assert_eq!(truncate("abc", 0), "");
        assert_eq!(truncate("abc", 2), "ab…");
    }
}
