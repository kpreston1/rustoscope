use std::sync::OnceLock;

use tree_sitter::{Language, Query};

use super::{LanguageSupport, compile};
use crate::model::LangId;

pub struct Go;

impl LanguageSupport for Go {
    fn id(&self) -> LangId {
        LangId::Go
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["go"]
    }

    fn language(&self) -> &Language {
        static LANGUAGE: OnceLock<Language> = OnceLock::new();
        LANGUAGE.get_or_init(|| tree_sitter_go::LANGUAGE.into())
    }

    fn decl_query(&self) -> &Query {
        static QUERY: OnceLock<Query> = OnceLock::new();
        compile(
            &QUERY,
            self.language(),
            include_str!("../../queries/go/decls.scm"),
            "go/decls.scm",
        )
    }

    /// A Go package is a directory, and methods are often in a different
    /// file from their type, so declarations match across the package.
    fn scope(&self, path: &str) -> String {
        path.rsplit_once('/')
            .map_or_else(String::new, |(dir, _)| dir.to_owned())
    }

    fn return_type_field(&self) -> Option<&'static str> {
        Some("result")
    }
}
