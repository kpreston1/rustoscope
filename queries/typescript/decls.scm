; TypeScript and TSX declarations. See src/lang/mod.rs for capture conventions.

(function_declaration
  name: (identifier) @name) @decl.function

(generator_function_declaration
  name: (identifier) @name) @decl.function

; Overload signatures.
(function_signature
  name: (identifier) @name) @decl.function

; const f = () => {} / const f = function () {}
(lexical_declaration
  (variable_declarator
    name: (identifier) @name
    value: [(arrow_function) (function_expression)])) @decl.function

(variable_declaration
  (variable_declarator
    name: (identifier) @name
    value: [(arrow_function) (function_expression)])) @decl.function

(class_declaration
  name: (type_identifier) @name) @decl.class

(abstract_class_declaration
  name: (type_identifier) @name) @decl.class

(method_definition
  name: (_) @name) @decl.method

(method_signature
  name: (_) @name) @decl.method

(abstract_method_signature
  name: (_) @name) @decl.method

(public_field_definition
  name: (_) @name) @decl.property

(property_signature
  name: (_) @name) @decl.property

(interface_declaration
  name: (type_identifier) @name) @decl.interface

(type_alias_declaration
  name: (type_identifier) @name) @decl.type_alias

(enum_declaration
  name: (identifier) @name) @decl.enum

; namespace Foo { ... }
(internal_module
  name: (_) @name) @decl.module
