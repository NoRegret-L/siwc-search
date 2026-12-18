mod cache;
mod cli;
mod commands;
mod config;
mod mcp;
mod model;
mod openai;
mod output;
mod search;
mod usage;

use clap::Parser;

use cli::{Cli, Command};

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let code = match dispatch(cli.command).await {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            1
        }
    };
    std::process::exit(code);
}

async fn dispatch(command: Command) -> anyhow::Result<i32> {
    match command {
        Command::Mcp => {
            mcp::run().await?;
            Ok(0)
        }
        Command::Search {
            model,
            query,
            count,
            domain,
            max_chars,
            json,
            no_cache,
            refresh,
            output,
        } => {
            commands::search(
                model, query, count, domain, max_chars, json, no_cache, refresh, output,
            )
            .await
        }
        Command::Openai { command } => openai::command(command).await,
        Command::Cache { command } => commands::cache_command(&command),
        Command::Usage {
            json,
            since,
            until,
            last,
            group_by,
        } => commands::usage_command(
            json,
            since.as_deref(),
            until.as_deref(),
            last.as_deref(),
            group_by.as_deref(),
        ),
        Command::Completions { shell } => commands::completions(shell),
        Command::Config { command } => match command {
            cli::ConfigCommand::Show => commands::show_config(),
            cli::ConfigCommand::Path => commands::config_paths(),
        },
        Command::Doctor => commands::doctor().await,
    }
}
