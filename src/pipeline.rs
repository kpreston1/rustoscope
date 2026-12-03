//! Loads a PR end to end: metadata from `gh`, commits from `git`, and a line
//! diff for every changed file.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};

use crate::diff::{self, DEFAULT_CONTEXT, TextDiffResult};
use crate::fetch::blob::BlobReader;
use crate::fetch::gh::{Gh, PrRef};
use crate::fetch::git::Git;
use crate::filter::PathFilter;
use crate::model::{ChangedFile, ExcludedFile, Hunk, LoadStats, PrCommit, PrInfo, PrSnapshot};

#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// Any path inside the repository.
    pub repo: PathBuf,
    pub pr: PrRef,
    /// Remote that hosts the PR (usually `origin`).
    pub remote: String,
    /// `gh` executable.
    pub gh: PathBuf,
    /// Changed files matching these patterns are left out of review. They are
    /// listed in `PrSnapshot::excluded` and never read or diffed.
    pub exclude: PathFilter,
}

/// Base and head text of one changed file plus its hunks. Binary files and
/// submodules have no text.
#[derive(Debug, Clone, Default)]
pub struct FileContents {
    pub old: Option<String>,
    pub new: Option<String>,
    pub hunks: Vec<Hunk>,
}

/// A loaded PR. `files[i]` holds the contents for `snapshot.files[i]`.
#[derive(Debug, Clone)]
pub struct LoadedPr {
    pub snapshot: PrSnapshot,
    pub files: Vec<FileContents>,
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn into_text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

pub fn load_pr(opts: &LoadOptions) -> Result<LoadedPr> {
    let started = Instant::now();
    let git = Git::discover(&opts.repo)?;

    let t = Instant::now();
    let gh_pr = Gh::new(&opts.gh).pr_view(git.root(), &opts.pr)?;
    let metadata_ms = millis(t);

    let t = Instant::now();
    let n = gh_pr.number;
    let head_sha = gh_pr.head_ref_oid.clone();
    let base_sha = gh_pr
        .base_ref_oid
        .clone()
        .context("`gh` did not report the PR's base SHA")?;
    let fetched = !(git.has_commit(&head_sha) && git.has_commit(&base_sha));
    if fetched {
        git.fetch(
            &opts.remote,
            &[
                format!("+refs/pull/{n}/head:refs/rustoscope/pr/{n}/head"),
                format!(
                    "+refs/heads/{}:refs/rustoscope/pr/{n}/base",
                    gh_pr.base_ref_name
                ),
            ],
        )?;
    }
    for sha in [&head_sha, &base_sha] {
        if !git.has_commit(sha) {
            bail!(
                "commit {sha} is still missing after fetching PR #{n} from `{}`; \
                 the PR may have been force-pushed since `gh` read it, so try again",
                opts.remote
            );
        }
    }
    let fetch_ms = millis(t);

    let t = Instant::now();
    let merge_base = git.merge_base(&base_sha, &head_sha)?;
    let changes = git.changed_files(&merge_base, &head_sha)?;
    let mut blobs = BlobReader::open(git.root())?;
    let mut read = |sha: Option<&str>, path: &str| -> Result<Option<Vec<u8>>> {
        match sha {
            Some(sha) => blobs
                .read(sha)
                .with_context(|| format!("reading {path} ({sha})")),
            None => Ok(None),
        }
    };

    let mut files = Vec::with_capacity(changes.len());
    let mut contents = Vec::with_capacity(changes.len());
    let mut excluded = Vec::new();
    for change in changes {
        if opts.exclude.is_excluded(&change.path) {
            excluded.push(ExcludedFile {
                path: change.path,
                status: change.status,
            });
            continue;
        }
        let old_path = change.old_path.as_deref().unwrap_or(&change.path);
        let (old, new) = if change.submodule {
            (None, None)
        } else {
            (
                read(change.old_blob.as_deref(), old_path)?,
                read(change.new_blob.as_deref(), &change.path)?,
            )
        };
        let binary = change.submodule
            || old.as_deref().is_some_and(diff::is_binary)
            || new.as_deref().is_some_and(diff::is_binary);

        let (file_contents, result) = if binary {
            (FileContents::default(), TextDiffResult::default())
        } else {
            let old = old.map(into_text);
            let new = new.map(into_text);
            let result = diff::diff_text(
                old.as_deref().unwrap_or(""),
                new.as_deref().unwrap_or(""),
                DEFAULT_CONTEXT,
            );
            (
                FileContents {
                    old,
                    new,
                    hunks: Vec::new(),
                },
                result,
            )
        };

        files.push(ChangedFile {
            path: change.path,
            old_path: change.old_path,
            status: change.status,
            old_blob: change.old_blob,
            new_blob: change.new_blob,
            binary,
            additions: result.additions,
            deletions: result.deletions,
        });
        contents.push(FileContents {
            hunks: result.hunks,
            ..file_contents
        });
    }
    let diff_ms = millis(t);

    let pr = PrInfo {
        number: gh_pr.number,
        title: gh_pr.title,
        url: gh_pr.url,
        author: gh_pr
            .author
            .map(|a| a.login)
            .unwrap_or_else(|| "ghost".to_owned()),
        base_ref: gh_pr.base_ref_name,
        head_ref: gh_pr.head_ref_name,
        base_sha,
        head_sha,
        merge_base_sha: merge_base,
        commits: gh_pr
            .commits
            .into_iter()
            .map(|c| PrCommit {
                sha: c.oid,
                headline: c.message_headline,
                committed_at: c.committed_date,
            })
            .collect(),
    };

    Ok(LoadedPr {
        snapshot: PrSnapshot {
            pr,
            files,
            excluded,
            exclude_patterns: opts.exclude.patterns().to_vec(),
            stats: LoadStats {
                fetched,
                metadata_ms,
                fetch_ms,
                diff_ms,
                total_ms: millis(started),
            },
        },
        files: contents,
    })
}
