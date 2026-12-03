; Rendering a component (<Panel />) counts as calling it. Appended to
; calls.scm for grammars with JSX (TSX, JavaScript).

(jsx_opening_element
  name: (identifier) @callee) @call

(jsx_self_closing_element
  name: (identifier) @callee) @call
