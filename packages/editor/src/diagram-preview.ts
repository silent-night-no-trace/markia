import { syntaxTree } from "@codemirror/language";
import { type EditorState, type Extension, type Range, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";
import { detectFrontmatterEndLine } from "./table-preview.ts";

const MERMAID_FENCE_RE = /^\s*(?:`{3,}|~{3,})\s*mermaid\s*$/i;
const FENCE_CLOSE_RE = /^\s*(?:`{3,}|~{3,})\s*$/;
const SINGLE_LINE_DISPLAY_MATH_RE = /^\s*\$\$(.+?)\$\$\s*$/;
const MATH_FENCE_LINE_RE = /^\s*\$\$\s*$/;

type MermaidModule = typeof import("./mermaid-renderer.ts");
type MathModule = typeof import("./math-renderer.ts");

let cachedMermaidMod: MermaidModule | null = null;
let mermaidLoadPromise: Promise<MermaidModule> | null = null;

let cachedMathMod: MathModule | null = null;
let mathLoadPromise: Promise<MathModule> | null = null;

export function ensureMermaidModule(): Promise<MermaidModule> {
  if (cachedMermaidMod) return Promise.resolve(cachedMermaidMod);
  if (!mermaidLoadPromise) {
    mermaidLoadPromise = import("./mermaid-renderer.ts").then((m) => {
      cachedMermaidMod = m;
      return m;
    });
  }
  return mermaidLoadPromise;
}

export function ensureMathModule(): Promise<MathModule> {
  if (cachedMathMod) return Promise.resolve(cachedMathMod);
  if (!mathLoadPromise) {
    mathLoadPromise = import("./math-renderer.ts").then((m) => {
      cachedMathMod = m;
      return m;
    });
  }
  return mathLoadPromise;
}

export function getLoadedMathModule(): MathModule | null {
  return cachedMathMod;
}

function selectionTouchesRange(state: EditorState, from: number, to: number): boolean {
  for (const r of state.selection.ranges) {
    if (r.from <= to && r.to >= from) {
      return true;
    }
  }
  return false;
}

class MermaidPreviewWidget extends WidgetType {
  source: string;
  editAnchorPos: number;

  constructor(source: string, editAnchorPos: number) {
    super();
    this.source = source;
    this.editAnchorPos = editAnchorPos;
  }

  eq(other: MermaidPreviewWidget): boolean {
    return this.source === other.source && this.editAnchorPos === other.editAnchorPos;
  }

  toDOM(view: EditorView): HTMLElement {
    const card = document.createElement("div");
    card.className = "on-mermaid-card";

    const toolbar = document.createElement("div");
    toolbar.className = "on-mermaid-toolbar";

    let currentSvg = "";

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "on-table-tool-btn";
    copyBtn.textContent = "复制 SVG";
    copyBtn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (currentSvg && navigator.clipboard) {
        void navigator.clipboard.writeText(currentSvg).then(() => {
          copyBtn.textContent = "已复制 ✓";
          setTimeout(() => {
            copyBtn.textContent = "复制 SVG";
          }, 1200);
        });
      }
    });

    const editBtn = document.createElement("button");
    editBtn.type = "button";
    editBtn.className = "on-table-tool-btn";
    editBtn.textContent = "编辑源码";
    editBtn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const target = Math.min(this.editAnchorPos, view.state.doc.length);
      view.dispatch({ selection: { anchor: target } });
      view.focus();
    });

    toolbar.append(copyBtn, editBtn);

    const stage = document.createElement("div");
    stage.className = "on-mermaid-stage";

    const applySvg = (mod: MermaidModule) => {
      const rendered = mod.renderMermaidToSvg(this.source);
      currentSvg = rendered.svg;
      const doc = new DOMParser().parseFromString(rendered.svg, "image/svg+xml");
      const svgEl = doc.documentElement;
      stage.replaceChildren();
      if (svgEl && svgEl.tagName.toLowerCase() === "svg") {
        stage.appendChild(document.importNode(svgEl, true));
      }
      view.requestMeasure();
    };

    if (cachedMermaidMod) {
      applySvg(cachedMermaidMod);
    } else {
      stage.textContent = "正在按需加载图表渲染引擎...";
      void ensureMermaidModule().then(applySvg);
    }

    card.addEventListener("dblclick", (e) => {
      e.preventDefault();
      const target = Math.min(this.editAnchorPos, view.state.doc.length);
      view.dispatch({ selection: { anchor: target } });
      view.focus();
    });

    card.append(toolbar, stage);
    return card;
  }

  ignoreEvent(): boolean {
    return true;
  }
}

class DisplayMathWidget extends WidgetType {
  latex: string;
  editAnchorPos: number;

  constructor(latex: string, editAnchorPos: number) {
    super();
    this.latex = latex;
    this.editAnchorPos = editAnchorPos;
  }

  eq(other: DisplayMathWidget): boolean {
    return this.latex === other.latex && this.editAnchorPos === other.editAnchorPos;
  }

  toDOM(view: EditorView): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "on-math-display-card";
    wrap.title = "点击编辑 LaTeX 公式源码";

