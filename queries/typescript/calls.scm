; TypeScript call sites (also used for TSX and JavaScript). See
; src/lang/mod.rs for capture conventions.

(call_expression
  function: (identifier) @callee) @call

(call_expression
  function: (member_expression
    object: (_) @receiver
    property: (property_identifier) @callee)) @call

(new_expression
  constructor: (identifier) @callee) @call

(new_expression
  constructor: (member_expression
    object: (_) @receiver
    property: (property_identifier) @callee)) @call
