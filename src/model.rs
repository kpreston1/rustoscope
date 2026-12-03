//! Types shared between the pipeline, the JSON API and the frontend.
//! Every type here is exported to TypeScript (`web/src/generated/`) by
//! ts-rs during `cargo test`; never edit the generated files by hand.
//!
//! PR metadata, changed files, diff hunks, declaration nodes, call edges and
//! review signals.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrCommit {
    pub sha: String,
    pub headline: String,
    pub committed_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum FileStatus {
    Added,
    Removed,
    Modified,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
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
    /// Language used to extract declarations; `None` means the file is shown
    /// at file level only (unsupported language, binary).
    pub lang: Option<LangId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum LangId {
    Go,
    TypeScript,
    Tsx,
    JavaScript,
    Rust,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum DeclKind {
    Function,
    Method,
    Class,
    Struct,
    Interface,
    Trait,
    Enum,
    Field,
    Property,
    TypeAlias,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum NodeState {
    Added,
    Removed,
    Modified,
    Unchanged,
}

/// Why a declaration counts as modified. A node can have several.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum ChangeReason {
    /// Parameters, receiver, modifiers or other parts of the declaration
    /// header changed.
    SignatureChanged,
    /// The declared return type changed (functions and methods).
    ReturnTypeChanged,
    /// The declared type changed (fields, properties, type aliases).
    TypeChanged,
    /// The body changed (ignoring whitespace-only edits). For classes,
    /// structs, interfaces and traits this means the parts that are not
    /// themselves members.
    BodyChanged,
    /// Same body, new name.
    Renamed { from: String },
    /// Same declaration, now in a different file.
    Moved { from: String },
}

/// Where a declaration sits on one side (base or head) of the PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeclSpan {
    pub path: String,
    pub start_byte: u32,
    pub end_byte: u32,
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    /// Declaration header with whitespace collapsed, e.g.
    /// `func Fetch(ctx context.Context, url string) ([]byte, error)`.
    pub signature: String,
    /// blake3 of the whitespace-normalised body, first 16 hex chars.
    pub body_hash: String,
}

/// A declaration the PR touches, or an unchanged one in a changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Node {
    /// Stable across loads: derived from language, scope, qualified name and
    /// kind.
    pub id: String,
    pub kind: DeclKind,
    pub lang: LangId,
    pub name: String,
    /// Name including its containers, e.g. `Server.Start` or
    /// `fetch::Client::get`.
    pub qualified_name: String,
    /// Containing class/struct/trait node, when it is in the graph.
    pub parent: Option<String>,
    /// Head path, or base path for removed declarations.
    pub file: String,
    pub state: NodeState,
    pub reasons: Vec<ChangeReason>,
    pub base: Option<DeclSpan>,
    pub head: Option<DeclSpan>,
    pub lines_added: u32,
    pub lines_removed: u32,
    /// True for declarations in files the PR does not change. They are in
    /// the graph only because they call changed code.
    pub context: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum Side {
    Base,
    Head,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum EdgeState {
    /// The call exists only on the head side.
    Added,
    /// The call exists only on the base side.
    Removed,
    Unchanged,
}

/// How sure the resolver is that a call goes to this target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum Confidence {
    /// Same scope, the caller's own type (`self`/`this`/receiver), an
    /// explicit import, or a `Type::method` path.
    Resolved,
    /// A guess: the only declaration in the repo with this name. Shown as
    /// "inferred" in the UI.
    Inferred,
}

/// One place a call is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CallSite {
    pub side: Side,
    pub path: String,
    /// 1-based.
    pub line: u32,
    /// Name used at the call site (differs from the target's head name when
    /// the target was renamed and the caller was not updated).
    pub callee: String,
    /// The call-site line was added (head) or removed (base) by this PR.
    pub line_changed: bool,
}

