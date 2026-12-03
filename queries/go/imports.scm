; Go imports. See src/lang/mod.rs for capture conventions.

(import_spec
  name: (package_identifier) @alias
  path: (_) @source) @import.namespace

; No alias: the package name is taken to be the last path segment.
(import_spec
  !name
  path: (_) @source) @import.namespace
