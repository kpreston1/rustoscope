//! Matches declarations between base and head and decides each one's state
//! (added, removed, modified, unchanged) and why it changed.

use std::collections::HashMap;

use crate::extract::RawDecl;
use crate::lang::LanguageSupport;
use crate::model::{ChangeReason, DeclKind, DeclSpan, DiffOp, Hunk, LangId, Node, NodeState};

/// Declarations extracted from one changed file.
pub struct FileDecls<'a> {
    /// Head path (base path for removed files).
    pub path: &'a str,
    /// Base path when it differs (renames).
    pub old_path: Option<&'a str>,
    /// Language of the head side (base side for removed files); decides the
    /// matching scope.
    pub lang: &'static dyn LanguageSupport,
    pub base_lang: Option<LangId>,
    pub head_lang: Option<LangId>,
    pub base: &'a [RawDecl],
    pub head: &'a [RawDecl],
    pub hunks: &'a [Hunk],
}

#[derive(Clone, Copy)]
struct Entry<'a> {
    file: usize,
    /// Position in the file's declaration list.
    index: usize,
    path: &'a str,
    lang: LangId,
    scope: &'a str,
    decl: &'a RawDecl,
    ordinal: usize,
}

/// Identity of a declaration: same scope, qualified name and kind on both
/// sides means "the same declaration". `ordinal` separates duplicates such as
/// TS overloads or several Go `init` functions.
type Key<'a> = (&'a str, &'a str, DeclKind, usize);

fn key<'a>(e: &Entry<'a>) -> Key<'a> {
    (e.scope, &e.decl.qualified_name, e.decl.kind, e.ordinal)
}

/// Declarations this short (`func A() {}`) are too generic to detect renames
/// by identical bodies.
const MIN_RENAME_BYTES: u32 = 16;

type RenameKey<'a> = (&'a str, DeclKind, Option<&'a str>, &'a str);

/// Renames pair declarations with the same scope, kind, container and a
/// non-trivial identical body.
fn rename_key<'a>(e: &Entry<'a>) -> Option<RenameKey<'a>> {
    let big_enough = e.decl.end_byte - e.decl.start_byte >= MIN_RENAME_BYTES;
    (!e.decl.body_hash.is_empty() && big_enough).then_some((
        e.scope,
        e.decl.kind,
        e.decl.container.as_deref(),
        e.decl.body_hash.as_str(),
    ))
}

fn entries<'a>(files: &'a [FileDecls<'a>], scopes: &'a [String], head: bool) -> Vec<Entry<'a>> {
    let mut out = Vec::new();
    let mut seen: HashMap<(&str, &str, DeclKind), usize> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let (decls, lang, path) = if head {
            (f.head, f.head_lang, f.path)
        } else {
            (f.base, f.base_lang, f.old_path.unwrap_or(f.path))
        };
        let Some(lang) = lang else { continue };
        for (index, decl) in decls.iter().enumerate() {
            let n = seen
                .entry((&scopes[i], &decl.qualified_name, decl.kind))
                .or_default();
            out.push(Entry {
                file: i,
                index,
                path,
                lang,
                scope: &scopes[i],
                decl,
                ordinal: *n,
            });
            *n += 1;
        }
    }
    out
}

fn span(e: &Entry<'_>) -> DeclSpan {
    DeclSpan {
        path: e.path.to_owned(),
        start_byte: e.decl.start_byte,
        end_byte: e.decl.end_byte,
        start_line: e.decl.start_line,
        end_line: e.decl.end_line,
        signature: e.decl.signature.clone(),
        body_hash: e.decl.body_hash.clone(),
    }
}

