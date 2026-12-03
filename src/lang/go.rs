use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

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

    fn family(&self) -> &'static str {
        "go"
    }

    fn call_query(&self) -> &Query {
        static QUERY: OnceLock<Query> = OnceLock::new();
        compile(
            &QUERY,
            self.language(),
            include_str!("../../queries/go/calls.scm"),
            "go/calls.scm",
        )
    }

    fn import_query(&self) -> &Query {
        static QUERY: OnceLock<Query> = OnceLock::new();
        compile(
            &QUERY,
            self.language(),
            include_str!("../../queries/go/imports.scm"),
            "go/imports.scm",
        )
    }

    /// `func (s *Store) Get()` -> `s`.
    fn self_name(&self, decl: Node<'_>, source: &[u8]) -> Option<String> {
        let receiver = decl.child_by_field_name("receiver")?;
        let mut cursor = receiver.walk();
        let param = receiver
            .named_children(&mut cursor)
            .find(|n| n.kind() == "parameter_declaration")?;
        let name = param.child_by_field_name("name")?;
        name.utf8_text(source).ok().map(str::to_owned)
    }

    /// An import path names a package directory; repo packages end with
    /// their directory (`github.com/org/repo/app/store` -> `app/store`).
    fn module_matches(
        &self,
        hint: &str,
        _from: &str,
        candidate: &str,
        _inline_module: &str,
    ) -> bool {
        let dir = self.scope(candidate);
        !dir.is_empty() && (hint == dir || hint.ends_with(&format!("/{dir}")))
    }

    fn container_scoped(&self) -> bool {
        true
    }

    fn is_entrypoint(&self, _decl: Node<'_>, name: &str, _source: &[u8]) -> bool {
        matches!(name, "main" | "init")
            || ["Test", "Benchmark", "Fuzz", "Example"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
    }
}
