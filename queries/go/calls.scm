; Go call sites. See src/lang/mod.rs for capture conventions.

(call_expression
  function: (identifier) @callee) @call

; pkg.Func(), value.Method(), Type.Method()
(call_expression
  function: (selector_expression
    operand: (_) @receiver
    field: (field_identifier) @callee)) @call
