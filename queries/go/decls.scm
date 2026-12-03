; Go declarations. See src/lang/mod.rs for capture conventions.

(function_declaration
  name: (identifier) @name) @decl.function

; Methods are top level in Go; @receiver attaches them to their type.
(method_declaration
  receiver: (parameter_list
    (parameter_declaration
      type: [
        (type_identifier) @receiver
        (pointer_type (type_identifier) @receiver)
        (generic_type type: (type_identifier) @receiver)
        (pointer_type (generic_type type: (type_identifier) @receiver))
      ]))
  name: (field_identifier) @name) @decl.method

(type_spec
  name: (type_identifier) @name
  type: (struct_type)) @decl.struct

(type_spec
  name: (type_identifier) @name
  type: (interface_type)) @decl.interface

; Any other named type (`type ID string`, `type Handler func(...)`).
(type_spec
  name: (type_identifier) @name) @decl.type_alias

(type_alias
  name: (type_identifier) @name) @decl.type_alias

(field_declaration
  name: (field_identifier) @name) @decl.field

(method_elem
  name: (field_identifier) @name) @decl.method
