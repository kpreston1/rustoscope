use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

use super::{LanguageSupport, compile};
use crate::model::LangId;

pub struct Rust;

/// Attributes on an item, whitespace removed and without `#[` `]`. In
/// tree-sitter-rust they are preceding siblings of the item, possibly with
/// comments in between.
fn attributes(decl: Node<'_>, source: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut prev = decl.prev_named_sibling();
    while let Some(node) = prev {
        match node.kind() {
            "attribute_item" => {
                let text = node.utf8_text(source).unwrap_or_default();
                let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                let inner = compact
                    .strip_prefix("#[")
                    .and_then(|t| t.strip_suffix(']'))
                    .unwrap_or(&compact);
                out.push(inner.to_owned());
            }
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        prev = node.prev_named_sibling();
    }
    out
}

/// Module path of a source file: `src/fetch/git.rs` -> `[fetch, git]`,
/// `src/a/mod.rs` -> `[a]`, `src/lib.rs` -> `[]`.
fn module_path(path: &str) -> Vec<&str> {
    let rel = path.rsplit_once("src/").map_or(path, |(_, rest)| rest);
    let rel = rel.strip_suffix(".rs").unwrap_or(rel);
    let mut segs: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    if matches!(segs.last(), Some(&("mod" | "lib" | "main"))) {
        segs.pop();
    }
    segs
}

impl LanguageSupport for Rust {
    fn id(&self) -> LangId {
        LangId::Rust
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn language(&self) -> &Language {
        static LANGUAGE: OnceLock<Language> = OnceLock::new();
        LANGUAGE.get_or_init(|| tree_sitter_rust::LANGUAGE.into())
    }

    fn decl_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            include_str!("../../queries/rust/decls.scm"),
            "rust/decls.scm",
        )
    }

    fn separator(&self) -> &'static str {
        "::"
    }

    fn return_type_field(&self) -> Option<&'static str> {
        Some("return_type")
    }

    fn family(&self) -> &'static str {
        "rust"
    }

    fn call_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            include_str!("../../queries/rust/calls.scm"),
            "rust/calls.scm",
        )
    }

    fn import_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            include_str!("../../queries/rust/imports.scm"),
            "rust/imports.scm",
        )
    }

    fn self_name(&self, decl: Node<'_>, _source: &[u8]) -> Option<String> {
        let params = decl.child_by_field_name("parameters")?;
        let mut cursor = params.walk();
        let has_self = params
            .named_children(&mut cursor)
            .any(|n| n.kind() == "self_parameter");
        has_self.then(|| "self".to_owned())
    }

    /// `crate::fetch::git` names `src/fetch/git.rs` (or `.../git/mod.rs`);
    /// inline `mod` blocks extend the file's module path.
    fn module_matches(
        &self,
        hint: &str,
        _from: &str,
        candidate: &str,
        inline_module: &str,
    ) -> bool {
        let wanted: Vec<&str> = hint
            .split("::")
            .filter(|s| !matches!(*s, "" | "crate" | "self" | "super"))
            .collect();
        let mut module = module_path(candidate);
        module.extend(inline_module.split("::").filter(|s| !s.is_empty()));
        if module.is_empty() {
            return wanted.is_empty();
        }
        wanted.ends_with(&module)
    }

    /// `main`, and functions the test harness runs: `#[test]`,
    /// `#[tokio::test]`, `#[bench]` and similar.
    fn is_entrypoint(&self, decl: Node<'_>, name: &str, source: &[u8]) -> bool {
        name == "main"
            || attributes(decl, source).iter().any(|attr| {
                let path = attr.split(['(', '=']).next().unwrap_or(attr);
                let last = path.rsplit("::").next().unwrap_or(path);
                matches!(last, "test" | "bench" | "rstest" | "test_case")
            })
    }

    /// `#[cfg(test)] mod tests { ... }`.
    fn is_test_scope(&self, decl: Node<'_>, source: &[u8]) -> bool {
        decl.kind() == "mod_item"
            && attributes(decl, source)
                .iter()
                .any(|attr| attr.contains("cfg(test)"))
    }
}
