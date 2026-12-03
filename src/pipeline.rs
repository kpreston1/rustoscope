//! Loads a PR end to end: metadata from `gh`, commits from `git`, a line
//! diff for every changed file, the declarations it touches, the calls
//! between them (including callers in unchanged files), and review signals.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use rayon::prelude::*;

use crate::classify::{Classified, FileDecls, build_nodes, context_node_id};
use crate::diff::{self, DEFAULT_CONTEXT, TextDiffResult};
use crate::extract::{Extracted, RawDecl, extract};
use crate::fetch::blob::BlobReader;
use crate::fetch::gh::{Gh, PrRef};
use crate::fetch::git::Git;
use crate::filter::PathFilter;
use crate::lang::{self, LanguageSupport};
use crate::model::{
    self, ChangeReason, ChangedFile, DeclKind, DeclSpan, DiffOp, Edge, ExcludedFile, FileDiff,
    Hunk, LangId, LoadStats, Node, NodeState, PrCommit, PrInfo, PrSnapshot, SourceText,
};
use crate::resolve::{Fallback, SourceFile, build_edges, resolve_side};
use crate::signals;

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
    /// Also skip test code inside normal files (Rust `#[cfg(test)] mod`).
    pub skip_test_code: bool,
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
    /// Text of the unchanged files that were parsed to find callers, by
    /// path. They are identical on both sides.
    pub context: HashMap<String, String>,
    /// Top of the local checkout, for opening files in an editor.
    pub root: PathBuf,
    /// Whether inline test code was skipped, so later parses (interdiff)
    /// match the graph.
    pub skip_test_code: bool,
}

impl LoadedPr {
    /// Whether `path` exists on the head side: a changed file that was not
    /// removed, or a context file.
    pub fn is_head_path(&self, path: &str) -> bool {
        self.context.contains_key(path)
            || self
                .snapshot
                .files
                .iter()
                .any(|f| f.path == path && f.status != model::FileStatus::Removed)
    }

    /// Text of `path` on one side: a changed file (head path, or base path
    /// for renames) or a context file.
    pub fn source(&self, path: &str, side: model::Side) -> Option<SourceText> {
        let text = self
            .snapshot
            .files
            .iter()
            .zip(&self.files)
            .find_map(|(f, c)| match side {
                model::Side::Head if f.path == path => c.new.clone(),
                model::Side::Base if f.old_path.as_deref().unwrap_or(&f.path) == path => {
                    c.old.clone()
                }
                _ => None,
            })
            .or_else(|| self.context.get(path).cloned())?;
        Some(SourceText {
            path: path.to_owned(),
            side,
            lang: lang::for_path(path).map(|l| l.id()),
            text,
        })
    }

    /// Hunks of a changed file, by head path or base path.
    pub fn diff(&self, path: &str) -> Option<FileDiff> {
        self.snapshot
            .files
            .iter()
            .zip(&self.files)
            .find(|(f, _)| f.path == path || f.old_path.as_deref() == Some(path))
            .map(|(f, c)| FileDiff {
                path: f.path.clone(),
                old_path: f.old_path.clone(),
                hunks: c.hunks.clone(),
            })
    }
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
            lang: None,
        });
        contents.push(FileContents {
            hunks: result.hunks,
            ..file_contents
        });
    }
    let diff_ms = millis(t);

    let t = Instant::now();
    let changed = parse_changed(&mut files, &contents, opts.skip_test_code)?;
    let parse_ms = millis(t);

    let t = Instant::now();
    let names = search_names(&changed.classified.nodes);
    let context = scan_context(
        &git,
        &mut blobs,
        &head_sha,
        &names,
        &files,
        &opts.exclude,
        opts.skip_test_code,
    )?;
    let scan_ms = millis(t);

    let t = Instant::now();
    let (edges, context_nodes) = resolve_edges(&files, &contents, &changed, &context, &names);
    let entrypoints: HashSet<String> = entrypoint_ids(&changed)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut nodes = changed.classified.nodes;
    nodes.extend(context_nodes);
    let mentions = Mentions::new(&nodes, &files, &contents, &context);
    let signals = signals::compute(
        &nodes,
        &edges,
        &signals::Context {
            mentioned: &|n: &Node| mentions.mentioned(n),
            entrypoint: &|n: &Node| entrypoints.contains(n.id.as_str()),
            excluded: !opts.exclude.patterns().is_empty(),
        },
    );
    let resolve_ms = millis(t);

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
            nodes,
            edges,
            signals,
            stats: LoadStats {
                fetched,
                metadata_ms,
                fetch_ms,
                diff_ms,
                parse_ms,
                scan_ms,
                context_files: u32::try_from(context.len()).unwrap_or(u32::MAX),
                resolve_ms,
                total_ms: millis(started),
            },
        },
        files: contents,
        context: context.into_iter().map(|c| (c.path, c.text)).collect(),
        root: git.root().to_path_buf(),
        skip_test_code: opts.skip_test_code,
    })
}

