use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

use super::typescript::{self, IMPORTS, JSX_CALLS, this_name, variable_function};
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

    fn family(&self) -> &'static str {
        "js"
    }

    fn call_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            JSX_CALLS,
            "typescript/calls.scm (javascript)",
        )
    }

    fn import_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            IMPORTS,
            "typescript/imports.scm (javascript)",
        )
    }

    fn self_name(&self, decl: Node<'_>, _source: &[u8]) -> Option<String> {
        this_name(decl)
    }

    fn module_matches(
        &self,
        hint: &str,
        from: &str,
        candidate: &str,
        _inline_module: &str,
    ) -> bool {
        typescript::module_matches(hint, from, candidate)
    }
}
