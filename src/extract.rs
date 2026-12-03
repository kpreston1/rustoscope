//! Parse one file with tree-sitter and list the functions, methods, types and
//! fields it declares (with the facts needed to tell how a declaration
//! changed), the calls each declaration makes, and the file's imports.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use anyhow::{Context, Result};
use tree_sitter::{Node, Parser, QueryCursor, StreamingIterator};

use crate::lang::LanguageSupport;
use crate::model::DeclKind;

/// One declaration on one side (base or head) of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDecl {
    pub kind: DeclKind,
    pub name: String,
    /// Name with its containers, e.g. `Server.Start`, `api::Client::get`.
    pub qualified_name: String,
    /// Qualified name of the containing type or impl/receiver type.
    pub container: Option<String>,
    pub start_byte: u32,
    pub end_byte: u32,
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    /// Header up to the body (or the whole declaration if it has no body),
    /// whitespace collapsed, member declarations removed.
    pub signature: String,
    pub params: Option<String>,
    pub return_type: Option<String>,
    /// Declared type of a field, property or type alias.
    pub value_type: Option<String>,
    /// Hash of the whitespace-normalised body without member declarations;
    /// empty when there is no body.
    pub body_hash: String,
    /// How the body refers to its own receiver (`self`, `this`, Go `s`).
    pub self_name: Option<String>,
    /// Run by the runtime or a test framework (see
    /// `LanguageSupport::is_entrypoint`), so it needs no callers.
    pub entrypoint: bool,
}

/// A call written inside a declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawCall {
    pub callee: String,
    /// What qualifies the callee, whitespace collapsed: `pkg`, `self`,
    /// `a::B`, `this.store`.
    pub receiver: Option<String>,
    /// The receiver is a path (`a::B::f()`), never a value.
    pub receiver_is_path: bool,
    /// 1-based line of the callee name.
    pub line: u32,
    /// Index of the innermost declaration containing the call.
    pub caller: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportKind {
    /// One name from a module.
    Named,
    /// A whole module bound to a local name.
    Namespace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawImport {
    pub kind: ImportKind,
    /// Name visible in this file.
    pub local: String,
    /// Name in the source module (same as `local` unless renamed; the
    /// module's last segment for namespaces).
    pub name: String,
    /// Module as written, quotes removed: `./api`, `crate::fetch`,
    /// `github.com/org/repo/store`.
    pub source: String,
}

/// Everything extracted from one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extracted {
    pub decls: Vec<RawDecl>,
    pub calls: Vec<RawCall>,
    pub imports: Vec<RawImport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureKind {
    Decl(DeclKind),
    /// Rust `impl Type`: prefixes member names, not a node itself.
    Impl,
    /// Rust `mod` / TS `namespace`: prefixes member names, not a node itself.
    Module,
}

fn capture_kind(name: &str) -> Option<CaptureKind> {
    use CaptureKind::*;
    Some(match name.strip_prefix("decl.")? {
        "function" => Decl(DeclKind::Function),
        "method" => Decl(DeclKind::Method),
        "class" => Decl(DeclKind::Class),
        "struct" => Decl(DeclKind::Struct),
        "interface" => Decl(DeclKind::Interface),
        "trait" => Decl(DeclKind::Trait),
        "enum" => Decl(DeclKind::Enum),
        "field" => Decl(DeclKind::Field),
        "property" => Decl(DeclKind::Property),
        "type_alias" => Decl(DeclKind::TypeAlias),
        "impl" => Impl,
        "module" => Module,
        _ => return None,
    })
}

fn is_function(kind: CaptureKind) -> bool {
    matches!(
        kind,
        CaptureKind::Decl(DeclKind::Function | DeclKind::Method)
    )
}

fn makes_methods(kind: CaptureKind) -> bool {
    matches!(
        kind,
        CaptureKind::Impl
            | CaptureKind::Decl(
                DeclKind::Class | DeclKind::Struct | DeclKind::Interface | DeclKind::Trait
            )
    )
}

/// Collapses runs of whitespace to one space and trims.
pub fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex()[..16].to_owned()
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

struct Candidate<'t> {
    node: Node<'t>,
    kind: CaptureKind,
    name: String,
    receiver: Option<String>,
}

