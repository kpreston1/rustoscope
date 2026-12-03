use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use rustoscope::fetch::gh::PrRef;
use rustoscope::pipeline::{LoadOptions, load_pr};

#[derive(Parser)]
#[command(
    name = "rustoscope",
    version,
    about = "Review pull requests as a graph of changed code"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Load a pull request and serve the review UI.
    Serve(ServeArgs),
}

#[derive(Args)]
struct ServeArgs {
    /// PR number (123) or URL (https://github.com/owner/repo/pull/123).
    pr: PrRef,
    /// Path inside the git repository the PR belongs to.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Git remote that hosts the PR.
    #[arg(long, default_value = "origin")]
    remote: String,
    /// `gh` executable to use.
    #[arg(long, env = "RUSTOSCOPE_GH", default_value = "gh")]
    gh: PathBuf,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Serve(args) => serve(args),
    }
}

fn serve(args: ServeArgs) -> Result<()> {
    let loaded = load_pr(&LoadOptions {
        repo: args.repo,
        pr: args.pr,
        remote: args.remote,
        gh: args.gh,
    })?;

    // The server and graph UI land in later milestones; for now print the
    // loaded PR summary so the fetch + diff stage can be inspected.
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &loaded.snapshot)?;
    writeln!(stdout)?;

    let s = &loaded.snapshot;
    eprintln!(
        "rustoscope: loaded PR #{} ({} files, +{} -{}) in {} ms. The review UI is not built yet; printed the PR summary as JSON.",
        s.pr.number,
        s.files.len(),
        s.files.iter().map(|f| f.additions).sum::<u32>(),
        s.files.iter().map(|f| f.deletions).sum::<u32>(),
        s.stats.total_ms,
    );
    Ok(())
}