#[derive(Clone, Copy)]
enum Side {
    Base,
    Head,
}

type Facts = Arc<Extracted>;
type Lang = &'static dyn LanguageSupport;

/// Parse results for the changed files.
struct ChangedParse {
    classified: Classified,
    /// For each `classified` file index: index into `files`, languages and
    /// facts of both sides.
    files: Vec<ParsedFile>,
}

struct ParsedFile {
    file: usize,
    base_lang: Option<Lang>,
    head_lang: Option<Lang>,
    base: Facts,
    head: Facts,
}

/// Parses both sides of every supported changed file in parallel and
/// classifies the declarations. Identical blobs (same language and SHA) are
/// parsed once.
fn parse_changed(
    files: &mut [ChangedFile],
    contents: &[FileContents],
    skip_tests: bool,
) -> Result<ChangedParse> {
    let side_lang = |f: &ChangedFile, side: Side| -> Option<Lang> {
        if f.binary {
            return None;
        }
        match side {
            Side::Base => lang::for_path(f.old_path.as_deref().unwrap_or(&f.path)),
            Side::Head => lang::for_path(&f.path),
        }
    };

    let mut jobs: HashMap<(LangId, &str), &str> = HashMap::new();
    for (f, c) in files.iter().zip(contents) {
        for (side, blob, text) in [
            (Side::Base, &f.old_blob, &c.old),
            (Side::Head, &f.new_blob, &c.new),
        ] {
            if let (Some(lang), Some(blob), Some(text)) = (side_lang(f, side), blob, text) {
                jobs.insert((lang.id(), blob.as_str()), text.as_str());
            }
        }
    }
    let parsed: HashMap<(LangId, &str), Facts> = jobs
        .into_par_iter()
        .map(|((lang_id, blob), text)| {
            let facts = extract(lang::by_id(lang_id), text, skip_tests)
                .with_context(|| format!("parsing blob {blob} as {lang_id:?}"))?;
            Ok(((lang_id, blob), Arc::new(facts)))
        })
        .collect::<Result<_>>()?;

    let empty: Facts = Arc::new(Extracted::default());
    let lookup = |f: &ChangedFile, side: Side| -> Facts {
        let blob = match side {
            Side::Base => &f.old_blob,
            Side::Head => &f.new_blob,
        };
        side_lang(f, side)
            .zip(blob.as_deref())
            .and_then(|(lang, blob)| parsed.get(&(lang.id(), blob)).cloned())
            .unwrap_or_else(|| empty.clone())
    };

    let mut parsed_files = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let base_lang = side_lang(f, Side::Base).filter(|_| f.old_blob.is_some());
        let head_lang = side_lang(f, Side::Head).filter(|_| f.new_blob.is_some());
        if head_lang.or(base_lang).is_none() {
            continue;
        }
        parsed_files.push(ParsedFile {
            file: i,
            base_lang,
            head_lang,
            base: lookup(f, Side::Base),
            head: lookup(f, Side::Head),
        });
    }
    let decl_files: Vec<FileDecls<'_>> = parsed_files
        .iter()
        .filter_map(|p| {
            let f = &files[p.file];
            Some(FileDecls {
                path: &f.path,
                old_path: f.old_path.as_deref(),
                lang: p.head_lang.or(p.base_lang)?,
                base_lang: p.base_lang.map(|l| l.id()),
                head_lang: p.head_lang.map(|l| l.id()),
                base: &p.base.decls,
                head: &p.head.decls,
                hunks: &contents[p.file].hunks,
            })
        })
        .collect();
    let classified = build_nodes(&decl_files);

    let langs: Vec<Option<LangId>> = files
        .iter()
        .map(|f| {
            side_lang(f, Side::Head)
                .filter(|_| f.new_blob.is_some())
                .or_else(|| side_lang(f, Side::Base))
                .map(|l| l.id())
        })
        .collect();
    for (f, lang) in files.iter_mut().zip(langs) {
        f.lang = lang;
    }
    Ok(ChangedParse {
        classified,
        files: parsed_files,
    })
}

