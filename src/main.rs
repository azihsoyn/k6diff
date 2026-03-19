mod diff;
mod formatter;
mod json_parser;
mod parser;
mod types;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

use crate::types::K6Result;

#[derive(Parser)]
#[command(name = "k6diff", version, about = "CLI tool to parse and diff k6 performance test results")]
struct Cli {
    /// Base (before) k6 output file
    base: Option<PathBuf>,

    /// Target (after) k6 output file
    target: Option<PathBuf>,

    /// Only show changes above this percentage threshold
    #[arg(short = 't', long, default_value = "0.0")]
    threshold: f64,

    /// Output format: text, json
    #[arg(short, long, default_value = "text")]
    format: String,

    /// Output file (stdout if not specified)
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Show all metrics in detail
    #[arg(short, long)]
    verbose: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Parse a k6 output file and convert to another format (text, json, tsv)
    Parse {
        /// Input k6 output file (text or JSON from handleSummary)
        input: PathBuf,

        /// Output format: text, json, tsv
        #[arg(short, long, default_value = "text")]
        format: String,

        /// Output file (stdout if not specified)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

/// Auto-detect format and parse k6 output
fn load_k6_result(path: &PathBuf) -> Result<K6Result> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let trimmed = content.trim_start();
    if trimmed.starts_with('{') {
        json_parser::parse_k6_json(&content)
            .with_context(|| format!("Failed to parse JSON from {}", path.display()))
    } else {
        parser::parse_k6_output(&content)
            .with_context(|| format!("Failed to parse text from {}", path.display()))
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    // Subcommand takes priority
    if let Some(command) = cli.command {
        return match command {
            Commands::Parse {
                input,
                format,
                output,
            } => {
                let result = load_k6_result(&input)?;
                let fmt = formatter::OutputFormat::from_str(&format)?;
                let formatted = formatter::format_result(&result, &fmt)?;
                write_output(&formatted, output.as_ref())
            }
        };
    }

    // Default: diff two files
    let base = cli
        .base
        .ok_or_else(|| anyhow::anyhow!("Usage: k6diff <base> <target>\n\nFor more info, run k6diff --help"))?;
    let target = cli
        .target
        .ok_or_else(|| anyhow::anyhow!("Usage: k6diff <base> <target>\n\nFor more info, run k6diff --help"))?;

    let base_result = load_k6_result(&base)?;
    let target_result = load_k6_result(&target)?;

    let output_str = match cli.format.as_str() {
        "json" => {
            let diff_data = serde_json::json!({
                "base": base_result,
                "target": target_result,
            });
            serde_json::to_string_pretty(&diff_data)?
        }
        _ if cli.verbose => {
            diff::diff_results_verbose(&base_result, &target_result, cli.threshold)?
        }
        _ => diff::diff_results(&base_result, &target_result, cli.threshold)?,
    };

    write_output(&output_str, cli.output.as_ref())
}

fn write_output(content: &str, output: Option<&PathBuf>) -> Result<()> {
    match output {
        Some(path) => {
            std::fs::write(path, content)
                .with_context(|| format!("Failed to write {}", path.display()))?;
            eprintln!("Written to {}", path.display());
        }
        None => {
            print!("{}", content);
        }
    }
    Ok(())
}