/// Text of `start..end` with `holes` (sorted, non-overlapping ranges inside
/// it) cut out.
fn text_without(source: &str, start: usize, end: usize, holes: &[(usize, usize)]) -> String {
    let mut out = String::new();
    let mut at = start;
    for &(h_start, h_end) in holes {
        if h_start < at || h_end > end {
            continue;
        }
        out.push_str(source.get(at..h_start).unwrap_or_default());
        out.push(' ');
        at = h_end;
    }
    out.push_str(source.get(at..end).unwrap_or_default());
    out
}

/// Package name a namespace import binds by default: the last segment of
/// the module path, ignoring Go major-version suffixes (`.../v2`, `yaml.v3`).
fn default_namespace(source: &str) -> String {
    let mut segs: Vec<&str> = source.split(['/', ':']).filter(|s| !s.is_empty()).collect();
    let is_version = |s: &str| {
        s.strip_prefix('v')
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    };
    if segs.len() > 1 && segs.last().is_some_and(|s| is_version(s)) {
        segs.pop();
    }
    let last = segs.last().copied().unwrap_or(source);
    match last.rsplit_once('.') {
        Some((name, version)) if is_version(version) => name.to_owned(),
        _ => last.to_owned(),
    }
}

/// Parses `source` and returns its declarations in source order, their
/// calls, and the file's imports.
///
/// Declarations nested inside function bodies are skipped; their calls
/// count as calls of the enclosing declaration. With `skip_tests`,
/// test-only scopes (see `LanguageSupport::is_test_scope`) and their calls
/// are skipped too.
pub fn extract(lang: &dyn LanguageSupport, source: &str, skip_tests: bool) -> Result<Extracted> {
    let mut parser = Parser::new();
    parser
        .set_language(lang.language())
        .context("loading tree-sitter grammar")?;
    let tree = parser
        .parse(source, None)
        .context("tree-sitter could not parse the file")?;
    let bytes = source.as_bytes();
    let text = |n: Node<'_>| source.get(n.byte_range()).unwrap_or_default().to_owned();

    let query = lang.decl_query();
    let capture_names = query.capture_names();
    let mut by_node: HashMap<usize, Candidate<'_>> = HashMap::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        let (mut decl, mut name, mut receiver) = (None, None, None);
        for cap in m.captures() {
            match capture_names[cap.index as usize] {
                "name" => name = Some(cap.node),
                "receiver" => receiver = Some(cap.node),
                other => {
                    if let Some(kind) = capture_kind(other) {
                        decl = Some((cap.node, kind));
                    }
                }
            }
        }
        let (Some((node, kind)), Some(name)) = (decl, name) else {
            continue;
        };
        let candidate = Candidate {
            node,
            kind,
            name: text(name),
            receiver: receiver.map(text),
        };
        match by_node.entry(node.id()) {
            Entry::Vacant(e) => {
                e.insert(candidate);
            }
            // The catch-all `type_alias` pattern loses to specific ones.
            Entry::Occupied(mut e) => {
                if e.get().kind == CaptureKind::Decl(DeclKind::TypeAlias)
                    && candidate.kind != e.get().kind
                {
                    e.insert(candidate);
                }
            }
        }
    }

    // Outer declarations first, so parents are resolved before children.
    let mut candidates: Vec<Candidate<'_>> = by_node.into_values().collect();
    candidates.sort_by_key(|c| (c.node.start_byte(), Reverse(c.node.end_byte())));
    let index: HashMap<usize, usize> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| (c.node.id(), i))
        .collect();

    struct Resolved {
        qualified: String,
        container: Option<String>,
        kind: CaptureKind,
        dropped: bool,
        parent: Option<usize>,
    }
    let mut resolved: Vec<Resolved> = Vec::with_capacity(candidates.len());
    let mut holes: Vec<Vec<(usize, usize)>> = vec![Vec::new(); candidates.len()];
    let mut test_scopes: Vec<(usize, usize)> = Vec::new();
    for c in &candidates {
        let mut parent = None;
        let mut ancestor = c.node.parent();
        while let Some(n) = ancestor {
            if let Some(&j) = index.get(&n.id()) {
                parent = Some(j);
                break;
            }
            ancestor = n.parent();
        }
        let parent_info = parent.map(|j| &resolved[j]);
        let test_scope = skip_tests && lang.is_test_scope(c.node, bytes);
        if test_scope {
            test_scopes.push((c.node.start_byte(), c.node.end_byte()));
        }
        let dropped = parent_info.is_some_and(|p| p.dropped || is_function(p.kind)) || test_scope;
        let container = parent_info
            .map(|p| p.qualified.clone())
            .or_else(|| c.receiver.clone());
        let qualified = match &container {
            Some(container) => format!("{container}{}{}", lang.separator(), c.name),
            None => c.name.clone(),
        };
        let mut kind = c.kind;
        if kind == CaptureKind::Decl(DeclKind::Function)
            && parent_info.is_some_and(|p| makes_methods(p.kind))
        {
            kind = CaptureKind::Decl(DeclKind::Method);
        }
        if !dropped
            && let Some(j) = parent
            && matches!(kind, CaptureKind::Decl(_))
        {
            holes[j].push((c.node.start_byte(), c.node.end_byte()));
        }
        resolved.push(Resolved {
            qualified,
            container,
            kind,
            dropped,
            parent,
        });
    }

    let mut decls = Vec::new();
    for (i, (c, r)) in candidates.iter().zip(&resolved).enumerate() {
        let CaptureKind::Decl(kind) = r.kind else {
            continue;
        };
        if r.dropped {
            continue;
        }
        // Members of a namespace/module are not "contained" by a node.
        let container = match r.parent.map(|j| resolved[j].kind) {
            Some(CaptureKind::Module) => None,
            _ => r.container.clone(),
        };
        let node = c.node;
        let holes = &holes[i];
        let function = lang.function_node(node);
        let (signature, body) = match function.child_by_field_name("body") {
            Some(body) => (
                normalize(
                    source
                        .get(node.start_byte()..body.start_byte())
                        .unwrap_or_default(),
                ),
                normalize(&text_without(
                    source,
                    body.start_byte(),
                    body.end_byte(),
                    holes,
                )),
            ),
            None => (
                normalize(&text_without(
                    source,
                    node.start_byte(),
                    node.end_byte(),
                    holes,
                )),
                String::new(),
            ),
        };
        let field_text =
            |n: Node<'_>, field: &str| n.child_by_field_name(field).map(|f| normalize(&text(f)));
        decls.push(RawDecl {
            kind,
            name: c.name.clone(),
            qualified_name: r.qualified.clone(),
            container,
            start_byte: to_u32(node.start_byte()),
            end_byte: to_u32(node.end_byte()),
            start_line: to_u32(node.start_position().row + 1),
            end_line: to_u32(node.end_position().row + 1),
            signature,
            params: field_text(function, "parameters"),
            return_type: lang
                .return_type_field()
                .and_then(|field| field_text(function, field)),
            value_type: matches!(
                kind,
                DeclKind::Field | DeclKind::Property | DeclKind::TypeAlias
            )
            .then(|| field_text(node, "type"))
            .flatten(),
            body_hash: if body.is_empty() {
                String::new()
            } else {
                hash(&body)
            },
            self_name: lang.self_name(node, bytes),
            entrypoint: lang.is_entrypoint(node, &c.name, bytes),
        });
    }

    let calls = calls(lang, &tree, source, &decls, &test_scopes);
    let imports = imports(lang, &tree, source);
    Ok(Extracted {
        decls,
        calls,
        imports,
    })
}

