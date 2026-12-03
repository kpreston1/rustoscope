use std::sync::OnceLock;

use tree_sitter::{Language, Node, Query};

use super::{LanguageSupport, compile};
use crate::model::LangId;

const QUERY: &str = include_str!("../../queries/typescript/decls.scm");
const CALLS: &str = include_str!("../../queries/typescript/calls.scm");
pub(super) const JSX_CALLS: &str = concat!(
    include_str!("../../queries/typescript/calls.scm"),
    include_str!("../../queries/typescript/jsx_calls.scm"),
);
pub(super) const IMPORTS: &str = include_str!("../../queries/typescript/imports.scm");

/// Methods and class fields see their class as `this`.
pub(super) fn this_name(decl: Node<'_>) -> Option<String> {
    matches!(
        decl.kind(),
        "method_definition" | "public_field_definition" | "field_definition"
    )
    .then(|| "this".to_owned())
}

const EXTENSIONS: [&str; 9] = [
    ".d.ts", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs",
];

fn strip_extension(path: &str) -> &str {
    EXTENSIONS
        .iter()
        .find_map(|ext| path.strip_suffix(ext))
        .unwrap_or(path)
}

/// Joins a relative import onto the importing file's directory, resolving
/// `.` and `..`.
fn join_relative(from: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            seg => parts.push(seg),
        }
    }
    parts.join("/")
}

/// `./api` (relative to `from`), `./api.js`, `./api/index`, and path
/// aliases such as `@/lib/api` (matched by suffix).
pub(super) fn module_matches(hint: &str, from: &str, candidate: &str) -> bool {
    let stem = strip_extension(candidate);
    let stem = stem.strip_suffix("/index").unwrap_or(stem);
    let hint = strip_extension(hint);
    if hint.starts_with("./") || hint.starts_with("../") || hint == "." || hint == ".." {
        let target = join_relative(from, hint);
        return stem == target || stem == target.strip_suffix("/index").unwrap_or(&target);
    }
    let rest = hint
        .strip_prefix("@/")
        .or_else(|| hint.strip_prefix("~/"))
        .unwrap_or(hint);
    !rest.is_empty() && (stem == rest || stem.ends_with(&format!("/{rest}")))
}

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

    fn family(&self) -> &'static str {
        "js"
    }

    fn call_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            CALLS,
            "typescript/calls.scm (typescript)",
        )
    }

    fn import_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            IMPORTS,
            "typescript/imports.scm (typescript)",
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
        module_matches(hint, from, candidate)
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

    fn family(&self) -> &'static str {
        "js"
    }

    fn call_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            JSX_CALLS,
            "typescript/calls.scm (tsx)",
        )
    }

    fn import_query(&self) -> &Query {
        static CELL: OnceLock<Query> = OnceLock::new();
        compile(
            &CELL,
            self.language(),
            IMPORTS,
            "typescript/imports.scm (tsx)",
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
        module_matches(hint, from, candidate)
    }
}
