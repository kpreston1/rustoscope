use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::{PathFilter, TEST_PATTERNS};
use rustoscope::model::{NodeState, Severity};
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
    /// Leave changed files matching GLOB out of the review. Repeatable.
    /// Without a `/` the pattern matches file names in any directory
    /// (`*_test.go`); with one it matches the repo path (`app/gen/**`).
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,
    /// Leave out test files: *_test.go, testdata/, *.test.ts, *.spec.ts,
    /// __tests__/, Rust tests/ directories, and similar, plus Rust
    /// `#[cfg(test)]` modules inside normal files.
    #[arg(long)]
    no_tests: bool,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Serve(args) => serve(args),
    }
}

fn serve(args: ServeArgs) -> Result<()> {
    let mut exclude = PathFilter::new(&args.exclude)?;
    if args.no_tests {
        for pattern in TEST_PATTERNS {
            exclude.add(pattern)?;
        }
    }
    let loaded = load_pr(&LoadOptions {
        repo: args.repo,
        pr: args.pr,
        remote: args.remote,
        gh: args.gh,
        exclude,
        skip_test_code: args.no_tests,
    })?;

    // The server and graph UI land in later milestones; for now print the
    // loaded PR summary so the fetch + diff stage can be inspected.
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &loaded.snapshot)?;
    writeln!(stdout)?;

    let s = &loaded.snapshot;
    let excluded = match s.excluded.len() {
        0 => String::new(),
        n => format!(", {n} excluded"),
    };
    let count = |state: NodeState| {
        s.nodes
            .iter()
            .filter(|n| !n.context && n.state == state)
            .count()
    };
    let severity = |sev: Severity| s.signals.iter().filter(|g| g.severity == sev).count();
    eprintln!(
        "rustoscope: loaded PR #{} ({} files, +{} -{}{excluded}) in {} ms.\n\
         declarations: {} added, {} removed, {} modified, {} unchanged (parse {} ms).\n\
         calls: {} edges, {} callers in {} unchanged files (scan {} ms, resolve {} ms).\n\
         signals: {} high, {} medium, {} low.\n\
         The review UI is not built yet; printed the PR summary as JSON.",
        s.pr.number,
        s.files.len(),
        s.files.iter().map(|f| f.additions).sum::<u32>(),
        s.files.iter().map(|f| f.deletions).sum::<u32>(),
        s.stats.total_ms,
        count(NodeState::Added),
        count(NodeState::Removed),
        count(NodeState::Modified),
        count(NodeState::Unchanged),
        s.stats.parse_ms,
        s.edges.len(),
        s.nodes.iter().filter(|n| n.context).count(),
        s.stats.context_files,
        s.stats.scan_ms,
        s.stats.resolve_ms,
        severity(Severity::High),
        severity(Severity::Medium),
        severity(Severity::Low),
    );
    for signal in &s.signals {
        eprintln!("  [{:?}] {}", signal.severity, signal.message);
    }
    Ok(())
}
