//! Interdiff: which declarations changed between an earlier commit of the
//! PR (a previous push, or the head the reviewer last saw) and the head.
//!
//! The PR's changed files are read at that commit and classified against
//! the head with the same matcher the graph uses (`classify::build_nodes`),
//! so a node counts as "changed since" exactly when its signature or body
//! differs. Node ids follow the head side, as in the graph, so the result
//! is a list of graph node ids.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result};
use rayon::prelude::*;

use crate::classify::{FileDecls, build_nodes};
use crate::extract::{Extracted, extract};
use crate::fetch::blob::BlobReader;
use crate::fetch::git::Git;
use crate::lang;
use crate::model::{ChangedSince, NodeState};
use crate::pipeline::LoadedPr;

/// Whether `sha` looks like a commit id (hex, abbreviated or full). Keeps
/// revision syntax such as `HEAD~1` or `main` out of git commands.
pub fn is_commit_id(sha: &str) -> bool {
    (4..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Graph nodes whose code differs between `sha` and the PR head.
///
/// `available` is false when the commit is not in the local repository
/// (for example an old head that was force-pushed away and pruned).
pub fn changed_since(loaded: &LoadedPr, sha: &str) -> Result<ChangedSince> {
    let unavailable = || ChangedSince {
        sha: sha.to_owned(),
        available: false,
        nodes: Vec::new(),
    };
    if !is_commit_id(sha) {
        return Ok(unavailable());
    }
    let git = Git::discover(&loaded.root)?;
    if !git.has_commit(sha) {
        return Ok(unavailable());
    }
    let then = read_files_at(&git, git.root(), loaded, sha)?;

    // Parse each file at `sha` and at the head, in parallel.
    let parsed: Vec<Option<(Extracted, Extracted)>> = loaded
        .snapshot
        .files
        .par_iter()
        .zip(&loaded.files)
        .zip(&then)
        .map(|((f, contents), then)| {
            let Some(lang) = f.lang.map(lang::by_id) else {
                return Ok(None);
            };
            let parse = |text: Option<&str>| -> Result<Extracted> {
                text.map_or_else(
                    || Ok(Extracted::default()),
                    |t| extract(lang, t, loaded.skip_test_code),
                )
            };
            let old = parse(then.as_ref().map(|(_, t)| t.as_str()))
                .with_context(|| format!("parsing {} at {sha}", f.path))?;
            let new =
                parse(contents.new.as_deref()).with_context(|| format!("parsing {}", f.path))?;
            Ok(Some((old, new)))
        })
        .collect::<Result<_>>()?;

    let decl_files: Vec<FileDecls<'_>> = loaded
        .snapshot
        .files
        .iter()
        .zip(&then)
        .zip(&parsed)
        .filter_map(|((f, then), parsed)| {
            let (old, new) = parsed.as_ref()?;
            let lang = lang::by_id(f.lang?);
            let old_path = then.as_ref().map(|(p, _)| p.as_str());
            Some(FileDecls {
                path: &f.path,
                old_path: old_path.filter(|p| *p != f.path),
                lang,
                base_lang: old_path.and_then(lang::for_path).map(|l| l.id()),
                head_lang: f.new_blob.as_ref().map(|_| lang.id()),
                base: &old.decls,
                head: &new.decls,
                hunks: &[],
            })
        })
        .collect();
    let classified = build_nodes(&decl_files);

    let in_graph: HashSet<&str> = loaded
        .snapshot
        .nodes
        .iter()
        .filter(|n| !n.context)
        .map(|n| n.id.as_str())
        .collect();
    let mut nodes: Vec<String> = classified
        .nodes
        .into_iter()
        .filter(|n| n.state != NodeState::Unchanged && in_graph.contains(n.id.as_str()))
        .map(|n| n.id)
        .collect();
    nodes.sort();
    nodes.dedup();
    Ok(ChangedSince {
        sha: sha.to_owned(),
        available: true,
        nodes,
    })
}

/// For each changed file: its path and text at `sha`, looked up by head
/// path first, then by base path (for files renamed after `sha`).
fn read_files_at(
    git: &Git,
    root: &Path,
    loaded: &LoadedPr,
    sha: &str,
) -> Result<Vec<Option<(String, String)>>> {
    let blobs = git.blobs_at(sha)?;
    let mut reader = BlobReader::open(root)?;
    let mut out = Vec::with_capacity(loaded.snapshot.files.len());
    for f in &loaded.snapshot.files {
        let found = [Some(&f.path), f.old_path.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|p| blobs.get(p).map(|b| (p, b)));
        let text = match found {
            Some((path, blob)) if !f.binary => reader
                .read(blob)?
                .map(|bytes| (path.clone(), String::from_utf8_lossy(&bytes).into_owned())),
            _ => None,
        };
        out.push(text);
    }
    Ok(out)
}
