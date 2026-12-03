//! Rustoscope: review pull requests as a graph of changed code.
//!
//! The pipeline fetches a PR with `gh` + `git`, diffs the changed files,
//! extracts declarations with tree-sitter, resolves calls between them and
//! computes review signals. The web UI arrives in a later milestone.

pub mod classify;
pub mod diff;
pub mod extract;
pub mod fetch;
pub mod filter;
pub mod lang;
pub mod model;
pub mod pipeline;
pub mod process;
pub mod resolve;
pub mod signals;