fn count_lines(hunks: &[Hunk], op: DiffOp, start: u32, end: u32) -> u32 {
    let in_span = |line: Option<u32>| line.is_some_and(|l| (start..=end).contains(&l));
    let n = hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter(|l| {
            l.op == op
                && match op {
                    DiffOp::Add => in_span(l.new_line),
                    DiffOp::Remove => in_span(l.old_line),
                    DiffOp::Context => false,
                }
        })
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn node_id(scope: &str, qualified: &str, kind: DeclKind, ordinal: usize) -> String {
    let id = blake3::hash(format!("{scope}\0{qualified}\0{kind:?}\0{ordinal}").as_bytes());
    format!("n{}", &id.to_hex()[..12])
}

/// Id for a declaration in a file the PR does not change. Keyed by path so
/// it can never collide with a changed-file node of the same scope.
pub fn context_node_id(path: &str, qualified: &str, kind: DeclKind, ordinal: usize) -> String {
    node_id(&format!("context:{path}"), qualified, kind, ordinal)
}

/// Nodes plus, for each side, which node every declaration belongs to.
pub struct Classified {
    pub nodes: Vec<Node>,
    /// `(file index, declaration index)` on the base side -> node id.
    pub base_ids: HashMap<(usize, usize), String>,
    /// `(file index, declaration index)` on the head side -> node id.
    pub head_ids: HashMap<(usize, usize), String>,
}

fn without_name(signature: &str, name: &str) -> String {
    signature.replacen(name, "", 1)
}

/// Reasons a matched pair differs; empty means unchanged.
fn reasons(base: &Entry<'_>, head: &Entry<'_>) -> Vec<ChangeReason> {
    let (b, h) = (base.decl, head.decl);
    let mut out = Vec::new();
    if base.file != head.file {
        out.push(ChangeReason::Moved {
            from: base.path.to_owned(),
        });
    }
    let renamed = b.name != h.name;
    if renamed {
        out.push(ChangeReason::Renamed {
            from: b.name.clone(),
        });
    }
    let signature_differs =
        without_name(&b.signature, &b.name) != without_name(&h.signature, &h.name);
    match h.kind {
        DeclKind::Field | DeclKind::Property | DeclKind::TypeAlias => {
            if b.value_type != h.value_type {
                out.push(ChangeReason::TypeChanged);
            } else if signature_differs {
                out.push(ChangeReason::SignatureChanged);
            }
        }
        DeclKind::Function | DeclKind::Method => {
            if signature_differs || b.params != h.params {
                out.push(ChangeReason::SignatureChanged);
            }
            if b.return_type != h.return_type {
                out.push(ChangeReason::ReturnTypeChanged);
            }
        }
        _ => {
            if signature_differs {
                out.push(ChangeReason::SignatureChanged);
            }
        }
    }
    if b.body_hash != h.body_hash {
        out.push(ChangeReason::BodyChanged);
    }
    out
}

/// Builds graph nodes for every declaration in the changed files.
pub fn build_nodes(files: &[FileDecls<'_>]) -> Classified {
    let scopes: Vec<String> = files.iter().map(|f| f.lang.scope(f.path)).collect();
    let base = entries(files, &scopes, false);
    let head = entries(files, &scopes, true);

    let base_by_key: HashMap<Key<'_>, usize> =
        base.iter().enumerate().map(|(i, e)| (key(e), i)).collect();
    let mut base_used = vec![false; base.len()];
    let mut pairs: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    let mut unmatched_head = Vec::new();
    for (j, e) in head.iter().enumerate() {
        match base_by_key.get(&key(e)) {
            Some(&i) => {
                base_used[i] = true;
                pairs.push((Some(i), Some(j)));
            }
            None => unmatched_head.push(j),
        }
    }

    // Renames: same scope, kind, container and a non-trivial identical body,
    // unique on both sides.
    let mut base_by_body: HashMap<RenameKey<'_>, Vec<usize>> = HashMap::new();
    for (i, e) in base.iter().enumerate() {
        if !base_used[i]
            && let Some(k) = rename_key(e)
        {
            base_by_body.entry(k).or_default().push(i);
        }
    }
    let mut head_by_body: HashMap<RenameKey<'_>, usize> = HashMap::new();
    for &j in &unmatched_head {
        if let Some(k) = rename_key(&head[j]) {
            *head_by_body.entry(k).or_default() += 1;
        }
    }
    let mut still_unmatched = Vec::new();
    for j in unmatched_head {
        let candidate = rename_key(&head[j]).and_then(|k| {
            let bases = base_by_body.get(&k)?;
            (bases.len() == 1 && head_by_body.get(&k) == Some(&1)).then_some(bases[0])
        });
        match candidate {
            Some(i) if !base_used[i] => {
                base_used[i] = true;
                pairs.push((Some(i), Some(j)));
            }
            _ => still_unmatched.push(j),
        }
    }

    // Moves: same qualified name and kind in a different scope (e.g. a TS
    // function moved to another file), unique on both sides.
    let mut base_by_name: HashMap<(&str, DeclKind), Vec<usize>> = HashMap::new();
    for (i, e) in base.iter().enumerate() {
        if !base_used[i] {
            base_by_name
                .entry((&e.decl.qualified_name, e.decl.kind))
                .or_default()
                .push(i);
        }
    }
    let mut head_by_name: HashMap<(&str, DeclKind), usize> = HashMap::new();
    for &j in &still_unmatched {
        *head_by_name
            .entry((&head[j].decl.qualified_name, head[j].decl.kind))
            .or_default() += 1;
    }
    for j in still_unmatched {
        let k = (head[j].decl.qualified_name.as_str(), head[j].decl.kind);
        let candidate = base_by_name
            .get(&k)
            .filter(|bases| bases.len() == 1 && head_by_name.get(&k) == Some(&1))
            .map(|bases| bases[0]);
        match candidate {
            Some(i) if !base_used[i] => {
                base_used[i] = true;
                pairs.push((Some(i), Some(j)));
            }
            _ => pairs.push((None, Some(j))),
        }
    }
    for (i, used) in base_used.iter().enumerate() {
        if !used {
            pairs.push((Some(i), None));
        }
    }

    let mut base_ids = HashMap::new();
    let mut head_ids = HashMap::new();
    let mut nodes: Vec<Node> = pairs
        .into_iter()
        .map(|(b, h)| {
            let b = b.map(|i| &base[i]);
            let h = h.map(|j| &head[j]);
            // Identity and naming follow the head side when there is one.
            let Some(primary) = h.or(b) else {
                unreachable!("every pair has at least one side")
            };
            let (state, reasons) = match (b, h) {
                (Some(b), Some(h)) => {
                    let reasons = reasons(b, h);
                    let state = if reasons.is_empty() {
                        NodeState::Unchanged
                    } else {
                        NodeState::Modified
                    };
                    (state, reasons)
                }
                (None, Some(_)) => (NodeState::Added, Vec::new()),
                _ => (NodeState::Removed, Vec::new()),
            };
            let d = primary.decl;
            let id = node_id(primary.scope, &d.qualified_name, d.kind, primary.ordinal);
            if let Some(b) = b {
                base_ids.insert((b.file, b.index), id.clone());
            }
            if let Some(h) = h {
                head_ids.insert((h.file, h.index), id.clone());
            }
            Node {
                id,
                kind: d.kind,
                lang: primary.lang,
                name: d.name.clone(),
                qualified_name: d.qualified_name.clone(),
                parent: d.container.clone(),
                file: primary.path.to_owned(),
                state,
                reasons,
                lines_added: h.map_or(0, |h| {
                    count_lines(
                        files[h.file].hunks,
                        DiffOp::Add,
                        h.decl.start_line,
                        h.decl.end_line,
                    )
                }),
                lines_removed: b.map_or(0, |b| {
                    count_lines(
                        files[b.file].hunks,
                        DiffOp::Remove,
                        b.decl.start_line,
                        b.decl.end_line,
                    )
                }),
                base: b.map(span),
                head: h.map(span),
                context: false,
            }
        })
        .collect();

    // `parent` holds the container's qualified name until here; resolve it to
    // the container node's id within the same scope.
    let scope_of = |n: &Node| -> String {
        files
            .iter()
            .position(|f| f.path == n.file || f.old_path == Some(n.file.as_str()))
            .map_or_else(String::new, |i| scopes[i].clone())
    };
    let containers: HashMap<(String, String), String> = nodes
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                DeclKind::Class
                    | DeclKind::Struct
                    | DeclKind::Interface
                    | DeclKind::Trait
                    | DeclKind::Enum
                    | DeclKind::TypeAlias
            )
        })
        .map(|n| ((scope_of(n), n.qualified_name.clone()), n.id.clone()))
        .collect();
    let resolved: Vec<Option<String>> = nodes
        .iter()
        .map(|n| {
            n.parent
                .as_ref()
                .and_then(|p| containers.get(&(scope_of(n), p.clone())).cloned())
        })
        .collect();
    for (node, parent) in nodes.iter_mut().zip(resolved) {
        node.parent = parent;
    }

    let start = |n: &Node| {
        n.head
            .as_ref()
            .or(n.base.as_ref())
            .map_or(0, |s| s.start_byte)
    };
    nodes.sort_by(|a, b| a.file.cmp(&b.file).then(start(a).cmp(&start(b))));
    Classified {
        nodes,
        base_ids,
        head_ids,
    }
}
