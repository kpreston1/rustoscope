use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use rustoscope::fetch::gh::PrRef;
use rustoscope::filter::{PathFilter, TEST_PATTERNS};
use rustoscope::model::{NodeState, PrSnapshot, Severity};
use rustoscope::pipeline::{LoadOptions, LoadedPr, load_pr};
use rustoscope::server;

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
    /// Load a pull request and open the review UI in the browser.
    Serve(ServeArgs),
    /// Load a pull request and print its graph as JSON (for scripts).
    Load(LoadArgs),
}

#[derive(Args)]
struct LoadArgs {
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

#[derive(Args)]
struct ServeArgs {
    #[command(flatten)]
    load: LoadArgs,
    /// Port on 127.0.0.1 (0 picks a free one).
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Print the URL instead of opening a browser.
    #[arg(long)]
    no_open: bool,
    /// Editor command for "open in editor", with {file} and {line}
    /// placeholders, e.g. "zed {file}:{line}". Default: `code -g` if
    /// installed, else the OS opener.
    #[arg(long, env = "RUSTOSCOPE_EDITOR")]
    editor: Option<String>,
    /// Where review marks are saved. Default: the platform data folder
    /// (e.g. ~/Library/Application Support/rustoscope on macOS).
    #[arg(long, env = "RUSTOSCOPE_DATA_DIR")]
    data_dir: Option<PathBuf>,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Serve(args) => serve(args),
        Command::Load(args) => {
            let loaded = load(args)?;
            let mut stdout = std::io::stdout().lock();
            serde_json::to_writer_pretty(&mut stdout, &loaded.snapshot)?;
            writeln!(stdout)?;
            Ok(())
        }
    }
}

fn load(args: LoadArgs) -> Result<LoadedPr> {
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
    summarize(&loaded.snapshot);
    Ok(loaded)
}

fn serve(args: ServeArgs) -> Result<()> {
    let loaded = load(args.load)?;
    let number = loaded.snapshot.pr.number;
    let runtime = tokio::runtime::Runtime::new().context("starting the async runtime")?;
    runtime.block_on(async {
        let data_dir = args.data_dir.or_else(|| {
            directories::ProjectDirs::from("", "", "rustoscope").map(|d| d.data_dir().to_path_buf())
        });
        if data_dir.is_none() {
            eprintln!("rustoscope: no data folder found; review marks last only until exit");
        }
        let options = server::ServeOptions {
            port: args.port,
            editor: args.editor,
            data_dir,
        };
        let running = server::start(loaded, options).await?;
        let url = running.url();
        eprintln!("rustoscope: reviewing PR #{number} at {url}\n(Ctrl-C to stop)");
        if !args.no_open
            && let Err(e) = open::that_detached(&url)
        {
            eprintln!("rustoscope: could not open a browser ({e}); open the URL above");
        }
        running
            .handle
            .await
            .context("server task failed")?
            .context("server error")
    })
}

fn summarize(s: &PrSnapshot) {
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
         signals: {} high, {} medium, {} low.",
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
    // Signals are sorted most severe first; the UI lists all of them.
    const SHOWN: usize = 10;
    for signal in s.signals.iter().take(SHOWN) {
        eprintln!("  [{:?}] {}", signal.severity, signal.message);
    }
    if s.signals.len() > SHOWN {
        eprintln!("  ... and {} more in the UI", s.signals.len() - SHOWN);
    }
}
