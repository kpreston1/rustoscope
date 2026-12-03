//! Rustoscope: review pull requests as a graph of changed code.
//!
//! Milestone (a) covers fetching a PR with `gh` + `git` and computing
//! per-file line diffs. Later milestones add tree-sitter extraction, call
//! edges, review signals and the web UI.

pub mod diff;
pub mod fetch;
pub mod filter;
pub mod model;
pub mod pipeline;
pub mod process;