/// Names whose callers matter: changed functions, methods and classes
/// (including old names of renamed ones). Every repo file mentioning one of
/// them is parsed, so for these names the set of declarations is complete.
fn search_names(nodes: &[Node]) -> HashSet<String> {
    let mut names = HashSet::new();
    for n in nodes {
        if n.state == NodeState::Unchanged
            || !matches!(
                n.kind,
                DeclKind::Function | DeclKind::Method | DeclKind::Class
            )
        {
            continue;
        }
        names.insert(n.name.clone());
        for r in &n.reasons {
            if let ChangeReason::Renamed { from } = r {
                names.insert(from.clone());
            }
        }
    }
    names
}

/// An unchanged file (same on both sides) that mentions a searched name.
struct ContextFile {
    path: String,
    lang: Lang,
    text: String,
    facts: Extracted,
}

/// Finds unchanged files that mention any of `names` (`git grep` on the
/// head commit) and parses them in parallel.
fn scan_context(
    git: &Git,
    blobs: &mut BlobReader,
    head_sha: &str,
    names: &HashSet<String>,
    files: &[ChangedFile],
    exclude: &PathFilter,
    skip_tests: bool,
) -> Result<Vec<ContextFile>> {
    let mut words: Vec<&str> = names.iter().map(String::as_str).collect();
    words.sort_unstable();
    let mut pathspecs: Vec<String> = lang::all()
        .into_iter()
        .flat_map(|l| l.extensions().iter().map(|e| format!("*.{e}")))
        .collect();
    pathspecs.sort();
    pathspecs.dedup();
    let changed: HashSet<&str> = files
        .iter()
        .flat_map(|f| [Some(f.path.as_str()), f.old_path.as_deref()])
        .flatten()
        .collect();
    let hits: Vec<String> = git
        .grep_files(head_sha, &words, &pathspecs)?
        .into_iter()
        .filter(|p| {
            !changed.contains(p.as_str()) && !exclude.is_excluded(p) && lang::for_path(p).is_some()
        })
        .collect();
    if hits.is_empty() {
        return Ok(Vec::new());
    }

    let tree = git.blobs_at(head_sha)?;
    let mut texts = Vec::with_capacity(hits.len());
    for path in hits {
        let Some(blob) = tree.get(&path) else {
            continue;
        };
        let Some(bytes) = blobs
            .read(blob)
            .with_context(|| format!("reading {path} ({blob})"))?
        else {
            continue;
        };
        if diff::is_binary(&bytes) {
            continue;
        }
        texts.push((path, into_text(bytes)));
    }
    texts
        .into_par_iter()
        .filter_map(|(path, text)| {
            let lang = lang::for_path(&path)?;
            Some((path, lang, text))
        })
        .map(|(path, lang, text)| {
            let facts =
                extract(lang, &text, skip_tests).with_context(|| format!("parsing {path}"))?;
            Ok(ContextFile {
                path,
                lang,
                text,
                facts,
            })
        })
        .collect()
}

