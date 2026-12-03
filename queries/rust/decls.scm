; Rust declarations. See src/lang/mod.rs for capture conventions.

(function_item
  name: (identifier) @name) @decl.function

; Trait method declarations without a body.
(function_signature_item
  name: (identifier) @name) @decl.function

(struct_item
  name: (type_identifier) @name) @decl.struct

(union_item
  name: (type_identifier) @name) @decl.struct

(enum_item
  name: (type_identifier) @name) @decl.enum

(trait_item
  name: (type_identifier) @name) @decl.trait

(type_item
  name: (type_identifier) @name) @decl.type_alias

(field_declaration
  name: (field_identifier) @name) @decl.field

; `impl Type` / `impl Trait for Type`: members become `Type::member`.
(impl_item
  type: [
    (type_identifier) @name
    (generic_type type: (type_identifier) @name)
    (scoped_type_identifier name: (type_identifier) @name)
  ]) @decl.impl

(mod_item
  name: (identifier) @name) @decl.module
