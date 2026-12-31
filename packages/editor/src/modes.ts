import { type Extension, type Range } from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  ViewPlugin,
  type ViewUpdate,
} from "@codemirror/view";

/**
 * Typora-inspired Source Code Mode styling (`⌘/`):
 * Switches the editor surface cleanly to raw Markdown monospace display when Live Preview is disabled.
 */
export const sourceModeExtension: Extension = EditorView.theme({
  ".cm-scroller": {
    fontFamily: "var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace) !important",
    fontSize: "0.94em",
    lineHeight: "1.7",
  },
});

function computeActiveParagraphBounds(view: EditorView): { startLine: number; endLine: number } {
  const doc = view.state.doc;
  const headLine = doc.lineAt(view.state.selection.main.head).number;
  const selStart = doc.lineAt(view.state.selection.main.from).number;
  const selEnd = doc.lineAt(view.state.selection.main.to).number;

  let start = Math.min(headLine, selStart);
  let end = Math.max(headLine, selEnd);

  // Expand to contiguous non-blank paragraph lines (clamped for performance on huge code blocks)
  let steps = 0;
  while (start > 1 && steps < 40 && doc.line(start - 1).text.trim().length > 0) {
    start--;
    steps++;
  }
  steps = 0;
  while (end < doc.lines && steps < 40 && doc.line(end + 1).text.trim().length > 0) {
    end++;
    steps++;
  }

  return { startLine: start, endLine: end };
}

function buildFocusDecorations(view: EditorView): DecorationSet {
  const { startLine, endLine } = computeActiveParagraphBounds(view);
  const ranges: Range<Decoration>[] = [];
  const dimLine = Decoration.line({ class: "on-focus-dimmed" });

  for (const { from, to } of view.visibleRanges) {
    let l = view.state.doc.lineAt(from).number;
    const endVis = view.state.doc.lineAt(to).number;
    while (l <= endVis) {
      if (l < startLine || l > endLine) {
        const lineObj = view.state.doc.line(l);
        ranges.push(dimLine.range(lineObj.from));
      }
      l++;
    }
  }

  return Decoration.set(ranges, true);
}

/**
 * Typora-inspired Focus Mode (`F8`):
 * Keeps the active paragraph crisp while gently dimming surrounding paragraphs.
 */
export function focusModeExtension(): Extension {
  const theme = EditorView.baseTheme({
    ".cm-line": {
      transition: "opacity 120ms ease",
    },
    ".cm-line.on-focus-dimmed": {
      opacity: "0.34",
    },
  });

  const plugin = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      boundsKey: string;

      constructor(view: EditorView) {
        const b = computeActiveParagraphBounds(view);
        this.boundsKey = `${b.startLine}:${b.endLine}`;
        this.decorations = buildFocusDecorations(view);
      }

      update(update: ViewUpdate) {
        if (!update.docChanged && !update.viewportChanged && !update.selectionSet) {
          return;
        }
        const b = computeActiveParagraphBounds(update.view);
        const nextKey = `${b.startLine}:${b.endLine}`;
        if (!update.docChanged && !update.viewportChanged && nextKey === this.boundsKey) {
          return;
        }
        this.boundsKey = nextKey;
        this.decorations = buildFocusDecorations(update.view);
      }
    },
    {
      decorations: (v) => v.decorations,
    }
  );

  return [theme, plugin];
}

/**
 * Typora-inspired Typewriter Mode (`F9`):
 * Keeps the active cursor line vertically centered during typing and keyboard navigation.
 */
export function typewriterModeExtension(): Extension {
  let pointerDown = false;

  const domHandlers = EditorView.domEventHandlers({
    mousedown() {
      pointerDown = true;
      return false;
    },
    mouseup() {
      pointerDown = false;
      return false;
    },
  });

  const paddingTheme = EditorView.theme({
    ".cm-scroller": {
      paddingTop: "38vh !important",
      paddingBottom: "42vh !important",
    },
  });

  const scroller = EditorView.updateListener.of((update) => {
    if (pointerDown) return;
    if (!update.docChanged && !update.selectionSet) return;
    if (!update.view.hasFocus) return;
    const head = update.state.selection.main.head;
    queueMicrotask(() => {
      if (!update.view.hasFocus) return;
      update.view.dispatch({
        effects: EditorView.scrollIntoView(head, { y: "center" }),
      });
    });
  });

  return [paddingTheme, domHandlers, scroller];
}
