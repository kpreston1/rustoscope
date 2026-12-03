//! Heuristic, import-aware call resolution: turns the call sites found by
//! `extract` into edges between graph nodes.
//!
//! There is no type checker here. A call resolves when the syntax pins its
//! target down (same scope, the caller's own receiver, an explicit import,
//! a `Type::method` path); those edges are `Resolved`. A method call on a
//! value (`x.Get()`) is matched by name only when exactly one method in the
//! repo has that name, and only for names the whole repo was searched for;
//! those edges are `Inferred`. Everything else is dropped.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::extract::{Extracted, ImportKind, RawCall, RawDecl, RawImport};
use crate::lang::LanguageSupport;
use crate::model::{CallSite, Confidence, DeclKind, Edge, EdgeState, Side};

/// One file on one side of the PR, ready for resolution.
pub struct SourceFile<'a> {
    pub path: &'a str,
    pub lang: &'static dyn LanguageSupport,
    pub facts: &'a Extracted,
    /// Node id of each declaration in `facts.decls`.
    pub ids: Vec<String>,
    /// Declarations of this file are graph nodes (the PR changes it). Calls
    /// into other files' declarations are not kept as edges.
    pub in_graph: bool,
    /// Lines the PR added (head side) or removed (base side) in this file.
    pub changed_lines: HashSet<u32>,
}

/// A declaration that no longer exists on the head side but that head code
/// may still call by its old name (removed or renamed declarations).
pub struct Fallback<'a> {
    pub path: &'a str,
    pub lang: &'static dyn LanguageSupport,
    pub decl: &'a RawDecl,
    pub id: &'a str,
}

/// A call from one node to another, before merging sides into edges.
#[derive(Debug, Clone)]
pub struct Hit {
    pub from: String,
    pub to: String,
    pub confidence: Confidence,
    pub site: CallSite,
}

#[derive(Clone, Copy)]
struct Target<'a> {
    path: &'a str,
    scope: &'a str,
    lang: &'static dyn LanguageSupport,
    decl: &'a RawDecl,
    id: &'a str,
    in_graph: bool,
    fallback: bool,
}

fn callable(kind: DeclKind) -> bool {
    matches!(
        kind,
        DeclKind::Function | DeclKind::Method | DeclKind::Class
    )
}

/// Module part of a declaration's qualified name: the qualified name minus
/// its own name and minus its container type, if any.
fn inline_module<'a>(decl: &'a RawDecl, sep: &str) -> &'a str {
    let base = decl
        .container
        .as_deref()
        .unwrap_or(decl.qualified_name.as_str());
    base.rsplit_once(sep).map_or("", |(module, _)| module)
}

struct FileImports<'a> {
    named: HashMap<&'a str, &'a RawImport>,
    namespaces: HashMap<&'a str, &'a RawImport>,
}

impl<'a> FileImports<'a> {
    fn new(imports: &'a [RawImport]) -> Self {
        let mut named = HashMap::new();
        let mut namespaces = HashMap::new();
        for imp in imports {
            match imp.kind {
                ImportKind::Named => named.insert(imp.local.as_str(), imp),
                ImportKind::Namespace => namespaces.insert(imp.local.as_str(), imp),
            };
        }
        Self { named, namespaces }
    }
}

struct Index<'a> {
    by_name: HashMap<&'a str, Vec<Target<'a>>>,
    /// Names every repo file was searched for, so the candidate list for
    /// them is complete and "the only declaration with this name" is a fair
    /// guess.
    complete: &'a HashSet<String>,
}

/// Prefers live declarations over fallbacks, then the caller's own file.
fn pick<'a>(cands: Vec<Target<'a>>, from: &str) -> Option<Target<'a>> {
    let live: Vec<Target<'a>> = cands.iter().copied().filter(|t| !t.fallback).collect();
    let pool = if live.is_empty() { cands } else { live };
    pool.iter()
        .copied()
        .find(|t| t.path == from)
        .or_else(|| pool.first().copied())
}

