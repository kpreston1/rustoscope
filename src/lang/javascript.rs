use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

use super::typescript::variable_function;
use super::{LanguageSupport, compile};
use crate::model::LangId;

pub struct JavaScript;

impl LanguageSupport for JavaScript {
    fn id(&self) -> LangId {
        LangId::JavaScript
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["js", "jsx", "mjs", "cjs"]
    }

    fn language(&self) -> &Language {
        static LANGUAGE: OnceLock<Language> = OnceLock::new();
        LANGUAGE.get_or_init(|| tree_sitter_javascript::LANGUAGE.into())
    }

    fn decl_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            include_str!("../../queries/javascript/decls.scm"),
            "javascript/decls.scm",
        )
    }

    fn function_node<'t>(&self, decl: Node<'t>) -> Node<'t> {
        variable_function(decl)
    }
}
