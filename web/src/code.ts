// CodeMirror setup for the code panel. Imported lazily (see CodePanel), so
// the graph doesn't wait for the editor bundle.
import { go } from "@codemirror/lang-go";
import { javascript } from "@codemirror/lang-javascript";
import { rust } from "@codemirror/lang-rust";
import { syntaxHighlighting } from "@codemirror/language";
import { unifiedMergeView } from "@codemirror/merge";
import { EditorState, RangeSetBuilder, type Extension } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  highlightActiveLineGutter,
  highlightSpecialChars,
  lineNumbers,
} from "@codemirror/view";
import { classHighlighter } from "@lezer/highlight";
import type { LangId } from "./generated/LangId";

export type Mode = "diff" | "head" | "base";

export interface ViewerOptions {
  mode: Mode;
  base: string | null;
  head: string | null;
  lang: LangId | null;
  /** 1-based inclusive lines of the declaration in the shown document. */
  focus: { from: number; to: number } | null;
}

function language(lang: LangId | null): Extension {
  switch (lang) {
    case "Go":
      return go();
    case "Rust":
      return rust();
    case "TypeScript":
      return javascript({ typescript: true });
    case "Tsx":
      return javascript({ typescript: true, jsx: true });
    case "JavaScript":
      return javascript({ jsx: true });
    default:
      return [];
  }
}

const focusLine = Decoration.line({ class: "cm-decl-line" });

function focusLines(state: EditorState, from: number, to: number) {
  const builder = new RangeSetBuilder<Decoration>();
  const last = Math.min(to, state.doc.lines);
  for (let n = Math.max(1, from); n <= last; n++) {
    const line = state.doc.line(n);
    builder.add(line.from, line.from, focusLine);
  }
  return builder.finish();
}

/** Read-only viewer; in diff mode the document is head with base inline. */
export function createViewer(parent: HTMLElement, opts: ViewerOptions): EditorView {
  const doc = (opts.mode === "base" ? opts.base : opts.head) ?? "";
  const extensions: Extension[] = [
    lineNumbers(),
    highlightActiveLineGutter(),
    highlightSpecialChars(),
    syntaxHighlighting(classHighlighter),
    language(opts.lang),
    EditorState.readOnly.of(true),
    EditorView.editable.of(false),
    EditorView.lineWrapping,
  ];
  if (opts.mode === "diff" && opts.base !== null) {
    extensions.push(
      unifiedMergeView({
        original: opts.base,
        mergeControls: false,
        highlightChanges: true,
        gutter: true,
        syntaxHighlightDeletions: true,
        collapseUnchanged: { margin: 4, minSize: 10 },
        // The default scan limit (500) makes large files fall back to a
        // coarse diff that marks unchanged lines as inserted.
        diffConfig: { scanLimit: 20000, timeout: 500 },
      }),
    );
  }
  const focus = opts.focus;
  if (focus) {
    extensions.push(EditorView.decorations.of((view) => focusLines(view.state, focus.from, focus.to)));
  }
  // `scrollTo` applies once the editor has measured itself, which a
  // dispatch right after construction can't rely on.
  const state = EditorState.create({ doc, extensions });
  const at = focus ? state.doc.line(Math.min(Math.max(1, focus.from), state.doc.lines)).from : 0;
  const view = new EditorView({
    parent,
    state,
    scrollTo: focus ? EditorView.scrollIntoView(at, { y: "start", yMargin: 60 }) : undefined,
  });
  return view;
}