/// `from` calls `to`. Only calls into declarations of changed files are
/// kept; calls from changed code into unchanged files are not edges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Edge {
    /// Stable: derived from `from` and `to`.
    pub id: String,
    pub from: String,
    pub to: String,
    pub state: EdgeState,
    /// The weakest confidence of its call sites.
    pub confidence: Confidence,
    pub call_sites: Vec<CallSite>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum SignalKind {
    /// Removed (or renamed) but head code still calls it by its old name.
    RemovedButCalled,
    /// New function or method that nothing in the repo mentions.
    AddedButUnused,
    /// Signature or return type changed and it has callers.
    ContractChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum Severity {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Signal {
    pub kind: SignalKind,
    pub severity: Severity,
    pub node: String,
    /// Edges that explain the signal (e.g. the remaining callers).
    pub edges: Vec<String>,
    pub message: String,
}

/// A changed file left out of review by an exclude pattern. Not read or diffed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExcludedFile {
    pub path: String,
    pub status: FileStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum DiffOp {
    Context,
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiffLine {
    pub op: DiffOp,
    /// 1-based line number on the base side, if the line exists there.
    pub old_line: Option<u32>,
    /// 1-based line number on the head side, if the line exists there.
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LoadStats {
    /// Whether `git fetch` had to run (false when both SHAs were local).
    pub fetched: bool,
    pub metadata_ms: u64,
    pub fetch_ms: u64,
    pub diff_ms: u64,
    /// Tree-sitter parsing and declaration extraction of changed files.
    pub parse_ms: u64,
    /// Finding and parsing unchanged files that mention changed names.
    pub scan_ms: u64,
    /// Unchanged files parsed to find callers.
    pub context_files: u32,
    /// Call resolution and signals.
    pub resolve_ms: u64,
    pub total_ms: u64,
}

/// Everything known about a loaded PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PrSnapshot {
    pub pr: PrInfo,
    /// Changed files under review.
    pub files: Vec<ChangedFile>,
    /// Changed files hidden by `exclude_patterns`.
    pub excluded: Vec<ExcludedFile>,
    pub exclude_patterns: Vec<String>,
    /// Declarations in the changed files, with their change state.
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Review signals, most severe first.
    pub signals: Vec<Signal>,
    pub stats: LoadStats,
}

/// One side of a file's text, for the code panel (`GET /api/source`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SourceText {
    pub path: String,
    pub side: Side,
    pub lang: Option<LangId>,
    pub text: String,
}

/// Line diff of one changed file (`GET /api/diff`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub hunks: Vec<Hunk>,
}

/// Open a file in the reviewer's editor (`POST /api/open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpenRequest {
    /// Head-side path of a changed or context file.
    pub path: String,
    /// 1-based.
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpenResult {
    /// The command that was started, for the UI to show.
    pub command: String,
    /// Set when the working tree is not at the PR head, so the file on disk
    /// may differ from what the graph shows.
    pub warning: Option<String>,
}

/// A declaration the reviewer marked as reviewed (`GET /api/review`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewMark {
    pub node: String,
    /// Unix time in milliseconds.
    pub reviewed_at_ms: u64,
    /// PR head when the mark was made.
    pub head_sha: String,
    /// The declaration changed since it was marked (a later push edited its
    /// signature or body, or its base side moved).
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewState {
    /// Marks for nodes in the current graph.
    pub marks: Vec<ReviewMark>,
    /// Where the marks are saved; `None` when they only live in memory.
    pub saved_to: Option<String>,
}

/// Mark or unmark nodes (`POST /api/review`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewUpdate {
    pub nodes: Vec<String>,
    pub reviewed: bool,
}

/// Graph nodes whose code changed between an earlier commit of the PR and
/// its head (`GET /api/since?sha=`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangedSince {
    pub sha: String,
    /// False when the commit is not in the local repository, for example an
    /// old head that was force-pushed away and garbage-collected.
    pub available: bool,
    /// Ids of changed-file nodes whose signature or body differs between
    /// `sha` and the head. Everything else is unchanged since `sha`.
    pub nodes: Vec<String>,
}
