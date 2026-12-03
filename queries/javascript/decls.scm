; JavaScript (and JSX) declarations. See src/lang/mod.rs for capture conventions.

(function_declaration
  name: (identifier) @name) @decl.function

(generator_function_declaration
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
  name: (identifier) @name) @decl.class

(method_definition
  name: (_) @name) @decl.method

(field_definition
  property: (_) @name) @decl.property
