use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

use super::{LanguageSupport, compile};
use crate::model::LangId;

const QUERY: &str = include_str!("../../queries/typescript/decls.scm");

/// `const f = () => {}` / `let f = function () {}`: the function is the
/// value of the first declarator.
pub(super) fn variable_function(decl: Node<'_>) -> Node<'_> {
    if matches!(decl.kind(), "lexical_declaration" | "variable_declaration") {
        let mut cursor = decl.walk();
        let declarator = decl
            .named_children(&mut cursor)
            .find(|n| n.kind() == "variable_declarator");
        if let Some(value) = declarator.and_then(|d| d.child_by_field_name("value")) {
            return value;
        }
    }
    decl
}

pub struct TypeScript;

impl LanguageSupport for TypeScript {
    fn id(&self) -> LangId {
        LangId::TypeScript
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["ts", "mts", "cts"]
    }

    fn language(&self) -> &Language {
        static LANGUAGE: OnceLock<Language> = OnceLock::new();
        LANGUAGE.get_or_init(|| tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into())
    }

    fn decl_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(&CELL, self.language(), QUERY, "typescript/decls.scm")
    }

    fn return_type_field(&self) -> Option<&'static str> {
        Some("return_type")
    }

    fn function_node<'t>(&self, decl: Node<'t>) -> Node<'t> {
        variable_function(decl)
    }
}

/// TSX uses its own grammar but the same query file.
pub struct Tsx;

impl LanguageSupport for Tsx {
    fn id(&self) -> LangId {
        LangId::Tsx
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["tsx"]
    }

    fn language(&self) -> &Language {
        static LANGUAGE: OnceLock<Language> = OnceLock::new();
        LANGUAGE.get_or_init(|| tree_sitter_typescript::LANGUAGE_TSX.into())
    }

    fn decl_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(&CELL, self.language(), QUERY, "typescript/decls.scm (tsx)")
    }

    fn return_type_field(&self) -> Option<&'static str> {
        Some("return_type")
    }

    fn function_node<'t>(&self, decl: Node<'t>) -> Node<'t> {
        variable_function(decl)
    }
}
