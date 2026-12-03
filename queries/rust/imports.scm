; Rust `use` declarations. See src/lang/mod.rs for capture conventions.
; Nested lists (`use a::{b::{c, d}}`) and globs are not handled.

(use_declaration
  argument: (scoped_identifier
    path: (_) @source
    name: (identifier) @name)) @import.named

(use_declaration
  argument: (use_as_clause
    path: (scoped_identifier
      path: (_) @source
      name: (identifier) @name)
    alias: (identifier) @alias)) @import.named

(scoped_use_list
  path: (_) @source
  list: (use_list (identifier) @name)) @import.named

(scoped_use_list
  path: (_) @source
  list: (use_list
    (use_as_clause
      path: (identifier) @name
      alias: (identifier) @alias))) @import.named
