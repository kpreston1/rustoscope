; Rust call sites. See src/lang/mod.rs for capture conventions.
; `@receiver.path` marks a path qualifier (`a::B::f()`), as opposed to a value
; receiver (`x.f()`).

(call_expression
  function: (identifier) @callee) @call

; Type::new(), module::func(), crate::a::b()
(call_expression
  function: (scoped_identifier
    path: (_) @receiver.path
    name: (identifier) @callee)) @call

; value.method(), self.method()
(call_expression
  function: (field_expression
    value: (_) @receiver
    field: (field_identifier) @callee)) @call

; Turbofish: f::<T>(), Type::f::<T>(), value.f::<T>()
(call_expression
  function: (generic_function
    function: (identifier) @callee)) @call

(call_expression
  function: (generic_function
    function: (scoped_identifier
      path: (_) @receiver.path
      name: (identifier) @callee))) @call

(call_expression
  function: (generic_function
    function: (field_expression
      value: (_) @receiver
      field: (field_identifier) @callee))) @call
