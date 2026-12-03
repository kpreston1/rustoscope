use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

use super::{LanguageSupport, compile};
use crate::model::LangId;

pub struct Rust;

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

    /// `#[cfg(test)] mod tests { ... }`. Attributes are preceding siblings
    /// of the item in tree-sitter-rust, possibly with comments in between.
    fn is_test_scope(&self, decl: Node<'_>, source: &[u8]) -> bool {
        if decl.kind() != "mod_item" {
            return false;
        }
        let mut prev = decl.prev_named_sibling();
        while let Some(node) = prev {
            match node.kind() {
                "attribute_item" => {
                    let text = node.utf8_text(source).unwrap_or_default();
                    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                    if compact.contains("cfg(test)") {
                        return true;
                    }
                }
                "line_comment" | "block_comment" => {}
                _ => break,
            }
            prev = node.prev_named_sibling();
        }
        false
    }
}