/// Index of the innermost declaration (in source order, outer first)
/// spanning `start..end`.
fn enclosing(decls: &[RawDecl], start: usize, end: usize) -> Option<usize> {
    let (start, end) = (to_u32(start), to_u32(end));
    let after = decls.partition_point(|d| d.start_byte <= start);
    (0..after)
        .rev()
        .find(|&i| decls[i].end_byte >= end && decls[i].start_byte <= start)
}

fn calls(
    lang: &dyn LanguageSupport,
    tree: &tree_sitter::Tree,
    source: &str,
    decls: &[RawDecl],
    test_scopes: &[(usize, usize)],
) -> Vec<RawCall> {
    let query = lang.call_query();
    let names = query.capture_names();
    let text = |n: Node<'_>| source.get(n.byte_range()).unwrap_or_default();
    let mut out = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), source.as_bytes());
    while let Some(m) = matches.next() {
        let (mut call, mut callee, mut receiver, mut is_path) = (None, None, None, false);
        for cap in m.captures() {
            match names[cap.index as usize] {
                "call" => call = Some(cap.node),
                "callee" => callee = Some(cap.node),
                "receiver" => receiver = Some(cap.node),
                "receiver.path" => {
                    receiver = Some(cap.node);
                    is_path = true;
                }
                _ => {}
            }
        }
        let (Some(call), Some(callee)) = (call, callee) else {
            continue;
        };
        let (start, end) = (call.start_byte(), call.end_byte());
        if test_scopes.iter().any(|&(s, e)| start >= s && end <= e) {
            continue;
        }
        // Calls outside any declaration (top-level statements) have no
        // caller node and are not tracked.
        let Some(caller) = enclosing(decls, start, end) else {
            continue;
        };
        out.push(RawCall {
            callee: text(callee).to_owned(),
            receiver: receiver.map(|r| normalize(text(r))),
            receiver_is_path: is_path,
            line: to_u32(callee.start_position().row + 1),
            caller,
        });
    }
    out
}

