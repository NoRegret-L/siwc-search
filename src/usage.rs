//! Local usage log: one JSON line per search, for awareness.
//! Append-only; recording and reading problems never fail a request.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::Config;

pub const KIND_SEARCH: &str = "search";

#[derive(Debug, Serialize, Deserialize)]
pub struct Event {
    pub ts: u64,
    pub kind: String,
    pub ok: bool,
    #[serde(default)]
    pub cached: bool,
}

pub fn path() -> Result<PathBuf> {
    Ok(dirs::data_dir()
        .context("cannot locate the platform data directory")?
        .join("siwc-search")
        .join("usage.jsonl"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Record one search. Silent on any failure; honors `[usage] enabled = false`.
pub fn record(config: &Config, kind: &str, ok: bool, cached: bool) {
    if !config.usage.enabled {
        return;
    }
    let Ok(path) = path() else {
        return;
    };
    let event = Event {
        ts: now_secs(),
        kind: kind.to_string(),
        ok,
        cached,
    };
    let _ = append(&path, &event);
}

fn append(path: &Path, event: &Event) -> Result<()> {
    use std::io::Write;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    file.write_all(line.as_bytes())?;
    Ok(())
}

/// Inclusive lower / exclusive upper bound on event timestamps.
#[derive(Debug, Clone, Copy, Default)]
pub struct TimeFilter {
    pub since: Option<u64>,
    pub until: Option<u64>,
}

impl TimeFilter {
    pub fn from_args(since: Option<&str>, until: Option<&str>, last: Option<&str>) -> Result<Self> {
        if last.is_some() && (since.is_some() || until.is_some()) {
            bail!("--last cannot be combined with --since or --until");
        }
        let mut filter = Self::default();
        if let Some(value) = last {
            filter.since = Some(now_secs().saturating_sub(parse_period(value)?));
        }
        if let Some(value) = since {
            filter.since = Some(parse_date(value)?);
        }
        if let Some(value) = until {
            let start = parse_date(value)?;
            filter.until = Some(start + 86_400);
        }
        Ok(filter)
    }

    fn matches(&self, ts: u64) -> bool {
        self.since.is_none_or(|since| ts >= since) && self.until.is_none_or(|until| ts < until)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum GroupBy {
    Day,
    Week,
    Month,
}

impl GroupBy {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "day" => Ok(Self::Day),
            "week" => Ok(Self::Week),
            "month" => Ok(Self::Month),
            other => bail!("invalid group_by '{other}'; expected day, week or month"),
        }
    }

    fn bucket(self, ts: u64) -> String {
        format_date(ts, self)
    }
}

fn parse_date(value: &str) -> Result<u64> {
    let parts: Vec<_> = value.split('-').collect();
    if parts.len() != 3 {
        bail!("invalid date '{value}'; expected YYYY-MM-DD");
    }
    let year: i64 = parts[0].parse().context("invalid year")?;
    let month: u32 = parts[1].parse().context("invalid month")?;
    let day: u32 = parts[2].parse().context("invalid day")?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        bail!("invalid date '{value}'");
    }
    let days = days_from_civil(year, month, day);
    Ok(days.saturating_mul(86_400) as u64)
}

fn parse_period(value: &str) -> Result<u64> {
    let (amount, unit) = value.split_at(value.len().saturating_sub(1));
    let amount: u64 = amount.parse().context("invalid period amount")?;
    let seconds = match unit {
        "d" => 86_400,
        "w" => 604_800,
        "m" => 2_592_000,
        "y" => 31_536_000,
        other => bail!("invalid period unit '{other}'; expected d, w, m or y"),
    };
    amount.checked_mul(seconds).context("period is too large")
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = i64::from(month) + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn format_date(ts: u64, group: GroupBy) -> String {
    let days = (ts / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    let date = format!("{year:04}-{month:02}-{day:02}");
    match group {
        GroupBy::Day => date,
        GroupBy::Week => {
            let week = days.div_euclid(7);
            format!("{date} (week {week})")
        }
        GroupBy::Month => date[..7].to_string(),
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub total: usize,
    pub ok: usize,
    pub cached: usize,
}

impl Summary {
    fn add(&mut self, event: &Event) {
        self.total += 1;
        if event.ok {
            self.ok += 1;
            if event.cached {
                self.cached += 1;
            }
        }
    }
}

fn events() -> Vec<Event> {
    let Ok(text) = std::fs::read_to_string(path().unwrap_or_default()) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

pub fn summarize_filtered(filter: TimeFilter) -> Summary {
    let mut summary = Summary::default();
    for event in events() {
        if filter.matches(event.ts) {
            summary.add(&event);
        }
    }
    summary
}

pub fn summarize_by(filter: TimeFilter, group: GroupBy) -> BTreeMap<String, Summary> {
    let mut buckets: BTreeMap<String, Summary> = BTreeMap::new();
    for event in events() {
        if filter.matches(event.ts) {
            buckets
                .entry(group.bucket(event.ts))
                .or_default()
                .add(&event);
        }
    }
    buckets
}

pub fn render(summary: &Summary, json: bool) -> Result<String> {
    if json {
        return Ok(format!("{}\n", serde_json::to_string_pretty(summary)?));
    }
    let live = summary.ok.saturating_sub(summary.cached);
    Ok(format!(
        "total: {}\nsuccessful: {}\n  cached: {}\n  live: {}\n",
        summary.total, summary.ok, summary.cached, live
    ))
}

pub fn render_buckets(buckets: &BTreeMap<String, Summary>, json: bool) -> Result<String> {
    if json {
        return Ok(format!("{}\n", serde_json::to_string_pretty(buckets)?));
    }
    let mut out = String::new();
    for (bucket, summary) in buckets {
        out.push_str(&format!(
            "{bucket}\ttotal={} ok={} cached={}\n",
            summary.total, summary.ok, summary.cached
        ));
    }
    if out.is_empty() {
        out.push_str("no usage events\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_date_round_trips() {
        let ts = parse_date("2026-06-01").unwrap();
        assert_eq!(ts / 86_400, days_from_civil(2026, 6, 1) as u64);
    }

    #[test]
    fn parse_period_supports_fixed_units() {
        assert_eq!(parse_period("30d").unwrap(), 30 * 86_400);
        assert_eq!(parse_period("4w").unwrap(), 4 * 604_800);
        assert!(parse_period("1x").is_err());
    }

    #[test]
    fn time_filter_is_inclusive_at_start_and_exclusive_at_end() {
        let filter = TimeFilter {
            since: Some(100),
            until: Some(200),
        };
        assert!(!filter.matches(99));
        assert!(filter.matches(100));
        assert!(filter.matches(199));
        assert!(!filter.matches(200));
    }

    #[test]
    fn summarize_counts_events() {
        let mut summary = Summary::default();
        summary.add(&Event {
            ts: 1,
            kind: KIND_SEARCH.into(),
            ok: true,
            cached: false,
        });
        summary.add(&Event {
            ts: 2,
            kind: KIND_SEARCH.into(),
            ok: true,
            cached: true,
        });
        summary.add(&Event {
            ts: 3,
            kind: KIND_SEARCH.into(),
            ok: false,
            cached: false,
        });
        assert_eq!(summary.total, 3);
        assert_eq!(summary.ok, 2);
        assert_eq!(summary.cached, 1);
    }
}