fn changed_lines(hunks: &[Hunk], side: Side) -> HashSet<u32> {
    hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter_map(|l| match (side, l.op) {
            (Side::Base, DiffOp::Remove) => l.old_line,
            (Side::Head, DiffOp::Add) => l.new_line,
            _ => None,
        })
        .collect()
}

/// Context ids for one unchanged file's declarations.
fn context_ids(path: &str, decls: &[RawDecl]) -> Vec<String> {
    let mut seen: HashMap<(&str, DeclKind), usize> = HashMap::new();
    decls
        .iter()
        .map(|d| {
            let n = seen.entry((&d.qualified_name, d.kind)).or_default();
            let id = context_node_id(path, &d.qualified_name, d.kind, *n);
            *n += 1;
            id
        })
        .collect()
}

fn resolve_edges(
    files: &[ChangedFile],
    contents: &[FileContents],
    changed: &ChangedParse,
    context: &[ContextFile],
    names: &HashSet<String>,
) -> (Vec<Edge>, Vec<Node>) {
    let ids_for = |map: &HashMap<(usize, usize), String>, k: usize, n: usize| -> Vec<String> {
        (0..n)
            .map(|d| map.get(&(k, d)).cloned().unwrap_or_default())
            .collect()
    };
    let context_id_lists: Vec<Vec<String>> = context
        .iter()
        .map(|c| context_ids(&c.path, &c.facts.decls))
        .collect();
    let context_sources = || {
        context
            .iter()
            .zip(&context_id_lists)
            .map(|(c, ids)| SourceFile {
                path: &c.path,
                lang: c.lang,
                facts: &c.facts,
                ids: ids.clone(),
                in_graph: false,
                changed_lines: HashSet::new(),
            })
            .collect::<Vec<_>>()
    };

    let classified = &changed.classified;
    let mut base_files = Vec::new();
    let mut head_files = Vec::new();
    for (k, p) in changed.files.iter().enumerate() {
        let f = &files[p.file];
        let hunks = &contents[p.file].hunks;
        if let Some(lang) = p.base_lang {
            base_files.push(SourceFile {
                path: f.old_path.as_deref().unwrap_or(&f.path),
                lang,
                facts: &p.base,
                ids: ids_for(&classified.base_ids, k, p.base.decls.len()),
                in_graph: true,
                changed_lines: changed_lines(hunks, Side::Base),
            });
        }
        if let Some(lang) = p.head_lang {
            head_files.push(SourceFile {
                path: &f.path,
                lang,
                facts: &p.head,
                ids: ids_for(&classified.head_ids, k, p.head.decls.len()),
                in_graph: true,
                changed_lines: changed_lines(hunks, Side::Head),
            });
        }
    }
    base_files.extend(context_sources());
    head_files.extend(context_sources());

    // Head code may still call removed or renamed declarations by their old
    // names; let those calls resolve to the old declaration.
    let stale: HashSet<&str> = classified
        .nodes
        .iter()
        .filter(|n| {
            n.state == NodeState::Removed
                || n.reasons
                    .iter()
                    .any(|r| matches!(r, ChangeReason::Renamed { .. }))
        })
        .map(|n| n.id.as_str())
        .collect();
    let mut fallbacks = Vec::new();
    for ((k, d), id) in &classified.base_ids {
        if !stale.contains(id.as_str()) {
            continue;
        }
        let p = &changed.files[*k];
        let f = &files[p.file];
        if let (Some(lang), Some(decl)) = (p.base_lang, p.base.decls.get(*d)) {
            fallbacks.push(Fallback {
                path: f.old_path.as_deref().unwrap_or(&f.path),
                lang,
                decl,
                id,
            });
        }
    }
    // HashMap order is random; keep resolution deterministic.
    fallbacks.sort_by(|a, b| (a.path, a.decl.start_byte).cmp(&(b.path, b.decl.start_byte)));

    let base_hits = resolve_side(model::Side::Base, &base_files, &[], names);
    let head_hits = resolve_side(model::Side::Head, &head_files, &fallbacks, names);
    let edges = build_edges(base_hits, head_hits);

    // Context declarations that call into the graph become nodes.
    let mut wanted: HashSet<&str> = edges.iter().map(|e| e.from.as_str()).collect();
    let mut context_nodes = Vec::new();
    for (c, ids) in context.iter().zip(&context_id_lists) {
        for (d, id) in c.facts.decls.iter().zip(ids) {
            if !wanted.remove(id.as_str()) {
                continue;
            }
            let span = DeclSpan {
                path: c.path.clone(),
                start_byte: d.start_byte,
                end_byte: d.end_byte,
                start_line: d.start_line,
                end_line: d.end_line,
                signature: d.signature.clone(),
                body_hash: d.body_hash.clone(),
            };
            context_nodes.push(Node {
                id: id.clone(),
                kind: d.kind,
                lang: c.lang.id(),
                name: d.name.clone(),
                qualified_name: d.qualified_name.clone(),
                parent: None,
                file: c.path.clone(),
                state: NodeState::Unchanged,
                reasons: Vec::new(),
                base: Some(span.clone()),
                head: Some(span),
                lines_added: 0,
                lines_removed: 0,
                context: true,
            });
        }
    }
    (edges, context_nodes)
}

