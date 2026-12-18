//! Local response cache for ChatGPT web searches.
//!
//! Entries live under `<cache dir>/search/<fnv1a-key>.json` and store the
//! original request next to the response payload, so `cache list`/`cache show`
//! can find entries by keyword even when the exact request is not reproduced.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::Config;
use crate::model::SearchPayload;

pub const KIND_SEARCH: &str = "search";

#[derive(Debug, Clone)]
pub struct Cache {
    dir: PathBuf,
    ttl: Duration,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    created_at: u64,
    request: Value,
    payload: Value,
}

#[derive(Debug)]
pub struct Cached<T> {
    pub value: T,
    pub from_cache: bool,
    pub wrote_cache: bool,
}

/// How a call treats the local cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheMode {
    /// Read through the cache, writing misses.
    Normal,
    /// Bypass the cache entirely: no read, no write.
    NoCache,
    /// Skip the cache read, but overwrite the entry with the fresh response.
    Refresh,
}

impl CacheMode {
    pub fn from_flags(no_cache: bool, refresh: bool) -> Self {
        if no_cache {
            Self::NoCache
        } else if refresh {
            Self::Refresh
        } else {
            Self::Normal
        }
    }
}

impl Cache {
    pub fn new(dir: PathBuf, ttl_s: u64) -> Self {
        Self {
            dir,
            ttl: Duration::from_secs(ttl_s),
        }
    }

    /// Caching is opt-out: None when `[cache] enabled = false` or the cache
    /// directory cannot be located.
    pub fn from_config(config: &Config) -> Option<Self> {
        if !config.cache.enabled {
            return None;
        }
        config
            .cache
            .dir()
            .ok()
            .map(|dir| Self::new(dir, config.cache.ttl_s))
    }

    pub fn dir(&self) -> &PathBuf {
        &self.dir
    }

    fn entry_path(&self, kind: &str, key: &str) -> PathBuf {
        self.dir.join(kind).join(format!("{key}.json"))
    }