    const applyMath = (mod: MathModule) => {
      const mathml = mod.compileLatexToMathML(this.latex, true);
      const doc = new DOMParser().parseFromString(mathml, "application/xml");
      const mathEl = doc.documentElement;
      wrap.replaceChildren();
      if (mathEl && mathEl.localName === "math") {
        wrap.appendChild(document.importNode(mathEl, true));
      } else {
        wrap.textContent = this.latex;
      }
      view.requestMeasure();
    };

    if (cachedMathMod) {
      applyMath(cachedMathMod);
    } else {
      wrap.textContent = this.latex;
      void ensureMathModule().then(applyMath);
    }

    wrap.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      const target = Math.min(this.editAnchorPos, view.state.doc.length);
      view.dispatch({ selection: { anchor: target } });
      view.focus();
    });

    return wrap;
  }

  ignoreEvent(): boolean {
    return true;
  }
}

export interface CollapsedDiagramMathRanges {
  mermaidLines: Set<number>;
  mathBlockLines: Set<number>;
}

/**
 * Scan document lines for collapsed ` ```mermaid ` blocks and `$$ ... $$` display math blocks
 * so `live-preview.ts` ViewPlugin skips decorating lines currently replaced by block widgets.
 */
export function collectCollapsedDiagramAndMathLines(
  state: EditorState,
  visStartLine: number,
  visEndLine: number,
  fmEndLine: number
): CollapsedDiagramMathRanges {
  const mermaidLines = new Set<number>();
  const mathBlockLines = new Set<number>();
  const fencedCodeLines = new Set<number>();

  const scanFrom = state.doc.line(Math.max(1, visStartLine - 80)).from;
  const scanTo = state.doc.line(Math.min(state.doc.lines, visEndLine + 80)).to;

  syntaxTree(state).iterate({
    from: scanFrom,
    to: scanTo,
    enter(node) {
      if (node.name !== "FencedCode") return;
      const firstLine = state.doc.lineAt(node.from);
      const lastLine = state.doc.lineAt(node.to);
      for (let l = firstLine.number; l <= lastLine.number; l++) {
        fencedCodeLines.add(l);
      }
      if (
        firstLine.number > fmEndLine &&
        lastLine.number > firstLine.number &&
        MERMAID_FENCE_RE.test(firstLine.text) &&
        FENCE_CLOSE_RE.test(lastLine.text) &&
        !selectionTouchesRange(state, firstLine.from, lastLine.to)
      ) {
        for (
          let l = Math.max(firstLine.number, visStartLine);
          l <= Math.min(lastLine.number, visEndLine);
          l++
        ) {
          mermaidLines.add(l);
        }
      }
      return false;
    },
  });

  const lineStart = Math.max(fmEndLine + 1, visStartLine - 60);
  const lineEnd = Math.min(state.doc.lines, visEndLine + 60);
  let openMathLine: number | null = null;

  for (let l = lineStart; l <= lineEnd; l++) {
    if (fencedCodeLines.has(l)) continue;
    const lineObj = state.doc.line(l);

    if (openMathLine === null && SINGLE_LINE_DISPLAY_MATH_RE.test(lineObj.text)) {
      if (
        l >= visStartLine &&
        l <= visEndLine &&
        !selectionTouchesRange(state, lineObj.from, lineObj.to)
      ) {
        mathBlockLines.add(l);
      }
      continue;
    }

    if (MATH_FENCE_LINE_RE.test(lineObj.text)) {
      if (openMathLine === null) {
        openMathLine = l;
      } else {
        const bStart = state.doc.line(openMathLine);
        const bEnd = lineObj;
        const startNum = openMathLine;
        openMathLine = null;
        if (
          bEnd.number >= visStartLine &&
          startNum <= visEndLine &&
          !selectionTouchesRange(state, bStart.from, bEnd.to)
        ) {
          for (
            let m = Math.max(startNum, visStartLine);
            m <= Math.min(bEnd.number, visEndLine);
            m++
          ) {
            mathBlockLines.add(m);
          }
        }
      }
    }
  }

  return { mermaidLines, mathBlockLines };
}