/// Like `pick`, but only when the choice is unambiguous.
fn unique<'a>(cands: Vec<Target<'a>>) -> Option<Target<'a>> {
    let live: Vec<Target<'a>> = cands.iter().copied().filter(|t| !t.fallback).collect();
    let pool = if live.is_empty() { cands } else { live };
    match pool.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

impl<'a> Index<'a> {
    fn named(&self, name: &str, lang: &dyn LanguageSupport) -> Vec<Target<'a>> {
        self.by_name
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|t| callable(t.decl.kind) && t.lang.family() == lang.family())
            .collect()
    }

    fn resolve(
        &self,
        file: &SourceFile<'_>,
        scope: &str,
        imports: &FileImports<'_>,
        call: &RawCall,
    ) -> Option<(Target<'a>, Confidence)> {
        let lang = file.lang;
        let sep = lang.separator();
        let callee = call.callee.as_str();
        let caller = file.facts.decls.get(call.caller)?;
        let module_ok = |t: &Target<'_>, hint: &str| {
            lang.module_matches(hint, file.path, t.path, inline_module(t.decl, sep))
        };

        let Some(receiver) = call.receiver.as_deref() else {
            // Imported by name: resolves into that module or is external.
            if let Some(imp) = imports.named.get(callee) {
                let cands = self
                    .named(&imp.name, lang)
                    .into_iter()
                    .filter(|t| t.decl.kind != DeclKind::Method && module_ok(t, &imp.source))
                    .collect();
                return pick(cands, file.path).map(|t| (t, Confidence::Resolved));
            }
            let local: Vec<Target<'a>> = self
                .named(callee, lang)
                .into_iter()
                .filter(|t| t.decl.kind != DeclKind::Method && t.scope == scope)
                .collect();
            if let Some(t) = pick(local, file.path) {
                return Some((t, Confidence::Resolved));
            }
            // Modules make an unimported name from another file unreachable;
            // a match elsewhere is far more likely a local closure or
            // variable than a real target.
            return None;
        };

        // The caller's own receiver: `self.f()`, `this.f()`, Go `s.f()`,
        // Rust `Self::f()`.
        let own = caller.self_name.as_deref() == Some(receiver)
            || (call.receiver_is_path && receiver == "Self");
        if own && let Some(container) = caller.container.as_deref() {
            let cands = self
                .named(callee, lang)
                .into_iter()
                .filter(|t| {
                    t.decl.container.as_deref() == Some(container)
                        && (t.scope == scope || !lang.container_scoped())
                })
                .collect();
            if let Some(t) = pick(cands, file.path) {
                return Some((t, Confidence::Resolved));
            }
        }

        // A namespace import (`pkg.F()`, `api.get()`): resolves into that
        // module or is external.
        if let Some(imp) = imports.namespaces.get(receiver) {
            let cands = self
                .named(callee, lang)
                .into_iter()
                .filter(|t| t.decl.container.is_none() && module_ok(t, &imp.source))
                .collect();
            return pick(cands, file.path).map(|t| (t, Confidence::Resolved));
        }

        // `Type::f()`, `Type.f()`, `ns.f()`, `mod::f()`: the qualified name
        // ends with the receiver's last segment and the callee.
        let mut segs = receiver.rsplit(sep);
        let last = segs.next().unwrap_or(receiver);
        let first = receiver.split(sep).next().unwrap_or(receiver);
        let via_import = imports.named.get(first).copied();
        let suffix = format!("{last}{sep}{callee}");
        let qualified: Vec<Target<'a>> = self
            .named(callee, lang)
            .into_iter()
            .filter(|t| {
                let q = &t.decl.qualified_name;
                q == &suffix || q.ends_with(&format!("{sep}{suffix}"))
            })
            .collect();
        if !qualified.is_empty() {
            let narrowed: Vec<Target<'a>> = match via_import {
                Some(imp) => qualified
                    .iter()
                    .copied()
                    .filter(|t| module_ok(t, &imp.source))
                    .collect(),
                None => qualified.clone(),
            };
            if let Some(t) = unique(narrowed.clone()) {
                return Some((t, Confidence::Resolved));
            }
            let same_scope = narrowed.into_iter().filter(|t| t.scope == scope).collect();
            if let Some(t) = unique(same_scope) {
                return Some((t, Confidence::Resolved));
            }
        }

        // A module path (`crate::util::f()`, `util::f()` after `use`).
        if call.receiver_is_path {
            let hint = match via_import {
                Some(imp) => {
                    let rest = receiver.strip_prefix(first).unwrap_or("");
                    format!("{}{sep}{}{rest}", imp.source, imp.name)
                }
                None => receiver.to_owned(),
            };
            let cands = self
                .named(callee, lang)
                .into_iter()
                .filter(|t| t.decl.container.is_none() && module_ok(t, &hint))
                .collect();
            if let Some(t) = pick(cands, file.path) {
                return Some((t, Confidence::Resolved));
            }
            return None;
        }

        // A method on some value: a guess, and only when the name is unique
        // across the whole repo.
        if !self.complete.contains(callee) {
            return None;
        }
        let methods = self
            .named(callee, lang)
            .into_iter()
            .filter(|t| t.decl.kind == DeclKind::Method)
            .collect();
        unique(methods).map(|t| (t, Confidence::Inferred))
    }
}

