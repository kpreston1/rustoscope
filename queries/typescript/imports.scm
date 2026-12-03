; TypeScript/JavaScript ES module imports. See src/lang/mod.rs for capture
; conventions. CommonJS `require` is not handled.

(import_statement
  (import_clause
    (named_imports
      (import_specifier
        name: (_) @name
        !alias)))
  source: (string) @source) @import.named

(import_statement
  (import_clause
    (named_imports
      (import_specifier
        name: (_) @name
        alias: (identifier) @alias)))
  source: (string) @source) @import.named

; import * as api from "./api"
(import_statement
  (import_clause
    (namespace_import (identifier) @alias))
  source: (string) @source) @import.namespace

; import Panel from "./Panel": the default export is assumed to share the
; local name.
(import_statement
  (import_clause
    (identifier) @alias)
  source: (string) @source) @import.named