fn imports(lang: &dyn LanguageSupport, tree: &tree_sitter::Tree, source: &str) -> Vec<RawImport> {
    let query = lang.import_query();
    let names = query.capture_names();
    let text = |n: Node<'_>| {
        source
            .get(n.byte_range())
            .unwrap_or_default()
            .trim_matches(['"', '\'', '`'])
            .to_owned()
    };
    let mut out = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(query, tree.root_node(), source.as_bytes());
    while let Some(m) = matches.next() {
        let (mut kind, mut src, mut name, mut alias) = (None, None, None, None);
        for cap in m.captures() {
            match names[cap.index as usize] {
                "import.named" => kind = Some(ImportKind::Named),
                "import.namespace" => kind = Some(ImportKind::Namespace),
                "source" => src = Some(text(cap.node)),
                "name" => name = Some(text(cap.node)),
                "alias" => alias = Some(text(cap.node)),
                _ => {}
            }
        }
        let (Some(kind), Some(source)) = (kind, src) else {
            continue;
        };
        let (local, name) = match kind {
            ImportKind::Named => match (name, alias) {
                (Some(name), Some(alias)) => (alias, name),
                (Some(name), None) => (name.clone(), name),
                (None, Some(alias)) => (alias.clone(), alias),
                (None, None) => continue,
            },
            ImportKind::Namespace => {
                let name = default_namespace(&source);
                (alias.unwrap_or_else(|| name.clone()), name)
            }
        };
        // Go `_` and `.` imports bind nothing callable by name.
        if matches!(local.as_str(), "_" | ".") {
            continue;
        }
        out.push(RawImport {
            kind,
            local,
            name,
            source,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::by_id;
    use crate::model::LangId;

    fn names(lang: LangId, source: &str) -> Vec<(DeclKind, String)> {
        extract(by_id(lang), source, false)
            .unwrap()
            .decls
            .into_iter()
            .map(|d| (d.kind, d.qualified_name))
            .collect()
    }

    fn one(lang: LangId, source: &str, qualified: &str) -> RawDecl {
        extract(by_id(lang), source, false)
            .unwrap()
            .decls
            .into_iter()
            .find(|d| d.qualified_name == qualified)
            .unwrap_or_else(|| panic!("{qualified} not found"))
    }

    const GO: &str = r#"package store

type Store struct {
	DB   *sql.DB `json:"db"`
	name string
}

type ID string

type Getter interface {
	Get(id ID) (*Store, error)
}

func New(db *sql.DB) *Store {
	helper := func() {}
	helper()
	return &Store{DB: db}
}

func (s *Store) Get(id ID) (*Store, error) {
	return s, nil
}

func (s Store[T]) Generic() {}
"#;

    #[test]
    fn go_declarations() {
        use DeclKind::*;
        assert_eq!(
            names(LangId::Go, GO),
            [
                (Struct, "Store".to_owned()),
                (Field, "Store.DB".to_owned()),
                (Field, "Store.name".to_owned()),
                (TypeAlias, "ID".to_owned()),
                (Interface, "Getter".to_owned()),
                (Method, "Getter.Get".to_owned()),
                (Function, "New".to_owned()),
                (Method, "Store.Get".to_owned()),
                (Method, "Store.Generic".to_owned()),
            ]
        );
    }

    #[test]
    fn go_signature_parts() {
        let get = one(LangId::Go, GO, "Store.Get");
        assert_eq!(get.signature, "func (s *Store) Get(id ID) (*Store, error)");
        assert_eq!(get.params.as_deref(), Some("(id ID)"));
        assert_eq!(get.return_type.as_deref(), Some("(*Store, error)"));
        assert_eq!(get.container.as_deref(), Some("Store"));
        assert_eq!((get.start_line, get.end_line), (20, 22));
        assert!(!get.body_hash.is_empty());

        let field = one(LangId::Go, GO, "Store.DB");
        assert_eq!(field.value_type.as_deref(), Some("*sql.DB"));
        assert_eq!(field.body_hash, "");

        // Struct signature excludes its fields, so a field edit does not
        // count as a struct signature change.
        let store = one(LangId::Go, GO, "Store");
        assert_eq!(store.signature, "Store struct { }");
    }

    #[test]
    fn whitespace_only_edits_do_not_change_hashes() {
        let a = one(LangId::Go, "package p\nfunc F() int { return 1 }\n", "F");
        let b = one(
            LangId::Go,
            "package p\n\nfunc F()   int {\n\treturn   1\n}\n",
            "F",
        );
        assert_eq!(a.signature, b.signature);
        assert_eq!(a.body_hash, b.body_hash);
    }

    const TS: &str = r#"
export interface Props { title: string; onClose(): void }
export type Id = string;
export enum Color { Red, Green }
export class Panel extends Base {
  private count: number = 0;
  constructor(private readonly props: Props) { super(); }
  render(): string { return this.props.title; }
}
export function open(id: Id): Panel { return new Panel({ title: id, onClose() {} }); }
export const close = async (p: Panel): Promise<void> => { const inner = () => 1; inner(); };
namespace Util { export function pad(s: string) { return s; } }
"#;

    #[test]
    fn typescript_declarations() {
        use DeclKind::*;
        let got = names(LangId::TypeScript, TS);
        let want: Vec<(DeclKind, String)> = [
            (Interface, "Props"),
            (Property, "Props.title"),
            (Method, "Props.onClose"),
            (TypeAlias, "Id"),
            (Enum, "Color"),
            (Class, "Panel"),
            (Property, "Panel.count"),
            (Method, "Panel.constructor"),
            (Method, "Panel.render"),
            (Function, "open"),
            (Function, "close"),
            (Function, "Util.pad"),
        ]
        .into_iter()
        .map(|(k, n)| (k, n.to_owned()))
        .collect();
        assert_eq!(got, want);

        let close = one(LangId::TypeScript, TS, "close");
        assert_eq!(close.params.as_deref(), Some("(p: Panel)"));
        assert_eq!(close.return_type.as_deref(), Some(": Promise<void>"));
        assert_eq!(one(LangId::TypeScript, TS, "Util.pad").container, None);
        assert_eq!(
            one(LangId::TypeScript, TS, "Panel.count")
                .value_type
                .as_deref(),
            Some(": number")
        );
    }

    #[test]
    fn tsx_and_javascript() {
        let tsx = "export function App(): JSX.Element { return <div className=\"x\">hi</div>; }\n";
        assert_eq!(
            names(LangId::Tsx, tsx),
            [(DeclKind::Function, "App".to_owned())]
        );
        let js =
            "class A { x = 1; run() { return 2 } }\nconst f = function () {};\nfunction* g() {}\n";
        use DeclKind::*;
        assert_eq!(
            names(LangId::JavaScript, js),
            [
                (Class, "A".to_owned()),
                (Property, "A.x".to_owned()),
                (Method, "A.run".to_owned()),
                (Function, "f".to_owned()),
                (Function, "g".to_owned()),
            ]
        );
    }

    const RS: &str = r#"
pub struct Client { pub base: String, retries: u8 }
pub enum Mode { Fast, Slow }
pub trait Fetch { fn get(&self, url: &str) -> Result<String>; }
impl Fetch for Client {
    fn get(&self, url: &str) -> Result<String> { Ok(url.into()) }
}
impl<T> Wrapper<T> { pub fn new(t: T) -> Self { Self(t) } }
pub fn run() { fn nested() {} nested() }
mod api { pub fn call() {} }
#[cfg(test)]
mod tests { #[test] fn it_works() {} }
"#;

    #[test]
    fn rust_declarations() {
        use DeclKind::*;
        let got = names(LangId::Rust, RS);
        let want: Vec<(DeclKind, String)> = [
            (Struct, "Client"),
            (Field, "Client::base"),
            (Field, "Client::retries"),
            (Enum, "Mode"),
            (Trait, "Fetch"),
            (Method, "Fetch::get"),
            (Method, "Client::get"),
            (Method, "Wrapper::new"),
            (Function, "run"),
            (Function, "api::call"),
            (Function, "tests::it_works"),
        ]
        .into_iter()
        .map(|(k, n)| (k, n.to_owned()))
        .collect();
        assert_eq!(got, want);
        assert_eq!(
            one(LangId::Rust, RS, "Client::get").return_type.as_deref(),
            Some("Result<String>")
        );
    }

    #[test]
    fn rust_test_modules_skipped_when_asked() {
        let decls = extract(by_id(LangId::Rust), RS, true).unwrap().decls;
        assert!(
            decls
                .iter()
                .all(|d| !d.qualified_name.starts_with("tests::"))
        );
        assert!(decls.iter().any(|d| d.qualified_name == "api::call"));
    }

    #[test]
    fn syntax_errors_still_yield_declarations() {
        let src = "package p\nfunc A() {}\nfunc B( {\nfunc C() {}\n";
        let got = names(LangId::Go, src);
        assert!(
            got.contains(&(DeclKind::Function, "A".to_owned())),
            "{got:?}"
        );
    }

    fn calls(lang: LangId, source: &str) -> Vec<(String, String, Option<String>, bool, u32)> {
        let facts = extract(by_id(lang), source, false).unwrap();
        facts
            .calls
            .iter()
            .map(|c| {
                (
                    facts.decls[c.caller].qualified_name.clone(),
                    c.callee.clone(),
                    c.receiver.clone(),
                    c.receiver_is_path,
                    c.line,
                )
            })
            .collect()
    }

    fn imports(lang: LangId, source: &str) -> Vec<(ImportKind, String, String, String)> {
        extract(by_id(lang), source, false)
            .unwrap()
            .imports
            .into_iter()
            .map(|i| (i.kind, i.local, i.name, i.source))
            .collect()
    }

    fn call(
        caller: &str,
        callee: &str,
        receiver: Option<&str>,
        path: bool,
        line: u32,
    ) -> (String, String, Option<String>, bool, u32) {
        (
            caller.into(),
            callee.into(),
            receiver.map(Into::into),
            path,
            line,
        )
    }

    #[test]
    fn go_calls_and_imports() {
        let src = "package api\n\nimport (\n\t\"fmt\"\n\tst \"github.com/org/repo/store\"\n\t\"gopkg.in/yaml.v3\"\n\t\"github.com/org/repo/v2\"\n\t_ \"embed\"\n)\n\nfunc (h *H) Serve() {\n\tdone := func() { fmt.Println() }\n\th.store.Get(st.Key())\n\tdone()\n}\n\nvar x = setup()\n";
        assert_eq!(
            calls(LangId::Go, src),
            [
                call("H.Serve", "Println", Some("fmt"), false, 12),
                call("H.Serve", "Get", Some("h.store"), false, 13),
                call("H.Serve", "Key", Some("st"), false, 13),
                call("H.Serve", "done", None, false, 14),
            ],
            "calls in closures count for the enclosing method; top-level calls are skipped"
        );
        let facts = extract(by_id(LangId::Go), src, false).unwrap();
        assert_eq!(facts.decls[0].self_name.as_deref(), Some("h"));
        use ImportKind::Namespace;
        let ns = |local: &str, name: &str, source: &str| {
            (
                Namespace,
                local.to_owned(),
                name.to_owned(),
                source.to_owned(),
            )
        };
        assert_eq!(
            imports(LangId::Go, src),
            [
                ns("fmt", "fmt", "fmt"),
                ns("st", "store", "github.com/org/repo/store"),
                ns("yaml", "yaml", "gopkg.in/yaml.v3"),
                ns("repo", "repo", "github.com/org/repo/v2"),
            ]
        );
    }

    #[test]
    fn typescript_calls_and_imports() {
        let src = "import Panel, { open, close as shut } from './panel';\nimport * as api from \"../api\";\nclass A {\n  run() { this.go(); api.get(); new Panel(); }\n}\nexport const f = () => shut();\n";
        assert_eq!(
            calls(LangId::TypeScript, src),
            [
                call("A.run", "go", Some("this"), false, 4),
                call("A.run", "get", Some("api"), false, 4),
                call("A.run", "Panel", None, false, 4),
                call("f", "shut", None, false, 6),
            ]
        );
        use ImportKind::*;
        let imp = |kind, local: &str, name: &str, source: &str| {
            (kind, local.to_owned(), name.to_owned(), source.to_owned())
        };
        let mut got = imports(LangId::TypeScript, src);
        got.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(
            got,
            [
                imp(Named, "Panel", "Panel", "./panel"),
                imp(Namespace, "api", "api", "../api"),
                imp(Named, "open", "open", "./panel"),
                imp(Named, "shut", "close", "./panel"),
            ]
        );
        let jsx = "export function App() { return <Panel title=\"x\"><Row /></Panel>; }\n";
        let got: Vec<String> = calls(LangId::Tsx, jsx).into_iter().map(|c| c.1).collect();
        assert_eq!(got, ["Panel", "Row"]);
    }

    #[test]
    fn rust_calls_and_imports() {
        let src = "use crate::fetch::{git::Git, blob as b};\nuse std::sync::Arc;\nimpl S {\n    fn go(&self) {\n        self.run();\n        Self::make();\n        Git::discover::<u8>();\n        helper();\n        b::read();\n    }\n}\n";
        assert_eq!(
            calls(LangId::Rust, src),
            [
                call("S::go", "run", Some("self"), false, 5),
                call("S::go", "make", Some("Self"), true, 6),
                call("S::go", "discover", Some("Git"), true, 7),
                call("S::go", "helper", None, false, 8),
                call("S::go", "read", Some("b"), true, 9),
            ]
        );
        let facts = extract(by_id(LangId::Rust), src, false).unwrap();
        assert_eq!(facts.decls[0].self_name.as_deref(), Some("self"));
        use ImportKind::Named;
        let imp = |local: &str, name: &str, source: &str| {
            (Named, local.to_owned(), name.to_owned(), source.to_owned())
        };
        assert_eq!(
            imports(LangId::Rust, src),
            [
                imp("b", "blob", "crate::fetch"),
                imp("Arc", "Arc", "std::sync"),
            ],
            "nested paths inside a use list (`git::Git`) are not handled"
        );
    }

    #[test]
    fn entrypoints() {
        let rs = "fn main() {}\n#[test]\nfn a() {}\n#[tokio::test]\n// note\nasync fn b() {}\n#[inline]\nfn c() {}\n";
        let got: Vec<(String, bool)> = extract(by_id(LangId::Rust), rs, false)
            .unwrap()
            .decls
            .into_iter()
            .map(|d| (d.name, d.entrypoint))
            .collect();
        let want = [("main", true), ("a", true), ("b", true), ("c", false)];
        assert_eq!(got, want.map(|(n, e)| (n.to_owned(), e)));

        let go = "package p\nfunc TestX(t *testing.T) {}\nfunc init() {}\nfunc Run() {}\n";
        let got: Vec<bool> = extract(by_id(LangId::Go), go, false)
            .unwrap()
            .decls
            .into_iter()
            .map(|d| d.entrypoint)
            .collect();
        assert_eq!(got, [true, true, false]);
    }

    #[test]
    fn calls_in_skipped_test_modules_are_dropped() {
        let src = "fn a() { b() }\nfn b() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() { super::a() }\n}\n";
        assert_eq!(
            extract(by_id(LangId::Rust), src, false)
                .unwrap()
                .calls
                .len(),
            2
        );
        assert_eq!(
            extract(by_id(LangId::Rust), src, true).unwrap().calls.len(),
            1
        );
    }
}
