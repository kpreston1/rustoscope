//! Reviewed marks, saved per repository and PR.
//!
//! Each mark stores a fingerprint of the change it approved (base and head
//! signature and body hash). When a later push edits the declaration, the
//! fingerprint no longer matches and the mark shows as stale, so "what
//! changed since I reviewed it" works without keeping old commits around.
//!
//! Files live at `<data dir>/reviews/<owner>/<repo>/<number>.json` and are
//! written atomically (temp file, then rename).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{DeclSpan, Node, PrInfo, ReviewMark, ReviewState};

const VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum ReviewError {
    #[error("{action} {path}: {source}")]
    Io {
        action: &'static str,
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("encoding review marks: {0}")]
    Encode(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredMark {
    reviewed_at_ms: u64,
    head_sha: String,
    fingerprint: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredFile {
    version: u32,
    /// By node id. Marks for nodes that left the graph are kept: a later
    /// push may bring the declaration back.
    marks: BTreeMap<String, StoredMark>,
}

/// What the reviewer approved: both sides of the declaration.
pub fn fingerprint(node: &Node) -> String {
    let side = |s: &Option<DeclSpan>| {
        s.as_ref()
            .map_or_else(String::new, |s| format!("{}\0{}", s.signature, s.body_hash))
    };
    let text = format!(
        "{:?}\0{}\0{}",
        node.state,
        side(&node.base),
        side(&node.head)
    );
    blake3::hash(text.as_bytes()).to_hex()[..16].to_owned()
}

/// `owner/repo` from a GitHub PR URL, made safe as two path components.
fn repo_key(url: &str) -> (String, String) {
    let clean = |s: &str| -> String {
        let s: String = s
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if s.is_empty() || s.chars().all(|c| c == '.') {
            "_".to_owned()
        } else {
            s
        }
    };
    let path = url.split("://").nth(1).unwrap_or(url);
    let mut parts = path.split('/').skip(1);
    match (parts.next(), parts.next()) {
        (Some(owner), Some(repo)) => (clean(owner), clean(repo)),
        _ => ("_".to_owned(), "_".to_owned()),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

pub struct ReviewStore {
    /// `None`: marks live only as long as the server.
    path: Option<PathBuf>,
    file: StoredFile,
}

impl ReviewStore {
    /// In-memory only (tests, or no data directory).
    pub fn in_memory() -> Self {
        Self {
            path: None,
            file: StoredFile::default(),
        }
    }

    /// Loads the marks for `pr` from `dir`. A missing file is an empty
    /// store. An unreadable one is moved aside to `<name>.json.bad` rather
    /// than silently overwritten.
    pub fn open(dir: &Path, pr: &PrInfo) -> Result<Self, ReviewError> {
        let (owner, repo) = repo_key(&pr.url);
        let path = dir
            .join("reviews")
            .join(owner)
            .join(repo)
            .join(format!("{}.json", pr.number));
        let file = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<StoredFile>(&bytes) {
                Ok(file) => file,
                Err(e) => {
                    let bad = path.with_extension("json.bad");
                    eprintln!(
                        "rustoscope: review marks at {} are unreadable ({e}); moved to {}",
                        path.display(),
                        bad.display()
                    );
                    std::fs::rename(&path, &bad).map_err(|source| ReviewError::Io {
                        action: "moving aside",
                        path: path.clone(),
                        source,
                    })?;
                    StoredFile::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => StoredFile::default(),
            Err(source) => {
                return Err(ReviewError::Io {
                    action: "reading",
                    path,
                    source,
                });
            }
        };
        Ok(Self {
            path: Some(path),
            file,
        })
    }

    /// Marks for the nodes in the current graph, flagged stale where the
    /// declaration changed since.
    pub fn state(&self, nodes: &[Node]) -> ReviewState {
        let marks = nodes
            .iter()
            .filter_map(|n| {
                let m = self.file.marks.get(&n.id)?;
                Some(ReviewMark {
                    node: n.id.clone(),
                    reviewed_at_ms: m.reviewed_at_ms,
                    head_sha: m.head_sha.clone(),
                    stale: m.fingerprint != fingerprint(n),
                })
            })
            .collect();
        ReviewState {
            marks,
            saved_to: self.path.as_ref().map(|p| p.display().to_string()),
        }
    }

    /// Marks (or unmarks) `nodes` and saves. Re-marking a stale node
    /// refreshes its fingerprint.
    pub fn set(
        &mut self,
        nodes: &[&Node],
        reviewed: bool,
        head_sha: &str,
    ) -> Result<(), ReviewError> {
        let at = now_ms();
        for n in nodes {
            if reviewed {
                self.file.marks.insert(
                    n.id.clone(),
                    StoredMark {
                        reviewed_at_ms: at,
                        head_sha: head_sha.to_owned(),
                        fingerprint: fingerprint(n),
                    },
                );
            } else {
                self.file.marks.remove(&n.id);
            }
        }
        self.save()
    }

    fn save(&mut self) -> Result<(), ReviewError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        self.file.version = VERSION;
        let io = |action, source| ReviewError::Io {
            action,
            path: path.clone(),
            source,
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| io("creating the folder for", e))?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.file)?)
            .map_err(|e| io("writing", e))?;
        std::fs::rename(&tmp, path).map_err(|e| io("saving", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DeclKind, LangId, NodeState};

    fn span(signature: &str, body: &str) -> DeclSpan {
        DeclSpan {
            path: "a.go".into(),
            start_byte: 0,
            end_byte: 1,
            start_line: 1,
            end_line: 1,
            signature: signature.into(),
            body_hash: body.into(),
        }
    }

    fn node(id: &str, head_body: &str) -> Node {
        Node {
            id: id.into(),
            kind: DeclKind::Function,
            lang: LangId::Go,
            name: id.into(),
            qualified_name: id.into(),
            parent: None,
            file: "a.go".into(),
            state: NodeState::Modified,
            reasons: Vec::new(),
            base: Some(span("func A()", "old")),
            head: Some(span("func A()", head_body)),
            lines_added: 1,
            lines_removed: 1,
            context: false,
        }
    }

    fn pr() -> PrInfo {
        PrInfo {
            number: 7,
            title: String::new(),
            url: "https://github.com/acme/widgets/pull/7".into(),
            author: String::new(),
            base_ref: String::new(),
            head_ref: String::new(),
            base_sha: String::new(),
            head_sha: "h1".into(),
            merge_base_sha: String::new(),
            commits: Vec::new(),
        }
    }

    #[test]
    fn marks_persist_and_go_stale_when_the_code_changes() {
        let dir = tempfile::tempdir().unwrap();
        let a = node("A", "v1");
        let b = node("B", "v1");
        let mut store = ReviewStore::open(dir.path(), &pr()).unwrap();
        store.set(&[&a, &b], true, "h1").unwrap();
        store.set(&[&b], false, "h1").unwrap();

        let path = dir.path().join("reviews/acme/widgets/7.json");
        assert!(path.is_file());

        // Reopen after a push that edited A's body.
        let a2 = node("A", "v2");
        let store = ReviewStore::open(dir.path(), &pr()).unwrap();
        let state = store.state(&[a.clone(), b.clone()]);
        assert_eq!(state.marks.len(), 1);
        assert!(!state.marks[0].stale);
        let state = store.state(&[a2]);
        assert!(state.marks[0].stale);
        assert_eq!(state.saved_to.as_deref(), Some(path.to_str().unwrap()));
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reviews/acme/widgets/7.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        let store = ReviewStore::open(dir.path(), &pr()).unwrap();
        assert!(store.state(&[node("A", "v1")]).marks.is_empty());
        assert!(path.with_extension("json.bad").is_file());
    }

    #[test]
    fn repo_key_is_path_safe() {
        assert_eq!(
            repo_key("https://github.com/acme/widgets/pull/1"),
            ("acme".into(), "widgets".into())
        );
        assert_eq!(
            repo_key("https://evil/../x/pull/1"),
            ("_".into(), "x".into())
        );
        assert_eq!(repo_key("nonsense"), ("_".into(), "_".into()));
    }
}