/// Head-side nodes whose declaration is an entry point (`main`, tests).
fn entrypoint_ids(changed: &ChangedParse) -> HashSet<&str> {
    changed
        .classified
        .head_ids
        .iter()
        .filter(|((k, d), _)| {
            changed
                .files
                .get(*k)
                .and_then(|p| p.head.decls.get(*d))
                .is_some_and(|decl| decl.entrypoint)
        })
        .map(|(_, id)| id.as_str())
        .collect()
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// Where the names of added functions, methods and classes appear in the
/// head versions of the changed and scanned files, to tell "unused" from
/// "referenced but not called" (handlers passed as values, JSX, exports).
struct Mentions<'a> {
    /// name -> (path, byte offset)
    at: HashMap<&'a str, Vec<(&'a str, u32)>>,
}

impl<'a> Mentions<'a> {
    fn new(
        nodes: &'a [Node],
        files: &'a [ChangedFile],
        contents: &'a [FileContents],
        context: &'a [ContextFile],
    ) -> Self {
        let mut at: HashMap<&'a str, Vec<(&'a str, u32)>> = nodes
            .iter()
            .filter(|n| {
                n.state == NodeState::Added
                    && matches!(
                        n.kind,
                        DeclKind::Function | DeclKind::Method | DeclKind::Class
                    )
            })
            .map(|n| (n.name.as_str(), Vec::new()))
            .collect();
        if at.is_empty() {
            return Self { at };
        }
        let texts = files
            .iter()
            .zip(contents)
            .filter_map(|(f, c)| Some((f.path.as_str(), c.new.as_deref()?)))
            .chain(context.iter().map(|c| (c.path.as_str(), c.text.as_str())));
        for (path, text) in texts {
            let bytes = text.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if !is_ident_byte(bytes[i]) {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                if bytes[start].is_ascii_digit() {
                    continue;
                }
                if let Some(word) = text.get(start..i)
                    && let Some(list) = at.get_mut(word)
                {
                    list.push((path, u32::try_from(start).unwrap_or(u32::MAX)));
                }
            }
        }
        Self { at }
    }

    /// The node's name appears somewhere other than its own declaration.
    fn mentioned(&self, node: &Node) -> bool {
        let Some(list) = self.at.get(node.name.as_str()) else {
            return true;
        };
        let own = node.head.as_ref();
        list.iter().any(|&(path, offset)| {
            !own.is_some_and(|s| s.path == path && (s.start_byte..s.end_byte).contains(&offset))
        })
    }
}
