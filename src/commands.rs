//! Implementations behind the CLI subcommands, kept out of main.rs.

use std::io::{IsTerminal, Read};
use std::path::PathBuf;

use anyhow::{bail, Context, Result};

use crate::cache::Cache;
use crate::cli::CacheCommand;
use crate::config::Config;
use crate::output::{self};
use crate::usage;

pub async fn search(
    model: Option<String>,
    query: Option<String>,
    count: Option<u8>,
    domain: Vec<String>,
    max_chars: Option<usize>,
    json: bool,
    no_cache: bool,
    refresh: bool,
    output: Option<PathBuf>,
) -> Result<i32> {
    let config = Config::load()?;
    let request = crate::search::Request {
        model,
        query: resolve_query(query)?,
        count: count.unwrap_or(config.default_count),
        filter: crate::model::SearchFilter { domains: domain },
        mode: crate::cache::CacheMode::from_flags(no_cache, refresh),
    };
    let outcome = crate::search::execute(&config, request).await?;
    if outcome.from_cache {
        eprintln!("cache hit");
    } else if refresh && outcome.wrote_cache {
        eprintln!("cache refreshed");
    }
    if outcome.filtered > 0 {
        eprintln!("filtered out {} result(s)", outcome.filtered);
    }
    let max_chars = max_chars.unwrap_or(config.default_max_chars);
    let payload = crate::model::SearchPayload {
        answer: outcome.answer,
        results: outcome.results,
    };
    let text = output::render_search(&payload, max_chars, json)?;
    output::emit(&text, output.as_deref())?;
    Ok(0)
}

pub fn cache_command(command: &CacheCommand) -> Result<i32> {
    let config = Config::load()?;
    // Cache management works even when caching is disabled in the config.
    let cache = Cache::new(config.cache.dir()?, config.cache.ttl_s);
    match command {
        CacheCommand::Stats => print!("{}", cache.render_stats()),
        CacheCommand::Clear => {
            let removed = cache.clear()?;
            println!("removed {removed} cache entries");
        }
        CacheCommand::Path => println!("{}", cache.dir().display()),
        CacheCommand::List { keyword } => print!("{}", cache.render_list(keyword.as_deref())),
        CacheCommand::Show { keyword, max_chars } => {
            print!("{}", cache.render_show(keyword, *max_chars))
        }
    }
    Ok(0)
}

pub fn usage_command(
    json: bool,
    since: Option<&str>,
    until: Option<&str>,
    last: Option<&str>,
    group_by: Option<&str>,
) -> Result<i32> {
    let filter = usage::TimeFilter::from_args(since, until, last)?;
    let text = match group_by {
        Some(value) => {
            let group = output::parse_group_by(value)?;
            output::render_usage_buckets(&usage::summarize_by(filter, group), json)?
        }
        None => output::render_usage(&usage::summarize_filtered(filter), json)?,
    };
    print!("{text}");
    Ok(0)
}

pub fn completions(shell: clap_complete::Shell) -> Result<i32> {
    use clap::CommandFactory;

    let mut command = crate::cli::Cli::command();
    clap_complete::generate(shell, &mut command, "siwc-search", &mut std::io::stdout());
    Ok(0)
}

pub fn config_paths() -> Result<i32> {
    println!("config: {}", Config::path()?.display());
    Ok(0)
}

pub fn show_config() -> Result<i32> {
    let config = Config::load()?;
    println!("config: {}", Config::path()?.display());
    println!("default_count: {}", config.default_count);
    println!("default_max_chars: {}", config.default_max_chars);
    println!(
        "cache: enabled={} ttl_s={} dir={}",
        config.cache.enabled,
        config.cache.ttl_s,
        display_path(config.cache.dir())
    );
    println!(
        "usage: enabled={} log={}",
        config.usage.enabled,
        display_path(usage::path())
    );
    Ok(0)
}

pub async fn doctor() -> Result<i32> {
    let config = Config::load()?;
    println!("config: {}", Config::path()?.display());
    match config.cache.dir() {
        Ok(dir) => println!(
            "cache dir: {} (enabled={}, ttl={}s)",
            dir.display(),
            config.cache.enabled,
            config.cache.ttl_s
        ),
        Err(err) => println!("cache dir: {err}"),
    }

    match crate::openai::command(crate::cli::OpenaiCommand::Status).await {
        Ok(_) => println!("authorization: ok"),
        Err(err) => {
            println!("authorization: {err}");
            return Ok(1);
        }
    }
    Ok(0)
}

fn display_path(path: Result<PathBuf>) -> String {
    path.map(|p| p.display().to_string())
        .unwrap_or_else(|_| "unavailable".to_string())
}

fn resolve_query(query: Option<String>) -> Result<String> {
    match query {
        Some(query) if !query.trim().is_empty() => Ok(query.trim().to_string()),
        _ if !std::io::stdin().is_terminal() => {
            let query = read_stdin()?.trim().to_string();
            if query.is_empty() {
                bail!("query is required (pass it as an argument or pipe it via stdin)");
            }
            Ok(query)
        }
        _ => bail!("query is required (pass it as an argument or pipe it via stdin)"),
    }
}

fn read_stdin() -> Result<String> {
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .context("failed to read from stdin")?;
    Ok(buf)
}
