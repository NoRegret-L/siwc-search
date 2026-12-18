use std::path::PathBuf;

use clap::{Parser, Subcommand};
use clap_complete::Shell;

#[derive(Debug, Parser)]
#[command(name = "siwc-search", version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run as an MCP server over stdio
    Mcp,

    /// Search the web through ChatGPT native web search
    Search {
        /// OpenAI model ID (default: gpt-6.2-sol; override with SIWC_SEARCH_MODEL)
        #[arg(long)]
        model: Option<String>,

        /// Query text; reads from stdin when omitted and stdin is piped
        query: Option<String>,

        /// Maximum results (10-50); defaults to config.default_count
        #[arg(short, long, value_parser = clap::value_parser!(u8).range(10..=50))]
        count: Option<u8>,

        /// Keep only results from this domain (repeatable; matches subdomains)
        #[arg(long, value_name = "DOMAIN")]
        domain: Vec<String>,

        /// Per-result character cap for summaries; defaults to config.default_max_chars
        #[arg(long)]
        max_chars: Option<usize>,

        /// Print the structured {answer, results} JSON instead of a detailed Markdown answer
        #[arg(long)]
        json: bool,

        /// Bypass the local cache for this request
        #[arg(long)]
        no_cache: bool,

        /// Force a fresh request and overwrite the cached entry
        #[arg(long, conflicts_with = "no_cache")]
        refresh: bool,

        /// Write the output to this file instead of stdout
        #[arg(short, long, value_name = "PATH")]
        output: Option<PathBuf>,
    },

    /// Manage ChatGPT subscription authorization and models
    Openai {
        #[command(subcommand)]
        command: OpenaiCommand,
    },

    /// Manage the local response cache
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },

    /// Show local search usage statistics
    Usage {
        /// Print the structured JSON payload instead of a human-readable summary
        #[arg(long)]
        json: bool,
        /// Only include events on or after this UTC date (YYYY-MM-DD)
        #[arg(long, value_name = "YYYY-MM-DD", conflicts_with = "last")]
        since: Option<String>,
        /// Only include events on or before this UTC date (inclusive)
        #[arg(long, value_name = "YYYY-MM-DD", conflicts_with = "last")]
        until: Option<String>,
        /// Only include the last N days/weeks/months/years (e.g. 30d, 4w, 6m, 1y)
        #[arg(long, value_name = "PERIOD", conflicts_with_all = ["since", "until"])]
        last: Option<String>,
        /// Group results by day, week or month
        #[arg(long, value_parser = ["day", "week", "month"])]
        group_by: Option<String>,
    },

    /// Print shell completions to stdout
    Completions {
        /// Shell to generate completions for
        shell: Shell,
    },

    /// Manage configuration
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },

    /// Diagnose configuration, authorization and connectivity
    Doctor,
}

#[derive(Debug, Subcommand)]
pub enum OpenaiCommand {
    /// Sign in with ChatGPT in a browser
    Login,
    /// Show local account IDs and plan authorization
    Status,
    /// List models available to the selected account
    Models,
    /// Sign out locally
    Logout,
}

#[derive(Debug, Subcommand)]
pub enum CacheCommand {
    /// Show entry count, size on disk and expiry status
    Stats,
    /// Delete all cached entries
    Clear,
    /// Print the cache directory path
    Path,
    /// List cached requests, optionally filtered by a keyword
    List {
        /// Case-insensitive substring matched against the cached query or URL
        keyword: Option<String>,
    },
    /// Show the cached response payload of entries matching a keyword
    Show {
        /// Case-insensitive substring matched against the cached query or URL
        keyword: String,
        /// Character cap for each entry's payload preview
        #[arg(long, default_value_t = 2_000)]
        max_chars: usize,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Show paths and the effective configuration
    Show,
    /// Print the configuration file path
    Path,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_defaults_leave_count_and_max_chars_unset() {
        let cli = Cli::try_parse_from(["siwc-search", "search", "test"]).unwrap();
        let Command::Search {
            count, max_chars, ..
        } = cli.command
        else {
            panic!("expected search command");
        };
        assert_eq!(count, None);
        assert_eq!(max_chars, None);
    }

    #[test]
    fn search_options_parse() {
        let cli = Cli::try_parse_from([
            "siwc-search",
            "search",
            "test",
            "--count",
            "25",
            "--domain",
            "example.com",
            "--json",
        ])
        .unwrap();
        let Command::Search {
            count,
            domain,
            json,
            ..
        } = cli.command
        else {
            panic!("expected search command");
        };
        assert_eq!(count, Some(25));
        assert_eq!(domain, ["example.com"]);
        assert!(json);
    }

    #[test]
    fn count_below_ten_is_rejected() {
        assert!(Cli::try_parse_from(["siwc-search", "search", "test", "--count", "9"]).is_err());
    }
}