/// Resolves every call on one side. Only calls whose target is a graph node
/// are returned; self-calls (recursion) are dropped.
pub fn resolve_side(
    side: Side,
    files: &[SourceFile<'_>],
    fallbacks: &[Fallback<'_>],
    complete: &HashSet<String>,
) -> Vec<Hit> {
    let scopes: Vec<String> = files.iter().map(|f| f.lang.scope(f.path)).collect();
    let fallback_scopes: Vec<String> = fallbacks.iter().map(|f| f.lang.scope(f.path)).collect();

    let mut by_name: HashMap<&str, Vec<Target<'_>>> = HashMap::new();
    for (f, scope) in files.iter().zip(&scopes) {
        for (decl, id) in f.facts.decls.iter().zip(&f.ids) {
            by_name.entry(&decl.name).or_default().push(Target {
                path: f.path,
                scope,
                lang: f.lang,
                decl,
                id,
                in_graph: f.in_graph,
                fallback: false,
            });
        }
    }
    for (f, scope) in fallbacks.iter().zip(&fallback_scopes) {
        by_name.entry(&f.decl.name).or_default().push(Target {
            path: f.path,
            scope,
            lang: f.lang,
            decl: f.decl,
            id: f.id,
            in_graph: true,
            fallback: true,
        });
    }
    let index = Index { by_name, complete };

    let mut hits = Vec::new();
    for (f, scope) in files.iter().zip(&scopes) {
        let imports = FileImports::new(&f.facts.imports);
        for call in &f.facts.calls {
            let Some((target, confidence)) = index.resolve(f, scope, &imports, call) else {
                continue;
            };
            let Some(from) = f.ids.get(call.caller) else {
                continue;
            };
            if !target.in_graph || from.is_empty() || target.id.is_empty() || from == target.id {
                continue;
            }
            hits.push(Hit {
                from: from.clone(),
                to: target.id.to_owned(),
                confidence,
                site: CallSite {
                    side,
                    path: f.path.to_owned(),
                    line: call.line,
                    callee: call.callee.clone(),
                    line_changed: f.changed_lines.contains(&call.line),
                },
            });
        }
    }
    hits
}

fn edge_id(from: &str, to: &str) -> String {
    let id = blake3::hash(format!("{from}\0{to}").as_bytes());
    format!("e{}", &id.to_hex()[..12])
}

/// Merges both sides' hits into edges, one per (caller, callee) pair.
pub fn build_edges(base: Vec<Hit>, head: Vec<Hit>) -> Vec<Edge> {
    struct Acc {
        in_base: bool,
        in_head: bool,
        confidence: Confidence,
        sites: Vec<CallSite>,
    }
    let mut acc: BTreeMap<(String, String), Acc> = BTreeMap::new();
    for hit in base.into_iter().chain(head) {
        let entry = acc.entry((hit.from, hit.to)).or_insert(Acc {
            in_base: false,
            in_head: false,
            confidence: Confidence::Resolved,
            sites: Vec::new(),
        });
        match hit.site.side {
            Side::Base => entry.in_base = true,
            Side::Head => entry.in_head = true,
        }
        entry.confidence = entry.confidence.max(hit.confidence);
        entry.sites.push(hit.site);
    }
    acc.into_iter()
        .map(|((from, to), a)| {
            let state = match (a.in_base, a.in_head) {
                (true, true) => EdgeState::Unchanged,
                (false, true) => EdgeState::Added,
                _ => EdgeState::Removed,
            };
            Edge {
                id: edge_id(&from, &to),
                from,
                to,
                state,
                confidence: a.confidence,
                call_sites: a.sites,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::extract;
    use crate::lang::by_id;
    use crate::model::LangId;

    /// Resolves the head side of in-memory files whose declarations are all
    /// graph nodes; ids are the qualified names. Returns (from, to,
    /// confidence) triples.
    fn resolve(lang: LangId, files: &[(&str, &str)]) -> Vec<(String, String, Confidence)> {
        let lang = by_id(lang);
        let facts: Vec<Extracted> = files
            .iter()
            .map(|(_, src)| extract(lang, src, false).unwrap())
            .collect();
        let sources: Vec<SourceFile<'_>> = files
            .iter()
            .zip(&facts)
            .map(|((path, _), facts)| SourceFile {
                path,
                lang,
                facts,
                ids: facts
                    .decls
                    .iter()
                    .map(|d| format!("{path}#{}", d.qualified_name))
                    .collect(),
                in_graph: true,
                changed_lines: HashSet::new(),
            })
            .collect();
        let complete: HashSet<String> = facts
            .iter()
            .flat_map(|f| f.decls.iter().map(|d| d.name.clone()))
            .collect();
        let mut out: Vec<_> = resolve_side(Side::Head, &sources, &[], &complete)
            .into_iter()
            .map(|h| (h.from, h.to, h.confidence))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn edge(from: &str, to: &str, c: Confidence) -> (String, String, Confidence) {
        (from.to_owned(), to.to_owned(), c)
    }

    #[test]
    fn go_package_imports_receivers_and_guesses() {
        use Confidence::*;
        let got = resolve(
            LangId::Go,
            &[
                (
                    "app/store/store.go",
                    "package store\n\
                     type Store struct{}\n\
                     func New() *Store { return helper() }\n\
                     func helper() *Store { return nil }\n\
                     func (s *Store) Get() string { return s.name() }\n\
                     func (s *Store) name() string { return \"\" }\n\
                     func (s *Store) Put() {}\n",
                ),
                (
                    "app/api/api.go",
                    "package api\n\
                     import (\n\"github.com/org/repo/app/store\"\nlog \"github.com/x/logger\"\n)\n\
                     func Handle() {\n\
                       st := store.New()\n\
                       st.Get()\n\
                       st.Put()\n\
                       log.New()\n\
                       fmt.Println()\n\
                     }\n\
                     func helper() {}\n",
                ),
            ],
        );
        assert_eq!(
            got,
            [
                edge("app/api/api.go#Handle", "app/store/store.go#New", Resolved),
                edge(
                    "app/api/api.go#Handle",
                    "app/store/store.go#Store.Get",
                    Inferred
                ),
                edge(
                    "app/api/api.go#Handle",
                    "app/store/store.go#Store.Put",
                    Inferred
                ),
                edge(
                    "app/store/store.go#New",
                    "app/store/store.go#helper",
                    Resolved
                ),
                edge(
                    "app/store/store.go#Store.Get",
                    "app/store/store.go#Store.name",
                    Resolved
                ),
            ]
        );
    }

    #[test]
    fn ambiguous_method_names_are_not_guessed() {
        let got = resolve(
            LangId::Go,
            &[
                (
                    "a/a.go",
                    "package a\ntype A struct{}\nfunc (x A) Close() {}\n",
                ),
                (
                    "b/b.go",
                    "package b\ntype B struct{}\nfunc (x B) Close() {}\nfunc Use(v any) { v.Close() }\n",
                ),
            ],
        );
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn typescript_imports_and_this() {
        use Confidence::*;
        let got = resolve(
            LangId::TypeScript,
            &[
                (
                    "web/api/client.ts",
                    "export class Client {\n  get(): string { return this.base(); }\n  base(): string { return ''; }\n  static make(): Client { return new Client(); }\n}\nexport function fetchAll() {}\n",
                ),
                ("web/api/index.ts", "export function boot() {}\n"),
                (
                    "web/app.ts",
                    "import { Client, fetchAll as all } from './api/client';\nimport * as api from './api';\nimport { boot } from 'some-package';\nexport function main() {\n  const c = Client.make();\n  all();\n  api.boot();\n  boot();\n}\n",
                ),
            ],
        );
        assert_eq!(
            got,
            [
                edge(
                    "web/api/client.ts#Client.get",
                    "web/api/client.ts#Client.base",
                    Resolved
                ),
                edge(
                    "web/api/client.ts#Client.make",
                    "web/api/client.ts#Client",
                    Resolved
                ),
                edge("web/app.ts#main", "web/api/client.ts#Client.make", Resolved),
                edge("web/app.ts#main", "web/api/client.ts#fetchAll", Resolved),
                edge("web/app.ts#main", "web/api/index.ts#boot", Resolved),
            ]
        );
    }

    #[test]
    fn rust_paths_self_and_use() {
        use Confidence::*;
        let got = resolve(
            LangId::Rust,
            &[
                (
                    "src/fetch/git.rs",
                    "pub struct Git;\nimpl Git {\n  pub fn open() -> Self { Self::init() }\n  fn init() -> Self { Git }\n  pub fn run(&self) { self.log() }\n  fn log(&self) {}\n}\npub fn helper() {}\n",
                ),
                (
                    "src/main.rs",
                    "use crate::fetch::git::{Git, helper as h};\nmod util { pub fn trim() {} }\nfn main() {\n  let g = Git::open();\n  g.run();\n  h();\n  crate::fetch::git::helper();\n  util::trim();\n  Vec::new();\n}\n",
                ),
            ],
        );
        assert_eq!(
            got,
            [
                edge(
                    "src/fetch/git.rs#Git::open",
                    "src/fetch/git.rs#Git::init",
                    Resolved
                ),
                edge(
                    "src/fetch/git.rs#Git::run",
                    "src/fetch/git.rs#Git::log",
                    Resolved
                ),
                edge("src/main.rs#main", "src/fetch/git.rs#Git::open", Resolved),
                edge("src/main.rs#main", "src/fetch/git.rs#Git::run", Inferred),
                edge("src/main.rs#main", "src/fetch/git.rs#helper", Resolved),
                edge("src/main.rs#main", "src/main.rs#util::trim", Resolved),
            ]
        );
    }

    #[test]
    fn edges_merge_sides() {
        let site = |side, line| CallSite {
            side,
            path: "a.go".into(),
            line,
            callee: "f".into(),
            line_changed: false,
        };
        let hit = |from: &str, to: &str, side, c| Hit {
            from: from.into(),
            to: to.into(),
            confidence: c,
            site: site(side, 1),
        };
        let edges = build_edges(
            vec![
                hit("a", "b", Side::Base, Confidence::Resolved),
                hit("a", "c", Side::Base, Confidence::Resolved),
            ],
            vec![
                hit("a", "b", Side::Head, Confidence::Inferred),
                hit("a", "d", Side::Head, Confidence::Resolved),
            ],
        );
        let summary: Vec<_> = edges
            .iter()
            .map(|e| (e.to.as_str(), e.state, e.confidence, e.call_sites.len()))
            .collect();
        assert_eq!(
            summary,
            [
                ("b", EdgeState::Unchanged, Confidence::Inferred, 2),
                ("c", EdgeState::Removed, Confidence::Resolved, 1),
                ("d", EdgeState::Added, Confidence::Resolved, 1),
            ]
        );
        assert_eq!(
            edges[0].id,
            build_edges(
                vec![],
                vec![hit("a", "b", Side::Head, Confidence::Resolved)]
            )[0]
            .id
        );
    }
}
