//! Per-language support. Each language is one module implementing
//! [`LanguageSupport`] plus a tree-sitter query file in
//! `queries/<lang>/decls.scm`.
//!
//! # Query capture conventions
//!
//! - `@decl.<kind>` marks a declaration node. Kinds: `function`, `method`,
//!   `class`, `struct`, `interface`, `trait`, `enum`, `field`, `property`,
//!   `type_alias`, plus two transparent kinds that only prefix member names:
//!   `impl` (Rust `impl Type`) and `module` (Rust `mod`, TS `namespace`).
//! - `@name` is the declaration's name node (required).
//! - `@receiver` names the type a method belongs to when the method is not
//!   nested inside it (Go).
//!
//! If one node matches several patterns, the most specific kind wins
//! (`type_alias` loses to everything else).
//!
//! `calls.scm`: `@call` marks a call (or JSX element), `@callee` the called
//! name, and optional `@receiver` whatever qualifies it (`pkg` in
//! `pkg.F()`, `self` in `self.f()`). Use `@receiver.path` instead when the
//! qualifier is syntactically a path, never a value (`a::B` in `a::B::new()`).
//!
//! `imports.scm`: `@import.named` binds one imported name (`@name`, or the
//! local `@alias` when there is no `@name`) from module `@source`, optionally
//! renamed to `@alias`. `@import.namespace` binds a whole module (`@source`)
//! to a local name (`@alias`, or the last path segment of `@source`).

mod go;
mod javascript;
mod rust;
mod typescript;

use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

use crate::model::LangId;

pub trait LanguageSupport: Send + Sync {
    fn id(&self) -> LangId;

    /// File extensions without the dot.
    fn extensions(&self) -> &'static [&'static str];

    fn language(&self) -> &Language;

    /// Compiled `decls.scm`.
    fn decl_query(&self) -> &Query;

    /// Declarations are matched between base and head within a scope. Go
    /// matches across the files of a package (its directory); other
    /// languages match within a file.
    fn scope(&self, path: &str) -> String {
        path.to_owned()
    }

    /// Joins container and member names in qualified names.
    fn separator(&self) -> &'static str {
        "."
    }

    /// Field holding a function's return type, if the grammar has one.
    fn return_type_field(&self) -> Option<&'static str> {
        None
    }

    /// For declarations whose function lives inside a wrapper node (e.g.
    /// `const f = () => {}`), returns the function node; otherwise `decl`.
    fn function_node<'t>(&self, decl: Node<'t>) -> Node<'t> {
        decl
    }

    /// True if this declaration is test-only code that should be skipped
    /// when tests are excluded (e.g. Rust `#[cfg(test)] mod tests`).
    fn is_test_scope(&self, _decl: Node<'_>, _source: &[u8]) -> bool {
        false
    }

    /// Languages that can call each other's declarations share a family
    /// (TypeScript, TSX and JavaScript); calls never resolve across families.
    fn family(&self) -> &'static str;

    /// Compiled `calls.scm`.
    fn call_query(&self) -> &Query;

    /// Compiled `imports.scm`.
    fn import_query(&self) -> &Query;

    /// The name a method body uses for its own receiver: `self`, `this`, or
    /// the Go receiver variable. `None` for plain functions.
    fn self_name(&self, _decl: Node<'_>, _source: &[u8]) -> Option<String> {
        None
    }

    /// Whether `hint` (an import source or a call's path qualifier, as
    /// written in file `from`) names the module that declares `qualified`
    /// in file `candidate`.
    /// `inline_module` is the module part of the candidate's qualified name
    /// (Rust `mod api { ... }`, TS `namespace Util`), possibly empty.
    fn module_matches(&self, hint: &str, from: &str, candidate: &str, inline_module: &str) -> bool;

    /// True if a type's methods must live in the type's own scope (Go: a
    /// method is declared in its type's package). Rust `impl` blocks and TS
    /// classes have no such rule across files.
    fn container_scoped(&self) -> bool {
        false
    }

    /// Declarations called by the runtime or a test framework rather than by
    /// code in the repo (`main`, Go `TestXxx`, Rust `#[test]` functions).
    fn is_entrypoint(&self, _decl: Node<'_>, _name: &str, _source: &[u8]) -> bool {
        false
    }
}

static GO: go::Go = go::Go;
static TYPESCRIPT: typescript::TypeScript = typescript::TypeScript;
static TSX: typescript::Tsx = typescript::Tsx;
static JAVASCRIPT: javascript::JavaScript = javascript::JavaScript;
static RUST: rust::Rust = rust::Rust;

/// Every supported language.
pub fn all() -> [&'static dyn LanguageSupport; 5] {
    [&GO, &TYPESCRIPT, &TSX, &JAVASCRIPT, &RUST]
}

pub fn by_id(id: LangId) -> &'static dyn LanguageSupport {
    match id {
        LangId::Go => &GO,
        LangId::TypeScript => &TYPESCRIPT,
        LangId::Tsx => &TSX,
        LangId::JavaScript => &JAVASCRIPT,
        LangId::Rust => &RUST,
    }
}

/// Picks a language by file extension.
pub fn for_path(path: &str) -> Option<&'static dyn LanguageSupport> {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    // `.d.ts` files are declarations only, but parse fine as TypeScript.
    let ext = file_name.rsplit_once('.')?.1;
    all()
        .into_iter()
        .find(|lang| lang.extensions().contains(&ext))
}

/// Compiles a built-in query. Queries ship inside the binary and every one is
/// compiled by `tests::all_queries_compile`, so failure here is a bug in the
/// query file rather than a runtime condition.
fn compile(
    cell: &'static OnceLock<Query>,
    language: &Language,
    source: &str,
    name: &str,
) -> &'static Query {
    cell.get_or_init(|| {
        Query::new(language, source)
            .unwrap_or_else(|e| panic!("built-in query {name} does not compile: {e}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_queries_compile() {
        for lang in all() {
            let id = lang.id();
            let query = lang.decl_query();
            assert!(
                query.capture_index_for_name("name").is_some(),
                "{id:?} decls query has no @name capture"
            );
            let calls = lang.call_query();
            for capture in ["call", "callee"] {
                assert!(
                    calls.capture_index_for_name(capture).is_some(),
                    "{id:?} calls query has no @{capture} capture"
                );
            }
            let imports = lang.import_query();
            assert!(
                imports.capture_index_for_name("source").is_some(),
                "{id:?} imports query has no @source capture"
            );
        }
    }

    #[test]
    fn languages_by_extension() {
        let id = |p: &str| for_path(p).map(|l| l.id());
        assert_eq!(id("app/x.go"), Some(LangId::Go));
        assert_eq!(id("web/a.ts"), Some(LangId::TypeScript));
        assert_eq!(id("web/types.d.ts"), Some(LangId::TypeScript));
        assert_eq!(id("web/App.tsx"), Some(LangId::Tsx));
        assert_eq!(id("web/a.mjs"), Some(LangId::JavaScript));
        assert_eq!(id("web/A.jsx"), Some(LangId::JavaScript));
        assert_eq!(id("src/lib.rs"), Some(LangId::Rust));
        assert_eq!(id("README.md"), None);
        assert_eq!(id("Makefile"), None);
        for lang in all() {
            assert_eq!(by_id(lang.id()).id(), lang.id());
        }
    }
}