    fn put(&self, kind: &str, key: &str, request: Value, payload: &Value) -> bool {
        let path = self.entry_path(kind, key);
        let Some(parent) = path.parent() else {
            return false;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
        let entry = Entry {
            created_at: now_secs(),
            request,
            payload: payload.clone(),
        };
        match serde_json::to_string(&entry) {
            Ok(text) => std::fs::write(&path, text).is_ok(),
            Err(_) => false,
        }
    }

    fn is_expired(&self, entry: &Entry) -> bool {
        now_secs().saturating_sub(entry.created_at) > self.ttl.as_secs()
    }

    /// All entries, newest first, optionally filtered by a case-insensitive
    /// keyword matched against the stored request or payload.
    fn entries(&self) -> Vec<(String, Entry)> {
        let mut out = Vec::new();
        let Ok(dirs) = std::fs::read_dir(&self.dir) else {
            return out;
        };
        for kind in dirs.flatten() {
            let Ok(files) = std::fs::read_dir(kind.path()) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                    continue;
                }
                let key = file_name_without_ext(&path);
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if let Ok(entry) = serde_json::from_str::<Entry>(&text) {
                    out.push((key, entry));
                }
            }
        }
        out.sort_by(|a, b| b.1.created_at.cmp(&a.1.created_at));
        out
    }

    pub fn render_stats(&self) -> String {
        let entries = self.entries();
        let active = entries
            .iter()
            .filter(|(_, entry)| !self.is_expired(entry))
            .count();
        let expired = entries.len() - active;
        let mut bytes = 0u64;
        let Ok(kinds) = std::fs::read_dir(&self.dir) else {
            return format!(
                "entries: {active} active, {expired} expired\nsize: 0 bytes\ndir: {}\nttl: {}s\n",
                self.dir.display(),
                self.ttl.as_secs()
            );
        };
        for kind in kinds.flatten() {
            let Ok(files) = std::fs::read_dir(kind.path()) else {
                continue;
            };
            for file in files.flatten() {
                if let Ok(meta) = file.metadata() {
                    bytes += meta.len();
                }
            }
        }
        format!(
            "entries: {active} active, {expired} expired\nsize: {bytes} bytes\ndir: {}\nttl: {}s\n",
            self.dir.display(),
            self.ttl.as_secs()
        )
    }

    pub fn clear(&self) -> Result<usize> {
        let mut removed = 0;
        for (key, _) in self.entries() {
            let path = self.entry_path(KIND_SEARCH, &key);
            if path.exists() && std::fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn render_list(&self, keyword: Option<&str>) -> String {
        let mut out = String::new();
        for (_, entry) in self.entries() {
            let preview = entry.request.to_string();
            if let Some(keyword) = keyword {
                if !preview.to_lowercase().contains(&keyword.to_lowercase()) {
                    continue;
                }
            }
            let state = if self.is_expired(&entry) {
                "expired"
            } else {
                "active"
            };
            out.push_str(&format!("[{state}] {}\n", truncate(&preview, 120)));
        }
        if out.is_empty() {
            out.push_str("no cache entries\n");
        }
        out
    }

    pub fn render_show(&self, keyword: &str, max_chars: usize) -> String {
        let mut out = String::new();
        for (_, entry) in self.entries() {
            if !entry
                .request
                .to_string()
                .to_lowercase()
                .contains(&keyword.to_lowercase())
            {
                continue;
            }
            out.push_str(&format!("request: {}\n", entry.request));
            out.push_str(&format!(
                "payload: {}\n\n",
                truncate(&entry.payload.to_string(), max_chars)
            ));
        }
        if out.is_empty() {
            out.push_str("no matching cache entries\n");
        }
        out
    }
}

/// Search caches the unfiltered result array. Verify the full identity and
/// exact query on read, so even a hash collision cannot cross accounts.
pub fn search(
    cache: Option<&Cache>,
    account: &str,
    model: &str,
    query: &str,
    mode: CacheMode,
    fetch: impl FnOnce() -> Result<SearchPayload>,
) -> Result<Cached<SearchPayload>> {
    let cache = cache.filter(|_| mode != CacheMode::NoCache);
    let request = serde_json::json!({
        "account": account,
        "model": model,
        "query": query,
    });
    let key = fnv1a64(&request.to_string());
    if mode != CacheMode::Refresh {
        if let Some(cache) = cache {
            let path = cache.entry_path(KIND_SEARCH, &key);
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(entry) = serde_json::from_str::<Entry>(&text) {
                    if !cache.is_expired(&entry) && entry.request == request {
                        if let Ok(value) = serde_json::from_value(entry.payload) {
                            return Ok(Cached {
                                value,
                                from_cache: true,
                                wrote_cache: false,
                            });
                        }
                    }
                }
            }
        }
    }
    let value = fetch()?;
    let wrote_cache = cache.is_some_and(|cache| {
        serde_json::to_value(&value)
            .is_ok_and(|payload| cache.put(KIND_SEARCH, &key, request, &payload))
    });
    Ok(Cached {
        value,
        from_cache: false,
        wrote_cache,
    })
}

fn fnv1a64(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn file_name_without_ext(path: &std::path::Path) -> String {
    path.file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn truncate(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SearchResult;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn fnv1a64_is_stable() {
        assert_eq!(fnv1a64("abc"), "e71fa2190541574b");
    }

    #[test]
    fn search_cache_reads_back_and_checks_identity() {
        let dir =
            std::env::temp_dir().join(format!("siwc-search-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Cache::new(dir.clone(), 3600);
        let calls = AtomicUsize::new(0);
        let hit = || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(SearchPayload {
                answer: Some("answer".into()),
                results: vec![SearchResult {
                    title: "A".into(),
                    url: "https://a.example".into(),
                    summary: None,
                }],
            })
        };

        let first = search(
            Some(&cache),
            "acct",
            "model",
            "query",
            CacheMode::Normal,
            hit,
        )
        .unwrap();
        assert!(!first.from_cache);
        assert!(first.wrote_cache);
        let second = search(
            Some(&cache),
            "acct",
            "model",
            "query",
            CacheMode::Normal,
            hit,
        )
        .unwrap();
        assert!(second.from_cache);
        let other = search(
            Some(&cache),
            "acct",
            "model",
            "different",
            CacheMode::Normal,
            hit,
        )
        .unwrap();
        assert!(!other.from_cache);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let no_cache = search(None, "acct", "model", "query", CacheMode::NoCache, hit).unwrap();
        assert!(!no_cache.from_cache);
        assert!(!no_cache.wrote_cache);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