function buildDiagramAndMathDecorations(state: EditorState): DecorationSet {
  const decos: Range<Decoration>[] = [];
  const fmEndLine = detectFrontmatterEndLine(state.doc);
  const fencedCodeLines = new Set<number>();

  // 1. Multi-line ` ```mermaid ... ``` ` blocks
  syntaxTree(state).iterate({
    enter(node) {
      if (node.name !== "FencedCode") return;
      const firstLine = state.doc.lineAt(node.from);
      const lastLine = state.doc.lineAt(node.to);
      for (let l = firstLine.number; l <= lastLine.number; l++) {
        fencedCodeLines.add(l);
      }
      if (
        firstLine.number <= fmEndLine ||
        lastLine.number <= firstLine.number ||
        !MERMAID_FENCE_RE.test(firstLine.text) ||
        !FENCE_CLOSE_RE.test(lastLine.text)
      ) {
        return false;
      }
      if (selectionTouchesRange(state, firstLine.from, lastLine.to)) {
        return false;
      }

      const bodyFrom = Math.min(firstLine.to + 1, lastLine.from);
      const bodyTo = Math.max(bodyFrom, lastLine.from - 1);
      const source = state.doc.sliceString(bodyFrom, bodyTo);
      const editPos = Math.min(firstLine.to + 1, lastLine.to);

      decos.push(
        Decoration.replace({
          widget: new MermaidPreviewWidget(source, editPos),
          block: true,
        }).range(firstLine.from, lastLine.to)
      );
      return false;
    },
  });

  // 2. Display Math `$$ ... $$` blocks (both single-line `$$expr$$` and multi-line `$$\n...\n$$`)
  let openMathLine: number | null = null;
  for (let l = fmEndLine + 1; l <= state.doc.lines; l++) {
    if (fencedCodeLines.has(l)) continue;
    const lineObj = state.doc.line(l);

    if (openMathLine === null) {
      const singleMatch = SINGLE_LINE_DISPLAY_MATH_RE.exec(lineObj.text);
      if (singleMatch) {
        if (!selectionTouchesRange(state, lineObj.from, lineObj.to)) {
          const latex = singleMatch[1].trim();
          if (latex && !latex.startsWith("{ctx:")) {
            decos.push(
              Decoration.replace({
                widget: new DisplayMathWidget(latex, lineObj.from + 2),
                block: true,
              }).range(lineObj.from, lineObj.to)
            );
          }
        }
        continue;
      }
    }

    if (MATH_FENCE_LINE_RE.test(lineObj.text)) {
      if (openMathLine === null) {
        openMathLine = l;
      } else {
        const startLine = state.doc.line(openMathLine);
        const endLine = lineObj;
        openMathLine = null;
        if (!selectionTouchesRange(state, startLine.from, endLine.to)) {
          const bodyFrom = Math.min(startLine.to + 1, endLine.from);
          const bodyTo = Math.max(bodyFrom, endLine.from - 1);
          const latex = state.doc.sliceString(bodyFrom, bodyTo).trim();
          const editPos = Math.min(startLine.to + 1, endLine.to);
          decos.push(
            Decoration.replace({
              widget: new DisplayMathWidget(latex, editPos),
              block: true,
            }).range(startLine.from, endLine.to)
          );
        }
      }
    }
  }

  return Decoration.set(decos, true);
}

const diagramPreviewStyles = EditorView.baseTheme({
  ".on-mermaid-card": {
    position: "relative",
    margin: "10px 0",
    padding: "14px 16px",
    borderRadius: "10px",
    border: "1px solid var(--border-subtle, rgba(127, 127, 140, 0.25))",
    backgroundColor: "color-mix(in srgb, var(--bg-sidebar) 35%, var(--bg-canvas))",
    overflow: "hidden",
  },
  ".on-mermaid-toolbar": {
    position: "absolute",
    top: "8px",
    right: "8px",
    zIndex: "4",
    display: "inline-flex",
    alignItems: "center",
    gap: "2px",
    padding: "3px 6px",
    borderRadius: "999px",
    backgroundColor: "rgba(22, 22, 26, 0.82)",
    backdropFilter: "blur(10px)",
    WebkitBackdropFilter: "blur(10px)",
    border: "1px solid rgba(255, 255, 255, 0.14)",
    opacity: "0",
    pointerEvents: "none",
    transition: "opacity 130ms ease",
    userSelect: "none",
  },
  ".on-mermaid-card:hover .on-mermaid-toolbar": {
    opacity: "1",
    pointerEvents: "auto",
  },
  ".on-mermaid-stage": {
    display: "flex",
    justifyContent: "center",
    alignItems: "center",
    width: "100%",
    overflowX: "auto",
    padding: "4px 0",
  },
  ".on-math-display-card": {
    display: "flex",
    justifyContent: "center",
    alignItems: "center",
    margin: "8px 0",
    padding: "10px 14px",
    borderRadius: "8px",
    backgroundColor: "color-mix(in srgb, var(--bg-sidebar) 40%, transparent)",
    border: "1px solid transparent",
    fontSize: "1.12em",
    overflowX: "auto",
    cursor: "pointer",
    transition: "border-color 130ms ease, background-color 130ms ease",
  },
  ".on-math-display-card:hover": {
    borderColor: "var(--border-subtle, rgba(127, 127, 140, 0.3))",
    backgroundColor: "color-mix(in srgb, var(--bg-sidebar) 70%, transparent)",
  },
  ".on-math-inline-widget": {
    display: "inline-block",
    verticalAlign: "middle",
    padding: "0 2px",
    cursor: "pointer",
  },
});

export function diagramMathPreviewExtension(): Extension {
  const field = StateField.define<DecorationSet>({
    create(state) {
      return buildDiagramAndMathDecorations(state);
    },
    update(prev, tr) {
      if (
        !tr.docChanged &&
        !tr.selection &&
        syntaxTree(tr.state) === syntaxTree(tr.startState)
      ) {
        return prev;
      }
      return buildDiagramAndMathDecorations(tr.state);
    },
    provide: (f) => EditorView.decorations.from(f),
  });

  return [diagramPreviewStyles, field];
}
