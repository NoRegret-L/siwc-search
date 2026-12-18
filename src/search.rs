//! Shared search use case. CLI and MCP only adapt input/output.
use anyhow::{bail, Context, Result};

use crate::cache::{Cache, CacheMode, Cached};
use crate::config::Config;
use crate::model::{SearchFilter, SearchPayload, SearchResult};
use crate::{openai, usage};

const OPENAI_REQUIRED: &str =
    "ChatGPT search requires local Sign in with ChatGPT authorization: run siwc-search openai login";

#[derive(Debug)]
pub struct Request {
    pub query: String,
    pub count: u8,
    pub filter: SearchFilter,
    pub mode: CacheMode,
    pub model: Option<String>,
}

impl Request {
    fn validate(&self) -> Result<()> {
        if self.query.trim().is_empty() {
            bail!("query is required");
        }
        if !(10..=50).contains(&self.count) {
            bail!("count must be between 10 and 50");
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Outcome {
    pub answer: Option<String>,
    pub results: Vec<SearchResult>,
    pub from_cache: bool,
    pub wrote_cache: bool,
    pub filtered: usize,
}

pub async fn execute(config: &Config, request: Request) -> Result<Outcome> {
    request.validate()?;
    let cache = Cache::from_config(config);
    let query = request.query.clone();
    let model = request.model.clone();
    let mode = request.mode;
    let result = tokio::task::spawn_blocking(move || {
        openai::search(&query, model.as_deref(), cache.as_ref(), mode)
    })
    .await
    .context(OPENAI_REQUIRED)?
    .context(OPENAI_REQUIRED)?;
    finish(config, &request, Ok(result))
}

fn finish(
    config: &Config,
    request: &Request,
    result: Result<Cached<SearchPayload>>,
) -> Result<Outcome> {
    usage::record(
        config,
        usage::KIND_SEARCH,
        result.is_ok(),
        matches!(&result, Ok(outcome) if outcome.from_cache),
    );
    let outcome = result?;
    let mut payload = outcome.value;
    let filtered = request.filter.apply(&mut payload.results);
    payload.results.truncate(usize::from(request.count));
    Ok(Outcome {
        answer: payload.answer,
        results: payload.results,
        from_cache: outcome.from_cache,
        wrote_cache: outcome.wrote_cache,
        filtered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        Request {
            query: "test".into(),
            count: 25,
            filter: SearchFilter::default(),
            mode: CacheMode::NoCache,
            model: None,
        }
    }

    #[test]
    fn validate_accepts_defaults_and_rejects_bad_input() {
        assert!(request().validate().is_ok());
        let mut r = request();
        r.query = "  ".into();
        assert!(r.validate().is_err());
        let mut r = request();
        r.count = 9;
        assert!(r.validate().is_err());
        let mut r = request();
        r.count = 0;
        assert!(r.validate().is_err());
        let mut r = request();
        r.count = 51;
        assert!(r.validate().is_err());
    }

    #[test]
    fn finish_applies_filter_and_count() {
        let mut config = Config::default();
        config.usage.enabled = false;
        let mut r = request();
        r.count = 1;
        r.filter.domains = vec!["example.com".into()];
        let cached = Cached {
            value: SearchPayload {
                answer: Some("answer".into()),
                results: vec![
                    crate::model::SearchResult {
                        title: "a".into(),
                        url: "https://example.com/a".into(),
                        summary: None,
                    },
                    crate::model::SearchResult {
                        title: "b".into(),
                        url: "https://other.org/b".into(),
                        summary: None,
                    },
                ],
            },
            from_cache: true,
            wrote_cache: false,
        };
        let outcome = finish(&config, &r, Ok(cached)).unwrap();
        assert_eq!(outcome.results.len(), 1);
        assert_eq!(outcome.answer.as_deref(), Some("answer"));
        assert_eq!(outcome.filtered, 1);
        assert!(outcome.from_cache);
    }

    #[test]
    fn openai_hint_is_actionable() {
        assert!(OPENAI_REQUIRED.contains("siwc-search openai login"));
    }
}
