//! Declaration extraction: parse one file with tree-sitter and list the
//! functions, methods, types and fields it declares, with the facts needed to
//! tell how a declaration changed (signature, return type, body hash).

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

/// Parses `source` and returns its declarations in source order.
///
/// Declarations nested inside function bodies are skipped. With
/// `skip_tests`, test-only scopes (see `LanguageSupport::is_test_scope`) are
/// skipped too.
pub fn extract(lang: &dyn LanguageSupport, source: &str, skip_tests: bool) -> Result<Vec<RawDecl>> {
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
        let dropped = parent_info.is_some_and(|p| p.dropped || is_function(p.kind))
            || (skip_tests && lang.is_test_scope(c.node, bytes));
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
        });
    }
    Ok(decls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::by_id;
    use crate::model::LangId;

    fn names(lang: LangId, source: &str) -> Vec<(DeclKind, String)> {
        extract(by_id(lang), source, false)
            .unwrap()
            .into_iter()
            .map(|d| (d.kind, d.qualified_name))
            .collect()
    }

    fn one(lang: LangId, source: &str, qualified: &str) -> RawDecl {
        extract(by_id(lang), source, false)
            .unwrap()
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
        let decls = extract(by_id(LangId::Rust), RS, true).unwrap();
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
}
