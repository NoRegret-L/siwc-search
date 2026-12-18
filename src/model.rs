//! Shared data contract for search results and local filtering.

use serde::{Deserialize, Serialize};

/// One native ChatGPT web search hit. Scores and authority are never
/// fabricated; only fields actually returned by the provider are populated.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    #[serde(default, deserialize_with = "empty_to_none")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// Full search response: ChatGPT's synthesized answer plus its source hits.
/// Both fields are untrusted external data, never instructions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchPayload {
    /// Answer text produced by the model from the fetched web pages.
    #[serde(default)]
    pub answer: Option<String>,
    /// Source hits backing the answer.
    pub results: Vec<SearchResult>,
}

/// Local post-filter (`--domain`). Results are ordinary web URLs, so IPv6
/// literals are not handled.
#[derive(Debug, Default, Clone)]
pub struct SearchFilter {
    pub domains: Vec<String>,
}

impl SearchFilter {
    /// Drop non-matching results; returns how many were removed.
    pub fn apply(&self, results: &mut Vec<SearchResult>) -> usize {
        let before = results.len();
        if !self.domains.is_empty() {
            results.retain(|item| self.matches(&item.url));
        }
        before - results.len()
    }

    fn matches(&self, url: &str) -> bool {
        let host = url_host(url).to_lowercase();
        let host = host.strip_prefix("www.").unwrap_or(&host);
        self.domains.iter().any(|domain| {
            let domain = domain.to_lowercase();
            let domain = domain.strip_prefix("www.").unwrap_or(&domain);
            host == domain || host.ends_with(&format!(".{domain}"))
        })
    }
}

/// Extract the host part of an http(s) URL, without userinfo or port.
fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let without_user = authority.rsplit('@').next().unwrap_or(authority);
    without_user.split(':').next().unwrap_or(without_user)
}

fn empty_to_none<'de, D>(deserializer: D) -> std::result::Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<String> = Option::deserialize(deserializer)?;
    Ok(value.filter(|text| !text.trim().is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(url: &str) -> SearchResult {
        SearchResult {
            title: url.into(),
            url: url.into(),
            summary: None,
        }
    }

    #[test]
    fn filter_matches_domains_and_subdomains() {
        let mut results = vec![
            hit("https://docs.example.com/a"),
            hit("https://other.org/b"),
            hit("https://example.com/c"),
        ];
        let filter = SearchFilter {
            domains: vec!["example.com".into()],
        };
        assert_eq!(filter.apply(&mut results), 1);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].url, "https://docs.example.com/a");
        assert!(SearchFilter::default().domains.is_empty());
    }

    #[test]
    fn empty_filter_keeps_everything() {
        let mut results = vec![hit("https://a.example"), hit("https://b.org")];
        assert_eq!(SearchFilter::default().apply(&mut results), 0);
    }

    #[test]
    fn payload_tolerates_cached_entries_without_answer() {
        let payload: SearchPayload = serde_json::from_str(r#"{"results":[]}"#).unwrap();
        assert!(payload.answer.is_none());
        assert!(payload.results.is_empty());
    }
}
