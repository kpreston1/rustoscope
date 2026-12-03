//! Types shared between the pipeline, the JSON API and (later) the frontend.
//!
//! Milestone (a) only defines PR metadata, changed files and diff hunks. The
//! graph types (`Node`, `Edge`, `Signal`) arrive with milestones (b) and (c).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrInfo {
    pub number: u32,
    pub title: String,
    pub url: String,
    pub author: String,
    pub base_ref: String,
    pub head_ref: String,
    pub base_sha: String,
    pub head_sha: String,
    pub merge_base_sha: String,
    /// Commits on the PR as reported by `gh`. Revisions (pushes) for
    /// interdiff are derived from these in milestone (e).
    pub commits: Vec<PrCommit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCommit {
    pub sha: String,
    pub headline: String,
    pub committed_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileStatus {
    Added,
    Removed,
    Modified,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Path on the head side (or the base side for removed files).
    pub path: String,
    /// Previous path for renames.
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub old_blob: Option<String>,
    pub new_blob: Option<String>,
    /// True for binary files and submodules; these get no text diff.
    pub binary: bool,
    pub additions: u32,
    pub deletions: u32,
}

/// A changed file left out of review by an exclude pattern. Not read or diffed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedFile {
    pub path: String,
    pub status: FileStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffOp {
    Context,
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub op: DiffOp,
    /// 1-based line number on the base side, if the line exists there.
    pub old_line: Option<u32>,
    /// 1-based line number on the head side, if the line exists there.
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadStats {
    /// Whether `git fetch` had to run (false when both SHAs were local).
    pub fetched: bool,
    pub metadata_ms: u64,
    pub fetch_ms: u64,
    pub diff_ms: u64,
    pub total_ms: u64,
}

/// Everything known about a PR after milestone (a): metadata plus the list of
/// changed files with line counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrSnapshot {
    pub pr: PrInfo,
    /// Changed files under review.
    pub files: Vec<ChangedFile>,
    /// Changed files hidden by `exclude_patterns`.
    pub excluded: Vec<ExcludedFile>,
    pub exclude_patterns: Vec<String>,
    pub stats: LoadStats,
}
