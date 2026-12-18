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

/// Answer-first Markdown, mirroring websearch-deepseek's formatResults:
/// answer as the body (with a heading when the model did not provide one),
/// then a Sources section of numbered links.
pub fn render_detailed(payload: &SearchPayload) -> Result<String> {
    let answer = payload
        .answer
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let mut lines: Vec<String> = Vec::new();
    match answer {
        Some(text) if text.starts_with("## ") || text.starts_with("# ") => {
            lines.push(text.to_owned());
        }
        Some(text) => {
            lines.push("## Search Results Summary".into());
            lines.push(String::new());
            lines.push(text.to_owned());
        }
        None => lines.push("No synthesized answer was returned.".into()),
    }
    if !payload.results.is_empty() {
        lines.push(String::new());
        lines.push("---".into());
        lines.push(String::new());
        lines.push(format!("### Sources ({}):", payload.results.len()));
        lines.push(String::new());
        for (index, item) in payload.results.iter().enumerate() {
            lines.push(format!("{}. [{}]({})", index + 1, item.title, item.url));
        }
    }
    Ok(format!("{}\n", lines.join("\n")))
}

pub fn render_search(payload: &SearchPayload, max_chars: usize, json: bool) -> Result<String> {
    if json {
        return Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&search_value(payload, max_chars))?
        ));
    }
    render_detailed(payload)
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
    fn text_render_lists_sources_without_summaries_or_provenance() {
        let payload = SearchPayload {
            answer: None,
            results: vec![hit("https://a.example", Some("summary"))],
        };
        let text = render_search(&payload, 300, false).unwrap();
        assert!(text.contains("1. [Title](https://a.example)"));
        assert!(!text.contains("summary"));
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
        let sources = text.find("### Sources (1):").unwrap();
        assert!(answer < sources);
    }

    #[test]
    fn text_render_keeps_model_heading_and_marks_missing_answer() {
        let headed = SearchPayload {
            answer: Some("## Model heading".into()),
            results: Vec::new(),
        };
        let text = render_search(&headed, 300, false).unwrap();
        assert!(text.starts_with("## Model heading"));
        assert!(!text.contains("Search Results Summary"));

        let empty = SearchPayload {
            answer: None,
            results: Vec::new(),
        };
        assert!(render_search(&empty, 300, false)
            .unwrap()
            .contains("No synthesized answer was returned."));
    }

    #[test]
    fn truncate_handles_zero() {
        assert_eq!(truncate("abc", 0), "");
        assert_eq!(truncate("abc", 2), "ab…");
    }
}
