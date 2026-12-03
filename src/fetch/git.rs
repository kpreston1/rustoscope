//! The `git` operations Rustoscope needs. Contents are read from the object
//! database; the user's working tree is never touched.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::model::FileStatus;
use crate::process::{self, CmdError};

pub const NULL_SHA: &str = "0000000000000000000000000000000000000000";
const SUBMODULE_MODE: &str = "160000";

#[derive(Debug, Clone)]
pub struct Git {
    root: PathBuf,
}

/// One entry of `git diff --raw`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawChange {
    pub status: FileStatus,
    pub path: String,
    pub old_path: Option<String>,
    pub old_blob: Option<String>,
    pub new_blob: Option<String>,
    /// Submodule (gitlink) entries have no blob contents to diff.
    pub submodule: bool,
}

impl Git {
    /// Finds the repository containing `start`.
    pub fn discover(start: &Path) -> Result<Self> {
        let out = process::run("git", &["rev-parse", "--show-toplevel"], start)
            .with_context(|| format!("{} is not inside a git repository", start.display()))?;
        let root = String::from_utf8(out).context("repository path is not UTF-8")?;
        Ok(Self {
            root: PathBuf::from(root.trim()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn run(&self, args: &[&str]) -> Result<Vec<u8>, CmdError> {
        process::run("git", args, &self.root)
    }

    fn run_string(&self, args: &[&str]) -> Result<String> {
        let out = self.run(args)?;
        Ok(String::from_utf8(out)
            .context("git printed non-UTF-8 output")?
            .trim()
            .to_owned())
    }

    pub fn has_commit(&self, sha: &str) -> bool {
        self.run(&["cat-file", "-e", &format!("{sha}^{{commit}}")])
            .is_ok()
    }

    pub fn fetch(&self, remote: &str, refspecs: &[String]) -> Result<()> {
        let mut args = vec!["fetch", "--quiet", "--no-tags", "--", remote];
        args.extend(refspecs.iter().map(String::as_str));
        self.run(&args)
            .with_context(|| format!("fetching from git remote `{remote}`"))?;
        Ok(())
    }

    pub fn merge_base(&self, a: &str, b: &str) -> Result<String> {
        self.run_string(&["merge-base", a, b])
            .with_context(|| format!("finding the merge base of {a} and {b}"))
    }

    /// Files changed between two commits, with rename detection.
    pub fn changed_files(&self, base: &str, head: &str) -> Result<Vec<RawChange>> {
        let out = self
            .run(&[
                "diff",
                "--raw",
                "-z",
                "-M",
                "--no-abbrev",
                "--no-ext-diff",
                "--no-textconv",
                base,
                head,
            ])
            .with_context(|| format!("listing files changed between {base} and {head}"))?;
        parse_raw_diff(&out)
    }

    /// Paths at `commit` containing any of `words` as a whole word, limited
    /// to `pathspecs`. Reads the object database, not the working tree.
    pub fn grep_files(
        &self,
        commit: &str,
        words: &[&str],
        pathspecs: &[String],
    ) -> Result<Vec<String>> {
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["grep", "-l", "-z", "-w", "-F", "-I", "--no-color"];
        for word in words {
            args.extend(["-e", word]);
        }
        args.extend([commit, "--"]);
        args.extend(pathspecs.iter().map(String::as_str));
        let out = match self.run(&args) {
            Ok(out) => out,
            // Exit status 1 with no stderr means "no matches".
            Err(CmdError::Failed { status, stderr, .. })
                if status.code() == Some(1) && stderr.is_empty() =>
            {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e).context("searching the repo for callers"),
        };
        let prefix = format!("{commit}:");
        Ok(out
            .split(|b| *b == 0)
            .filter(|t| !t.is_empty())
            .map(|t| {
                let line = String::from_utf8_lossy(t);
                line.strip_prefix(&prefix).unwrap_or(&line).to_owned()
            })
            .collect())
    }

    /// Path -> blob id for every file at `commit`.
    pub fn blobs_at(&self, commit: &str) -> Result<HashMap<String, String>> {
        let out = self
            .run(&["ls-tree", "-r", "-z", "--full-tree", commit])
            .with_context(|| format!("listing files at {commit}"))?;
        let mut blobs = HashMap::new();
        for entry in out.split(|b| *b == 0).filter(|t| !t.is_empty()) {
            let entry = String::from_utf8_lossy(entry);
            // `<mode> SP <type> SP <oid> TAB <path>`
            let Some((meta, path)) = entry.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            if let (Some(_mode), Some("blob"), Some(oid)) = (meta.next(), meta.next(), meta.next())
            {
                blobs.insert(path.to_owned(), oid.to_owned());
            }
        }
        Ok(blobs)
    }
}

/// Parses `git diff --raw -z --no-abbrev` output.
///
/// Each record is `:oldmode newmode oldsha newsha STATUS\0path\0`, with a
/// second path for renames and copies.
pub fn parse_raw_diff(out: &[u8]) -> Result<Vec<RawChange>> {
    fn next_path<'a>(tokens: &mut impl Iterator<Item = &'a [u8]>) -> Result<String> {
        let token = tokens
            .next()
            .context("git diff --raw record is missing a path")?;
        Ok(String::from_utf8_lossy(token).into_owned())
    }
    fn blob(sha: &str) -> Option<String> {
        (sha != NULL_SHA).then(|| sha.to_owned())
    }

    let mut tokens = out.split(|b| *b == 0).filter(|t| !t.is_empty());
    let mut changes = Vec::new();
    while let Some(header) = tokens.next() {
        let header = String::from_utf8_lossy(header);
        let Some(fields) = header.strip_prefix(':') else {
            bail!("unexpected `git diff --raw` output: {header}");
        };
        let fields: Vec<&str> = fields.split(' ').collect();
        let [old_mode, new_mode, old_sha, new_sha, status] = fields[..] else {
            bail!("unexpected `git diff --raw` header: {header}");
        };
        let mut old_blob = blob(old_sha);
        let new_blob = blob(new_sha);
        let (status, old_path, path) = match status.chars().next() {
            Some('R') => {
                let old = next_path(&mut tokens)?;
                (FileStatus::Renamed, Some(old), next_path(&mut tokens)?)
            }
            Some('C') => {
                // A copy is a new file as far as review is concerned.
                let _source = next_path(&mut tokens)?;
                old_blob = None;
                (FileStatus::Added, None, next_path(&mut tokens)?)
            }
            Some('A') => (FileStatus::Added, None, next_path(&mut tokens)?),
            Some('D') => (FileStatus::Removed, None, next_path(&mut tokens)?),
            // M (modified), T (type change), U (unmerged), X (unknown).
            _ => (FileStatus::Modified, None, next_path(&mut tokens)?),
        };
        changes.push(RawChange {
            status,
            path,
            old_path,
            old_blob,
            new_blob,
            submodule: old_mode == SUBMODULE_MODE || new_mode == SUBMODULE_MODE,
        });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    fn record(header: &str, paths: &[&str]) -> Vec<u8> {
        let mut out = header.as_bytes().to_vec();
        for p in paths {
            out.push(0);
            out.extend_from_slice(p.as_bytes());
        }
        out.push(0);
        out
    }

    #[test]
    fn parses_all_statuses() {
        let mut raw = Vec::new();
        raw.extend(record(&format!(":100644 100644 {A} {B} M"), &["src/a.rs"]));
        raw.extend(record(
            &format!(":000000 100644 {NULL_SHA} {B} A"),
            &["new.go"],
        ));
        raw.extend(record(
            &format!(":100644 000000 {A} {NULL_SHA} D"),
            &["gone.ts"],
        ));
        raw.extend(record(
            &format!(":100644 100644 {A} {B} R091"),
            &["old name.ts", "new name.ts"],
        ));
        raw.extend(record(
            &format!(":160000 160000 {A} {B} M"),
            &["vendor/sub"],
        ));

        let changes = parse_raw_diff(&raw).unwrap();
        assert_eq!(changes.len(), 5);

        assert_eq!(changes[0].status, FileStatus::Modified);
        assert_eq!(changes[0].old_blob.as_deref(), Some(A));
        assert_eq!(changes[0].new_blob.as_deref(), Some(B));

        assert_eq!(changes[1].status, FileStatus::Added);
        assert_eq!(changes[1].old_blob, None);

        assert_eq!(changes[2].status, FileStatus::Removed);
        assert_eq!(changes[2].new_blob, None);

        assert_eq!(changes[3].status, FileStatus::Renamed);
        assert_eq!(changes[3].old_path.as_deref(), Some("old name.ts"));
        assert_eq!(changes[3].path, "new name.ts");

        assert!(changes[4].submodule);
    }

    #[test]
    fn empty_output_means_no_changes() {
        assert!(parse_raw_diff(b"").unwrap().is_empty());
    }

    #[test]
    fn rejects_unexpected_output() {
        assert!(parse_raw_diff(b"diff --git a/x b/x\0").is_err());
    }
}
