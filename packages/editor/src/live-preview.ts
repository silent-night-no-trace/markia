import { syntaxTree } from "@codemirror/language";
import { type EditorState, type Extension, type Range } from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  ViewPlugin,
  type ViewUpdate,
  WidgetType,
} from "@codemirror/view";
import {
  collectCollapsedDiagramAndMathLines,
  diagramMathPreviewExtension,
  ensureMathModule,
  getLoadedMathModule,
} from "./diagram-preview.ts";
import {
  extractImagesFromLine,
  filterNonOverlappingReplaces,
  type ImageSyntaxKind,
  isImageTargetPath,
  type ParsedImageSpan,
  type ReplaceableSpan,
  serializeImageMarkup,
} from "./markdown-utils.ts";
import { detectFrontmatterEndLine, tablePreviewExtension } from "./table-preview.ts";

export { extractImagesFromLine, filterNonOverlappingReplaces, type ReplaceableSpan };

export type ImageToolbarActionType =
  | "archive_vault"
  | "copy_to"
  | "move_to"
  | "rename"
  | "reveal_in_folder"
  | "context_menu";

export interface ImagePatchPayload {
  src?: string;
  alt?: string;
  /** `null` or `100` restores standard Markdown `![alt](src)`; numbers like `50` emit `<img ... style="zoom:50%;">` */
  zoomPercent?: number | null;
}

export interface ImageActionRequest {
  action: ImageToolbarActionType;
  alt: string;
  src: string;
  rawText: string;
  syntaxKind: ImageSyntaxKind;
  zoomPercent?: number;
  maxWidthPx?: number;
  clientX: number;
  clientY: number;
  applyUpdate: (patch: ImagePatchPayload) => boolean;
}

export interface LivePreviewConfig {
  onWikiLinkClick?: (target: string) => void;
  onLinkClick?: (href: string) => void;
  resolveImageSrc?: (rawSrc: string, currentNotePath: string) => string | null;
  getCurrentPath?: () => string;
  onImageAction?: (request: ImageActionRequest) => void;
}

class InlineMathWidget extends WidgetType {
  latex: string;
  editAnchorPos: number;

  constructor(latex: string, editAnchorPos: number) {
    super();
    this.latex = latex;
    this.editAnchorPos = editAnchorPos;
  }

  eq(other: InlineMathWidget): boolean {
    return this.latex === other.latex && this.editAnchorPos === other.editAnchorPos;
  }

  toDOM(view: EditorView): HTMLElement {
    const span = document.createElement("span");
    span.className = "on-math-inline-widget";
    span.title = "点击编辑公式源码";

    const applyMath = (mod: NonNullable<ReturnType<typeof getLoadedMathModule>>) => {
      const mathml = mod.compileLatexToMathML(this.latex, false);
      const doc = new DOMParser().parseFromString(mathml, "application/xml");
      const mathEl = doc.documentElement;
      span.replaceChildren();
      if (mathEl && mathEl.localName === "math") {
        span.appendChild(document.importNode(mathEl, true));
      } else {
        span.textContent = this.latex;
      }
      view.requestMeasure();
    };

    const loaded = getLoadedMathModule();
    if (loaded) {
      applyMath(loaded);
    } else {
      span.textContent = this.latex;
      void ensureMathModule().then(applyMath);
    }

    span.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      const target = Math.min(this.editAnchorPos, view.state.doc.length);
      view.dispatch({ selection: { anchor: target } });
      view.focus();
    });

    return span;
  }

  ignoreEvent(): boolean {
    return true;
  }
}

class BulletMarkerWidget extends WidgetType {
  readonly depth: number;

  constructor(depth: number) {
    super();
    this.depth = depth;
  }

  eq(other: BulletMarkerWidget) {
    return other.depth === this.depth;
  }

  toDOM() {
    const span = document.createElement("span");
    const tier = Math.min(2, Math.max(0, this.depth));
    span.className = `on-bullet-marker on-bullet-d${tier}`;
    span.setAttribute("aria-hidden", "true");
    span.textContent = tier === 0 ? "•" : tier === 1 ? "◦" : "▪";
    return span;
  }
}

class NestedQuoteWidget extends WidgetType {
  readonly extraDepth: number;

  constructor(extraDepth: number) {
    super();
    this.extraDepth = extraDepth;
  }

  eq(other: NestedQuoteWidget) {
    return other.extraDepth === this.extraDepth;
  }

  toDOM() {
    const wrap = document.createElement("span");
    wrap.className = "on-quote-nest";
    wrap.setAttribute("aria-hidden", "true");
    for (let i = 0; i < this.extraDepth; i++) {
      const bar = document.createElement("span");
      bar.className = "on-quote-nest-bar";
      wrap.appendChild(bar);
    }
    return wrap;
  }
}

class CheckboxWidget extends WidgetType {
  readonly checked: boolean;
  readonly pos: number;

  constructor(checked: boolean, pos: number) {
    super();
    this.checked = checked;
    this.pos = pos;
  }

  eq(other: CheckboxWidget) {
    return other.checked === this.checked && other.pos === this.pos;
  }

  toDOM(view: EditorView) {
    const input = document.createElement("input");
    input.type = "checkbox";
    input.checked = this.checked;
    input.className = "on-task-checkbox";
    input.setAttribute("aria-label", "Toggle task");
    input.addEventListener("mousedown", (e) => {
      e.preventDefault();
      if (this.pos + 3 > view.state.doc.length) return;
      const current = view.state.doc.sliceString(this.pos, this.pos + 3);
      if (current !== "[ ]" && current.toLowerCase() !== "[x]") return;
      const next = this.checked ? "[ ]" : "[x]";
      view.dispatch({
        changes: { from: this.pos, to: this.pos + 3, insert: next },
      });
    });
    return input;
  }

  ignoreEvent() {
    return true;
  }
}

class CodeFenceHeaderWidget extends WidgetType {
  readonly language: string;
  readonly codeFrom: number;
  readonly codeTo: number;

  constructor(language: string, codeFrom: number, codeTo: number) {
    super();
    this.language = language;
    this.codeFrom = codeFrom;
    this.codeTo = codeTo;
  }

  eq(other: CodeFenceHeaderWidget) {
    return (
      other.language === this.language &&
      other.codeFrom === this.codeFrom &&
      other.codeTo === this.codeTo
    );
  }

  toDOM(view: EditorView) {
    const bar = document.createElement("span");
    bar.className = "on-codeblock-header";

    const badge = document.createElement("span");
    badge.className = "on-codeblock-lang";
    badge.textContent = this.language ? this.language.toUpperCase() : "CODE";
    bar.appendChild(badge);

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "on-codeblock-copy";
    copyBtn.textContent = "复制";
    copyBtn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const end = Math.min(this.codeTo, view.state.doc.length);
      const start = Math.min(this.codeFrom, end);
      const code = view.state.doc.sliceString(start, end);
      void navigator.clipboard?.writeText(code).then(() => {
        copyBtn.textContent = "已复制 ✓";
        setTimeout(() => {
          copyBtn.textContent = "复制";
        }, 1200);
      });
    });
    bar.appendChild(copyBtn);

    return bar;
  }

  ignoreEvent(event: Event) {
    return (event.target as HTMLElement | null)?.closest?.(".on-codeblock-copy") != null;
  }
}

class HorizontalRuleWidget extends WidgetType {
  eq() {
    return true;
  }

  toDOM() {
    const hr = document.createElement("span");
    hr.className = "on-hr-widget";
    hr.setAttribute("role", "separator");
    return hr;
  }
}

/**
 * Locate and rewrite this exact image span inside `view.state.doc`, safely resolving live positions
 * via `view.posAtDOM(hostEl)` (with fallback to `rawText` search if scrolled out of view while a modal is open).
 */
function rewriteImageSpanInView(
  view: EditorView,
  hostEl: HTMLElement,
  ordinalInLine: number,
  fallbackRawText: string,
  patch: ImagePatchPayload
): boolean {
  let targetLineNum: number | null = null;
  if (hostEl.isConnected) {
    try {
      const domPos = view.posAtDOM(hostEl);
      targetLineNum = view.state.doc.lineAt(domPos).number;
    } catch {
      targetLineNum = null;
    }
  }

  let matchedLineFrom = -1;
  let matchedSpan: ParsedImageSpan | undefined;

  if (targetLineNum !== null && targetLineNum >= 1 && targetLineNum <= view.state.doc.lines) {
    const line = view.state.doc.line(targetLineNum);
    const spans = extractImagesFromLine(line.text);
    matchedSpan = spans[ordinalInLine] ?? spans.find((s) => s.rawText === fallbackRawText);
    if (matchedSpan) {
      matchedLineFrom = line.from;
    }
  }

  // Fallback if modal was open and viewport scrolled away
  if (!matchedSpan && fallbackRawText) {
    const fullDoc = view.state.doc.toString();
    const idx = fullDoc.indexOf(fallbackRawText);
    if (idx !== -1) {
      const line = view.state.doc.lineAt(idx);
      const spans = extractImagesFromLine(line.text);
      matchedSpan = spans.find((s) => s.rawText === fallbackRawText);
      if (matchedSpan) {
        matchedLineFrom = line.from;
      }
    }
  }

  if (!matchedSpan || matchedLineFrom < 0) {
    return false;
  }

  const nextMarkup = serializeImageMarkup({
    src: patch.src ?? matchedSpan.src,
    alt: patch.alt ?? matchedSpan.alt,
    zoomPercent: patch.zoomPercent,
    existingZoomPercent: matchedSpan.zoomPercent,
    existingMaxWidthPx: matchedSpan.maxWidthPx,
    existingSyntaxKind: matchedSpan.syntaxKind,
  });

  const absFrom = matchedLineFrom + matchedSpan.fromOffset;
  const absTo = matchedLineFrom + matchedSpan.toOffset;
  if (view.state.doc.sliceString(absFrom, absTo) === nextMarkup) {
    return true;
  }

  view.dispatch({
    changes: { from: absFrom, to: absTo, insert: nextMarkup },
  });
  return true;
}

const IMAGE_HUD_ICONS: Record<"copy" | "move" | "rename" | "more", string> = {
  copy: '<svg viewBox="0 0 24 24" width="13.5" height="13.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>',
  move: '<svg viewBox="0 0 24 24" width="13.5" height="13.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 9V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H20a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-1"/><path d="M2 13h10"/><path d="m9 16 3-3-3-3"/></svg>',
  rename: '<svg viewBox="0 0 24 24" width="13.5" height="13.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/></svg>',
  more: '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/></svg>',
};

class ImagePreviewWidget extends WidgetType {
  readonly resolvedUrl: string;
  readonly span: ParsedImageSpan;
  readonly ordinalInLine: number;
  readonly blockLayout: boolean;
  readonly toolbarPinned: boolean;
  readonly onImageAction?: (req: ImageActionRequest) => void;

  constructor(
    resolvedUrl: string,
    span: ParsedImageSpan,
    ordinalInLine: number,
    blockLayout: boolean,
    toolbarPinned: boolean,
    onImageAction?: (req: ImageActionRequest) => void
  ) {
    super();
    this.resolvedUrl = resolvedUrl;
    this.span = span;
    this.ordinalInLine = ordinalInLine;
    this.blockLayout = blockLayout;
    this.toolbarPinned = toolbarPinned;
    this.onImageAction = onImageAction;
  }

  eq(other: ImagePreviewWidget) {
    return (
      other.resolvedUrl === this.resolvedUrl &&
      other.span.rawText === this.span.rawText &&
      other.span.alt === this.span.alt &&
      other.span.src === this.span.src &&
      other.span.maxWidthPx === this.span.maxWidthPx &&
      other.span.zoomPercent === this.span.zoomPercent &&
      other.ordinalInLine === this.ordinalInLine &&
      other.blockLayout === this.blockLayout &&
      other.toolbarPinned === this.toolbarPinned
    );
  }

  toDOM(view: EditorView) {
    const wrap = document.createElement("span");
    const classes = ["on-image-card"];
    if (this.blockLayout) classes.push("on-image-card-block");
    if (this.toolbarPinned) classes.push("on-image-toolbar-pinned");
    wrap.className = classes.join(" ");

    const applyUpdate = (patch: ImagePatchPayload) =>
      rewriteImageSpanInView(view, wrap, this.ordinalInLine, this.span.rawText, patch);

    const dispatchAction = (
      action: ImageToolbarActionType,
      clientX: number,
      clientY: number
    ) => {
      this.onImageAction?.({
        action,
        alt: this.span.alt,
        src: this.span.src,
        rawText: this.span.rawText,
        syntaxKind: this.span.syntaxKind,
        zoomPercent: this.span.zoomPercent,
        maxWidthPx: this.span.maxWidthPx,
        clientX,
        clientY,
        applyUpdate,
      });
    };

    // Minimalist smoked-glass HUD capsule (top-right on hover or newly completed image syntax)
    const toolbar = document.createElement("span");
    toolbar.className = "on-image-toolbar";

    const activeZoom = this.span.zoomPercent ?? 100;
    const zoomChoices =
      activeZoom !== 50 && activeZoom !== 100 ? [50, activeZoom, 100] : [50, 100];

    for (const preset of zoomChoices) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className =
        activeZoom === preset
          ? "on-img-tool-btn on-img-zoom-pill is-active"
          : "on-img-tool-btn on-img-zoom-pill";
      btn.textContent = `${preset}%`;
      btn.title =
        preset === 100
          ? "还原 100% 原图 (标准 Markdown)"
          : `缩放为 ${preset}% (<img style="zoom:${preset}%;">)`;
      btn.addEventListener("mousedown", (e) => {
        e.preventDefault();
        e.stopPropagation();
        applyUpdate({ zoomPercent: preset === 100 ? 100 : preset });
      });
      toolbar.appendChild(btn);
    }

    if (this.onImageAction) {
      const sep = document.createElement("span");
      sep.className = "on-img-tool-sep";
      toolbar.appendChild(sep);

      const quickIconItems: Array<{
        icon: keyof typeof IMAGE_HUD_ICONS;
        title: string;
        action: ImageToolbarActionType;
      }> = [
        { icon: "copy", title: "复制图片到指定位置...", action: "copy_to" },
        { icon: "move", title: "移动图片到指定位置...", action: "move_to" },
        { icon: "rename", title: "重命名图片...", action: "rename" },
        { icon: "more", title: "更多缩放比例与归档操作", action: "context_menu" },
      ];

      for (const item of quickIconItems) {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "on-img-tool-btn on-img-icon-btn";
        btn.innerHTML = IMAGE_HUD_ICONS[item.icon];
        btn.title = item.title;
        btn.setAttribute("aria-label", item.title);
        btn.addEventListener("mousedown", (e) => {
          e.preventDefault();
          e.stopPropagation();
          const rect = btn.getBoundingClientRect();
          dispatchAction(item.action, Math.round(rect.right - 220), Math.round(rect.bottom + 6));
        });
        toolbar.appendChild(btn);
      }
    }

    wrap.appendChild(toolbar);

    const img = document.createElement("img");
    img.className = "on-image-preview";
    img.src = this.resolvedUrl;
    img.alt = this.span.alt || this.span.src;
    img.loading = "lazy";
    img.decoding = "async";

    if (this.span.maxWidthPx && this.span.maxWidthPx > 0) {
      img.style.maxWidth = `min(100%, ${this.span.maxWidthPx}px)`;
    } else if (this.span.zoomPercent && this.span.zoomPercent !== 100) {
      if (this.span.zoomPercent < 100) {
        img.style.maxWidth = `${this.span.zoomPercent}%`;
      }
    }

    img.addEventListener("load", () => {
      if (this.span.zoomPercent && this.span.zoomPercent > 0 && img.naturalWidth > 0) {
        const targetPx = Math.max(
          24,
          Math.round((img.naturalWidth * this.span.zoomPercent) / 100)
        );
        img.style.width = `${targetPx}px`;
        img.style.maxWidth = "100%";
        img.style.maxHeight = "none";
      }
      view.requestMeasure();
    });

    img.addEventListener("error", () => {
      img.remove();
      const fallback = document.createElement("span");
      fallback.className = "on-image-missing";
      fallback.textContent = `图片未找到: ${this.span.src}`;
      wrap.appendChild(fallback);
      view.requestMeasure();
    });

    wrap.addEventListener("contextmenu", (e) => {
      if (!this.onImageAction) return;
      e.preventDefault();
      e.stopPropagation();
      dispatchAction("context_menu", e.clientX, e.clientY);
    });

    wrap.appendChild(img);
    return wrap;
  }

  ignoreEvent(event: Event) {
    const target = event.target as HTMLElement | null;
    if (target?.closest?.(".on-image-toolbar")) {
      return true;
    }
    if (event.type === "contextmenu") {
      return true;
    }
    return false;
  }
}

function activeLineNumbers(state: EditorState): { set: Set<number>; key: string } {
  const lines = new Set<number>();
  for (const range of state.selection.ranges) {
    const startLine = state.doc.lineAt(range.from).number;
    const endLine = state.doc.lineAt(range.to).number;
    for (let l = startLine; l <= endLine; l++) {
      lines.add(l);
    }
  }
  const key = Array.from(lines).sort((a, b) => a - b).join(",");
  return { set: lines, key };
}

function selectionTouchesRange(state: EditorState, from: number, to: number): boolean {
  for (const r of state.selection.ranges) {
    if (r.from <= to && r.to >= from) return true;
  }
  return false;
}

const WIKILINK_RE = /\[\[([^\]|#]+)(?:#([^\]|]+))?(?:\|([^\]]+))?\]\]/g;
const TASK_LINE_RE = /^(\s*)([-*+]\s+)(\[[ xX]\])/;
const HIGHLIGHT_RE = /==([^=\s](?:[^=]*?[^=\s])?)==/g;
const UNDERLINE_RE = /<u>([^<\n]+)<\/u>/gi;
const KBD_RE = /<kbd>([^<\n]{1,40})<\/kbd>/gi;
const COLOR_TAG_RE =
  /<(font|span)\b[^>\n]*?\b(?:color\s*=\s*(["'])([^"'\n]+)\2|style\s*=\s*(["'])\s*color\s*:\s*([^;"'\n]+);?\s*\4)[^>\n]*>([^<\n]+)<\/\1>/gi;
const SAFE_CSS_COLOR_RE =
  /^(?:#[0-9a-fA-F]{3,8}|[a-zA-Z]{3,20}|rgba?\(\s*\d{1,3}\s*,\s*\d{1,3}\s*,\s*\d{1,3}(?:\s*,\s*(?:0|1|0?\.\d+))?\s*\))$/;
const SUPERSCRIPT_RE = /\^([^^\s\n][^^\n]{0,28}?)\^/g;
const SUBSCRIPT_RE = /(?<!~|\\)~([^~\s\n][^~\n]{0,28}?)(?<!\\)~(?!~)/g;
const INLINE_MATH_RE = /(?<!\\|\$)\$(?!\s)([^$\n]*?[^\s$\\]|[^\s$\\])\$(?!\$|\d)/g;
const QUOTE_PREFIX_RE = /^(\s*(?:>\s*)+)/;
const FENCE_OPEN_RE = /^\s*(?:`{3,}|~{3,})\s*([^\s`~]*)/;
const FENCE_CLOSE_RE = /^\s*(?:`{3,}|~{3,})\s*$/;

function overlapsAny(from: number, to: number, spans: Array<[number, number]>): boolean {
  for (const [sFrom, sTo] of spans) {
    if (from < sTo && to > sFrom) return true;
  }
  return false;
}

function cleanParsedLinkHref(rawDest: string): string {
  let s = rawDest.trim();
  const titleMatch = /^(.*?)\s+(?:"[^"]*"|'[^']*')$/.exec(s);
  if (titleMatch) s = titleMatch[1].trim();
  if (s.startsWith("<") && s.endsWith(">")) {
    s = s.slice(1, -1).trim();
  }
  return s;
}

/**
 * Scan inline backtick spans and `$...$` inline math spans on a line so `EmphasisMark` (`*` / `_`)
 * and inline regexes never mangle mathematical expressions like `$2*x + 3*y$`.
 */
function findInlineMathSpansOnLine(
  lineFrom: number,
  lineText: string
): Array<[number, number]> {
  if (!lineText.includes("$")) return [];
  const backticks: Array<[number, number]> = [];
  const btRe = /`+[^`]*`+/g;
  let bm: RegExpExecArray | null;
  while ((bm = btRe.exec(lineText)) !== null) {
    backticks.push([lineFrom + bm.index, lineFrom + bm.index + bm[0].length]);
  }

  const out: Array<[number, number]> = [];
  INLINE_MATH_RE.lastIndex = 0;
  let mm: RegExpExecArray | null;
  while ((mm = INLINE_MATH_RE.exec(lineText)) !== null) {
    const absFrom = lineFrom + mm.index;
    const absTo = absFrom + mm[0].length;
    if (!overlapsAny(absFrom, absTo, backticks)) {
      out.push([absFrom, absTo]);
    }
  }
  return out;
}

function buildDecorations(
  view: EditorView,
  activeLines: Set<number>,
  pinnedImageLine: number | null,
  config: LivePreviewConfig
): DecorationSet {
  const { state } = view;
  const rawItems: ReplaceableSpan<Decoration>[] = [];
  const currentNotePath = config.getCurrentPath?.() ?? "";
  const fmEndLine = detectFrontmatterEndLine(state.doc);

  const pushReplace = (from: number, to: number, payload: Decoration) => {
    if (to <= from) return;
    if (state.doc.lineAt(from).number !== state.doc.lineAt(to).number) return;
    rawItems.push({ from, to, isReplace: true, payload });
  };

  for (const { from, to } of view.visibleRanges) {
    const visStartLine = state.doc.lineAt(from).number;
    const visEndLine = state.doc.lineAt(to).number;
    const codeBlockLines = new Set<number>();
    const collapsedTableLines = new Set<number>();
    const collapsedBlocks = collectCollapsedDiagramAndMathLines(
      state,
      visStartLine,
      visEndLine,
      fmEndLine
    );
    const mathBlockLines = new Set<number>(collapsedBlocks.mathBlockLines);
    const decoratedBlockquoteLines = new Set<number>();
    const decoratedListLines = new Set<number>();
    const taskLines = new Set<number>();
    const inlineCodeSpansByLine = new Map<number, Array<[number, number]>>();
    const inlineMathSpansByLine = new Map<number, Array<[number, number]>>();
    const occupiedLinkSpansByLine = new Map<number, Array<[number, number]>>();

    // 0. Decorate YAML Frontmatter (`1 .. fmEndLine`) and prevent misparsing `---` as H2 / HR
    if (fmEndLine >= 2 && visStartLine <= fmEndLine) {
      const endFm = Math.min(fmEndLine, visEndLine);
      for (let l = visStartLine; l <= endFm; l++) {
        const lineObj = state.doc.line(l);
        let cls = "on-frontmatter-line";
        if (l === 1) cls += " on-frontmatter-first";
        if (l === fmEndLine) cls += " on-frontmatter-last";
        if ((l === 1 || l === fmEndLine) && !activeLines.has(l)) {
          cls += " on-frontmatter-fence";
        }
        rawItems.push({
          from: lineObj.from,
          to: lineObj.from,
          isReplace: false,
          payload: Decoration.line({ class: cls }),
        });
      }
    }

    // Pre-detect task list lines & inline math `$...$` on visible lines
    for (let l = Math.max(fmEndLine + 1, visStartLine); l <= visEndLine; l++) {
      const lineObj = state.doc.line(l);
      if (TASK_LINE_RE.test(lineObj.text)) {
        taskLines.add(l);
      }
      const mathSpans = findInlineMathSpansOnLine(lineObj.from, lineObj.text);
      if (mathSpans.length > 0) {
        inlineMathSpansByLine.set(l, mathSpans);
      }
    }

    // 1. AST-driven Markdown & CodeBlock decorations within visible viewport
    syntaxTree(state).iterate({
      from,
      to,
      enter(node) {
        const lineNum = state.doc.lineAt(node.from).number;
        if (lineNum <= fmEndLine && node.name !== "Document") {
          return false;
        }
        const isLineActive = activeLines.has(lineNum);
        const lineMathSpans = inlineMathSpansByLine.get(lineNum);

        if (node.name === "Table") {
          const firstLine = state.doc.lineAt(node.from);
          const lastLine = state.doc.lineAt(Math.max(node.from, node.to - 1));
          if (
            lastLine.number > firstLine.number &&
            !selectionTouchesRange(state, firstLine.from, lastLine.to)
          ) {
            for (
              let l = Math.max(firstLine.number, visStartLine);
              l <= Math.min(lastLine.number, visEndLine);
              l++
            ) {
              collapsedTableLines.add(l);
            }
            return false;
          }
          return;
        }

        if (node.name === "FencedCode") {
          const firstLine = state.doc.lineAt(node.from);
          const lastLine = state.doc.lineAt(node.to);
          const clampedStart = Math.max(firstLine.number, visStartLine);
          const clampedEnd = Math.min(lastLine.number, visEndLine);

          if (collapsedBlocks.mermaidLines.has(firstLine.number) || collapsedBlocks.mermaidLines.has(clampedStart)) {
            for (let l = clampedStart; l <= clampedEnd; l++) {
              codeBlockLines.add(l);
              inlineMathSpansByLine.delete(l);
              taskLines.delete(l);
            }
            return false;
          }

          const langMatch = FENCE_OPEN_RE.exec(firstLine.text);
          const langLabel = langMatch?.[1]?.trim() ?? "";
          const hasDistinctCloseLine =
            lastLine.number > firstLine.number && FENCE_CLOSE_RE.test(lastLine.text);
          const closeCollapsed = hasDistinctCloseLine && !activeLines.has(lastLine.number);

          for (let l = clampedStart; l <= clampedEnd; l++) {
            codeBlockLines.add(l);
            inlineMathSpansByLine.delete(l);
            taskLines.delete(l);
            const lineObj = state.doc.line(l);
            let cls = "on-codeblock-line";
            if (l === firstLine.number) cls += " on-codeblock-first";
            if (l === lastLine.number) {
              cls += " on-codeblock-last";
              if (closeCollapsed) cls += " on-codeblock-collapsed-end";
            }
            rawItems.push({
              from: lineObj.from,
              to: lineObj.from,
              isReplace: false,
              payload: Decoration.line({ class: cls }),
            });
          }

          if (
            firstLine.number >= visStartLine &&
            firstLine.number <= visEndLine &&
            !activeLines.has(firstLine.number) &&
            firstLine.to > firstLine.from
          ) {
            const codeFrom = Math.min(firstLine.to + 1, node.to);
            const codeTo = hasDistinctCloseLine
              ? Math.max(codeFrom, lastLine.from - 1)
              : node.to;
            pushReplace(
              firstLine.from,
              firstLine.to,
              Decoration.replace({
                widget: new CodeFenceHeaderWidget(langLabel, codeFrom, codeTo),
              })
            );
          }

          if (
            closeCollapsed &&
            lastLine.number >= visStartLine &&
            lastLine.number <= visEndLine &&
            lastLine.to > lastLine.from
          ) {
            pushReplace(lastLine.from, lastLine.to, Decoration.replace({}));
          }
          return false;
        }

        if (node.name === "Blockquote") {
          const bqStart = Math.max(state.doc.lineAt(node.from).number, visStartLine);
          const bqEnd = Math.min(state.doc.lineAt(node.to).number, visEndLine);
          for (let l = bqStart; l <= bqEnd; l++) {
            if (decoratedBlockquoteLines.has(l) || l <= fmEndLine) continue;
            decoratedBlockquoteLines.add(l);
            const lineObj = state.doc.line(l);
            rawItems.push({
              from: lineObj.from,
              to: lineObj.from,
              isReplace: false,
              payload: Decoration.line({ class: "on-blockquote-line" }),
            });
            if (!activeLines.has(l)) {
              const qm = QUOTE_PREFIX_RE.exec(lineObj.text);
              if (qm) {
                const depth = (qm[1].match(/>/g) ?? []).length;
                const replaceEnd = lineObj.from + qm[1].length;
                pushReplace(
                  lineObj.from,
                  replaceEnd,
                  depth > 1
                    ? Decoration.replace({ widget: new NestedQuoteWidget(depth - 1) })
                    : Decoration.replace({})
                );
              }
            }
          }
          return;
        }

        if (node.name === "ListMark") {
          const parentItem = node.node.parent;
          const listContainer = parentItem?.parent;
          if (!listContainer) return;

          if (!decoratedListLines.has(lineNum)) {
            decoratedListLines.add(lineNum);
            const lineObj = state.doc.line(lineNum);
            rawItems.push({
              from: lineObj.from,
              to: lineObj.from,
              isReplace: false,
              payload: Decoration.line({ class: "on-list-line" }),
            });
          }

          if (listContainer.name === "BulletList") {
            // Task items (`- [ ]`) replace both `- ` and `[ ]` together below so no duplicate bullet appears
            if (taskLines.has(lineNum)) return;
            if (!isLineActive) {
              let depth = -1;
              for (let p = parentItem.parent; p; p = p.parent) {
                if (p.name === "BulletList" || p.name === "OrderedList") {
                  depth++;
                }
              }
              pushReplace(
                node.from,
                node.to,
                Decoration.replace({ widget: new BulletMarkerWidget(Math.max(0, depth)) })
              );
            }
          } else if (listContainer.name === "OrderedList") {
            rawItems.push({
              from: node.from,
              to: node.to,
              isReplace: false,
              payload: Decoration.mark({ class: "on-ordered-list-mark" }),
            });
          }
          return;
        }

        if (node.name === "HorizontalRule") {
          const hrLine = state.doc.lineAt(node.from);
          if (!activeLines.has(hrLine.number) && hrLine.to > hrLine.from) {
            pushReplace(
              hrLine.from,
              hrLine.to,
              Decoration.replace({ widget: new HorizontalRuleWidget() })
            );
          }
          return;
        }

        if (node.name.startsWith("ATXHeading")) {
          const level = node.name.slice("ATXHeading".length);
          rawItems.push({
            from: node.from,
            to: node.to,
            isReplace: false,
            payload: Decoration.mark({ class: `on-heading on-h${level}` }),
          });
          return;
        }

        if (node.name === "SetextHeading1" || node.name === "SetextHeading2") {
          const level = node.name === "SetextHeading1" ? "1" : "2";
          const hm = node.node.getChild("HeaderMark");
          const textEnd = hm ? Math.max(node.from, hm.from - 1) : node.to;
          if (textEnd > node.from) {
            rawItems.push({
              from: node.from,
              to: textEnd,
              isReplace: false,
              payload: Decoration.mark({ class: `on-heading on-h${level}` }),
            });
          }
          if (hm) {
            const startL = state.doc.lineAt(node.from).number;
            const endL = state.doc.lineAt(hm.from).number;
            let anyActive = false;
            for (let l = startL; l <= endL; l++) {
              if (activeLines.has(l)) anyActive = true;
            }
            if (!anyActive) {
              const hmLine = state.doc.line(endL);
              rawItems.push({
                from: hmLine.from,
                to: hmLine.from,
                isReplace: false,
                payload: Decoration.line({ class: "on-codeblock-collapsed-end" }),
              });
              if (hmLine.to > hmLine.from) {
                pushReplace(hmLine.from, hmLine.to, Decoration.replace({}));
              }
            }
          }
          return;
        }

        if (node.name === "HeaderMark" && !isLineActive) {
          if (node.node.parent?.name.startsWith("ATXHeading")) {
            const after = Math.min(node.to + 1, state.doc.length);
            const hideEnd = state.doc.sliceString(node.to, after) === " " ? after : node.to;
            pushReplace(node.from, hideEnd, Decoration.replace({}));
          }
          return;
        }

        if (node.name === "Link") {
          const endLineNum = state.doc.lineAt(node.to).number;
          if (endLineNum !== lineNum) return;
          const linkList = occupiedLinkSpansByLine.get(lineNum) ?? [];
          linkList.push([node.from, node.to]);
          occupiedLinkSpansByLine.set(lineNum, linkList);

          const rawLink = state.doc.sliceString(node.from, node.to);
          if (!rawLink.startsWith("[") || !rawLink.endsWith(")")) return;
          const splitIdx = rawLink.indexOf("](");
          if (splitIdx <= 1) return;

          const labelFrom = node.from + 1;
          const labelTo = node.from + splitIdx;
          const destRaw = rawLink.slice(splitIdx + 2, -1);
          const href = cleanParsedLinkHref(destRaw);
          if (!href) return;

          rawItems.push({
            from: labelFrom,
            to: labelTo,
            isReplace: false,
            payload: Decoration.mark({
              class: "on-md-link",
              attributes: {
                "data-md-link": href,
                title: `${href}（点击或 ⌘+点击打开）`,
              },
            }),
          });

          if (!isLineActive) {
            pushReplace(node.from, node.from + 1, Decoration.replace({}));
            pushReplace(labelTo, node.to, Decoration.replace({}));
          }
          return;
        }

        if (node.name === "Autolink") {
          const endLineNum = state.doc.lineAt(node.to).number;
          if (endLineNum !== lineNum || node.to - node.from < 4) return;
          const linkList = occupiedLinkSpansByLine.get(lineNum) ?? [];
          linkList.push([node.from, node.to]);
          occupiedLinkSpansByLine.set(lineNum, linkList);

          const href = state.doc.sliceString(node.from + 1, node.to - 1).trim();
          if (!href) return;
          rawItems.push({
            from: node.from + 1,
            to: node.to - 1,
            isReplace: false,
            payload: Decoration.mark({
              class: "on-md-link",
              attributes: {
                "data-md-link": href,
                title: `${href}（点击或 ⌘+点击打开）`,
              },
            }),
          });
          if (!isLineActive) {
            pushReplace(node.from, node.from + 1, Decoration.replace({}));
            pushReplace(node.to - 1, node.to, Decoration.replace({}));
          }
          return false;
        }

        if (node.name === "URL") {
          const parentName = node.node.parent?.name;
          if (parentName === "Link" || parentName === "Image" || parentName === "Autolink") {
            return;
          }
          const linkList = occupiedLinkSpansByLine.get(lineNum) ?? [];
          linkList.push([node.from, node.to]);
          occupiedLinkSpansByLine.set(lineNum, linkList);

          const href = state.doc.sliceString(node.from, node.to).trim();
          if (href) {
            rawItems.push({
              from: node.from,
              to: node.to,
              isReplace: false,
              payload: Decoration.mark({
                class: "on-md-link",
                attributes: {
                  "data-md-link": href,
                  title: `${href}（⌘+点击打开）`,
                },
              }),
            });
          }
          return;
        }

        if (node.name === "Escape") {
          if (!isLineActive && node.to - node.from >= 2) {
            pushReplace(node.from, node.from + 1, Decoration.replace({}));
          }
          return;
        }

        // Skip Markdown emphasis/strikethrough if inside `$...$` inline math!
        if (
          lineMathSpans &&
          (node.name === "StrongEmphasis" ||
            node.name === "Emphasis" ||
            node.name === "Strikethrough" ||
            node.name === "EmphasisMark" ||
            node.name === "StrikethroughMark") &&
          overlapsAny(node.from, node.to, lineMathSpans)
        ) {
          return false;
        }

        if (node.name === "StrongEmphasis") {
          rawItems.push({
            from: node.from,
            to: node.to,
            isReplace: false,
            payload: Decoration.mark({ class: "on-strong" }),
          });
        } else if (node.name === "Emphasis") {
          rawItems.push({
            from: node.from,
            to: node.to,
            isReplace: false,
            payload: Decoration.mark({ class: "on-em" }),
          });
        } else if (node.name === "Strikethrough") {
          rawItems.push({
            from: node.from,
            to: node.to,
            isReplace: false,
            payload: Decoration.mark({ class: "on-strikethrough" }),
          });
        } else if (node.name === "InlineCode") {
          rawItems.push({
            from: node.from,
            to: node.to,
            isReplace: false,
            payload: Decoration.mark({ class: "on-inline-code" }),
          });
          const list = inlineCodeSpansByLine.get(lineNum) ?? [];
          list.push([node.from, node.to]);
          inlineCodeSpansByLine.set(lineNum, list);
        } else if (
          (node.name === "EmphasisMark" || node.name === "StrikethroughMark") &&
          !isLineActive
        ) {
          pushReplace(node.from, node.to, Decoration.replace({}));
        } else if (
          node.name === "CodeMark" &&
          node.node.parent?.name === "InlineCode" &&
          !isLineActive
        ) {
          // Only hide backticks for InlineCode — NEVER strip ``` fences on raw FencedCode lines!
          pushReplace(node.from, node.to, Decoration.replace({}));
        }
      },
    });

    // 1.5 Detect `$$ ... $$` Display Math Blocks outside fenced code
    const scanStart = Math.max(fmEndLine + 1, visStartLine - 40);
    const scanEnd = Math.min(state.doc.lines, visEndLine + 40);
    let openMathFenceLine: number | null = null;
    for (let l = scanStart; l <= scanEnd; l++) {
      if (codeBlockLines.has(l) || collapsedTableLines.has(l)) continue;
      const lineObj = state.doc.line(l);
      if (/^\s*\$\$\s*$/.test(lineObj.text)) {
        if (openMathFenceLine === null) {
          openMathFenceLine = l;
        } else {
          const blockStart = openMathFenceLine;
          const blockEnd = l;
          openMathFenceLine = null;
          if (blockEnd >= visStartLine && blockStart <= visEndLine) {
            let anyActive = false;
            for (let m = blockStart; m <= blockEnd; m++) {
              if (activeLines.has(m)) anyActive = true;
            }
            // When inactive, `diagramMathPreviewExtension` collapses the block into a rendered MathML widget
            if (!anyActive) {
              for (
                let m = Math.max(blockStart, visStartLine);
                m <= Math.min(blockEnd, visEndLine);
                m++
              ) {
                mathBlockLines.add(m);
              }
              continue;
            }
            for (
              let m = Math.max(blockStart, visStartLine);
              m <= Math.min(blockEnd, visEndLine);
              m++
            ) {
              mathBlockLines.add(m);
              const mLine = state.doc.line(m);
              let cls = "on-math-block-line";
              if (m === blockStart) cls += " on-math-block-first";
              if (m === blockEnd) cls += " on-math-block-last";
              rawItems.push({
                from: mLine.from,
                to: mLine.from,
                isReplace: false,
                payload: Decoration.line({ class: cls }),
              });
            }
          }
        }
      }
    }

    // 2. Line-level Task Checkboxes, Images, Wikilinks, Inline Math, Highlights,
    //    Underlines, `<kbd>`, `<font color>`, Superscript `^...^`, and Subscript `~...~`
    let pos = from;
    while (pos <= to) {
      const line = state.doc.lineAt(pos);
      if (
        line.number > fmEndLine &&
        !codeBlockLines.has(line.number) &&
        !collapsedTableLines.has(line.number) &&
        !mathBlockLines.has(line.number)
      ) {
        const isLineActive = activeLines.has(line.number);
        const inlineCodeSpans = inlineCodeSpansByLine.get(line.number) ?? [];
        const occupiedLinkSpans = occupiedLinkSpansByLine.get(line.number) ?? [];
        const lineMathSpans = inlineMathSpansByLine.get(line.number) ?? [];
        const occupiedImageSpans: Array<[number, number]> = [];

        const isProtectedSpan = (sFrom: number, sTo: number) =>
          overlapsAny(sFrom, sTo, inlineCodeSpans) ||
          overlapsAny(sFrom, sTo, occupiedImageSpans) ||
          overlapsAny(sFrom, sTo, occupiedLinkSpans) ||
          overlapsAny(sFrom, sTo, lineMathSpans);

        // Task list checkbox (`- [ ]` / `- [x]`): replaces BOTH `- ` and `[ ]` cleanly!
        const taskMatch = TASK_LINE_RE.exec(line.text);
        if (taskMatch) {
          const bulletStart = line.from + taskMatch[1].length;
          const boxStart = bulletStart + taskMatch[2].length;
          const checked = taskMatch[3].toLowerCase() === "[x]";
          if (!isLineActive) {
            pushReplace(
              bulletStart,
              boxStart + 3,
              Decoration.replace({
                widget: new CheckboxWidget(checked, boxStart),
              })
            );
            if (checked && boxStart + 4 < line.to) {
              rawItems.push({
                from: boxStart + 4,
                to: line.to,
                isReplace: false,
                payload: Decoration.mark({ class: "on-task-done-text" }),
              });
            }
          }
        }

        // Inline & block Markdown/HTML images
        const images = extractImagesFromLine(line.text);
        images.forEach((img, ordinal) => {
          const absFrom = line.from + img.fromOffset;
          const absTo = line.from + img.toOffset;
          if (overlapsAny(absFrom, absTo, inlineCodeSpans)) return;
          occupiedImageSpans.push([absFrom, absTo]);

          const resolvedUrl = config.resolveImageSrc
            ? config.resolveImageSrc(img.src, currentNotePath)
            : img.src;
          if (!resolvedUrl) return;

          const isPinned = pinnedImageLine === line.number;
          const useBlockLayout = isLineActive || images.length === 1;
          const widget = new ImagePreviewWidget(
            resolvedUrl,
            img,
            ordinal,
            useBlockLayout,
            isPinned,
            config.onImageAction
          );
          if (!isLineActive) {
            pushReplace(absFrom, absTo, Decoration.replace({ widget }));
          } else {
            rawItems.push({
              from: absFrom,
              to: absTo,
              isReplace: false,
              payload: Decoration.mark({ class: "on-image-syntax-active" }),
            });
            rawItems.push({
              from: absTo,
              to: absTo,
              isReplace: false,
              payload: Decoration.widget({ widget, side: 1 }),
            });
          }
        });

        // Inline Math `$...$`
        for (const [mFrom, mTo] of lineMathSpans) {
          if (
            overlapsAny(mFrom, mTo, inlineCodeSpans) ||
            overlapsAny(mFrom, mTo, occupiedImageSpans) ||
            overlapsAny(mFrom, mTo, occupiedLinkSpans)
          ) {
            continue;
          }
          if (!isLineActive && mTo - mFrom > 2) {
            const latex = state.doc.sliceString(mFrom + 1, mTo - 1).trim();
            if (latex) {
              pushReplace(
                mFrom,
                mTo,
                Decoration.replace({
                  widget: new InlineMathWidget(latex, mFrom + 1),
                })
              );
              continue;
            }
          }
          rawItems.push({
            from: mFrom,
            to: mTo,
            isReplace: false,
            payload: Decoration.mark({ class: "on-inline-math" }),
          });
        }

        // [[Wikilinks]] (supports `[[Note|Alias]]` and `[[Note#Heading]]`)
        WIKILINK_RE.lastIndex = 0;
        let m: RegExpExecArray | null;
        while ((m = WIKILINK_RE.exec(line.text)) !== null) {
          const isEmbed = m.index > 0 && line.text[m.index - 1] === "!";
          const target = m[1].trim();
          if (isEmbed && isImageTargetPath(target)) continue;

          const fullFrom = line.from + m.index;
          const fullTo = fullFrom + m[0].length;
          if (isProtectedSpan(fullFrom, fullTo)) continue;

          rawItems.push({
            from: fullFrom,
            to: fullTo,
            isReplace: false,
            payload: Decoration.mark({
              class: "on-wikilink",
              attributes: { "data-wikilink": target },
            }),
          });
          if (!isLineActive && fullTo - fullFrom > 4) {
            if (m[3]) {
              const pipeIdx = m[0].lastIndexOf("|");
              if (pipeIdx > 2) {
                pushReplace(fullFrom, fullFrom + pipeIdx + 1, Decoration.replace({}));
                pushReplace(fullTo - 2, fullTo, Decoration.replace({}));
              }
            } else {
              pushReplace(fullFrom, fullFrom + 2, Decoration.replace({}));
              pushReplace(fullTo - 2, fullTo, Decoration.replace({}));
            }
          }
        }

        // `==Highlight==` Typora mark syntax
        HIGHLIGHT_RE.lastIndex = 0;
        let hm: RegExpExecArray | null;
        while ((hm = HIGHLIGHT_RE.exec(line.text)) !== null) {
          const fullFrom = line.from + hm.index;
          const fullTo = fullFrom + hm[0].length;
          if (isProtectedSpan(fullFrom, fullTo)) continue;
          rawItems.push({
            from: fullFrom,
            to: fullTo,
            isReplace: false,
            payload: Decoration.mark({ class: "on-highlight-mark" }),
          });
          if (!isLineActive && fullTo - fullFrom > 4) {
            pushReplace(fullFrom, fullFrom + 2, Decoration.replace({}));
            pushReplace(fullTo - 2, fullTo, Decoration.replace({}));
          }
        }

        // `<u>Underline</u>` Typora inline HTML syntax
        UNDERLINE_RE.lastIndex = 0;
        let um: RegExpExecArray | null;
        while ((um = UNDERLINE_RE.exec(line.text)) !== null) {
          const fullFrom = line.from + um.index;
          const fullTo = fullFrom + um[0].length;
          if (isProtectedSpan(fullFrom, fullTo)) continue;
          rawItems.push({
            from: fullFrom,
            to: fullTo,
            isReplace: false,
            payload: Decoration.mark({ class: "on-underline-mark" }),
          });
          if (!isLineActive && fullTo - fullFrom > 7) {
            pushReplace(fullFrom, fullFrom + 3, Decoration.replace({}));
            pushReplace(fullTo - 4, fullTo, Decoration.replace({}));
          }
        }

        // `<kbd>Shortcut</kbd>` keycap syntax
        KBD_RE.lastIndex = 0;
        let km: RegExpExecArray | null;
        while ((km = KBD_RE.exec(line.text)) !== null) {
          const fullFrom = line.from + km.index;
          const fullTo = fullFrom + km[0].length;
          if (isProtectedSpan(fullFrom, fullTo)) continue;
          rawItems.push({
            from: fullFrom + 5,
            to: fullTo - 6,
            isReplace: false,
            payload: Decoration.mark({ class: "on-kbd-mark" }),
          });
          if (!isLineActive) {
            pushReplace(fullFrom, fullFrom + 5, Decoration.replace({}));
            pushReplace(fullTo - 6, fullTo, Decoration.replace({}));
          }
        }

        // `<font color="red">文本</font>` / `<span style="color:#e11d48">文本</span>`
        COLOR_TAG_RE.lastIndex = 0;
        let cm: RegExpExecArray | null;
        while ((cm = COLOR_TAG_RE.exec(line.text)) !== null) {
          const rawColor = (cm[3] ?? cm[5] ?? "").trim();
          if (!SAFE_CSS_COLOR_RE.test(rawColor)) continue;
          const fullFrom = line.from + cm.index;
          const fullTo = fullFrom + cm[0].length;
          if (isProtectedSpan(fullFrom, fullTo)) continue;
          const closeTagLen = cm[1].length + 3; // `</font>` or `</span>`
          const openTagLen = cm[0].length - cm[6].length - closeTagLen;
          const innerFrom = fullFrom + openTagLen;
          const innerTo = fullTo - closeTagLen;
          if (innerTo > innerFrom) {
            rawItems.push({
              from: innerFrom,
              to: innerTo,
              isReplace: false,
              payload: Decoration.mark({
                attributes: { style: `color: ${rawColor}` },
              }),
            });
            if (!isLineActive) {
              pushReplace(fullFrom, innerFrom, Decoration.replace({}));
              pushReplace(innerTo, fullTo, Decoration.replace({}));
            }
          }
        }

        // `^Superscript^`
        SUPERSCRIPT_RE.lastIndex = 0;
        let supM: RegExpExecArray | null;
        while ((supM = SUPERSCRIPT_RE.exec(line.text)) !== null) {
          const fullFrom = line.from + supM.index;
          const fullTo = fullFrom + supM[0].length;
          if (isProtectedSpan(fullFrom, fullTo)) continue;
          rawItems.push({
            from: fullFrom + 1,
            to: fullTo - 1,
            isReplace: false,
            payload: Decoration.mark({ class: "on-sup-mark" }),
          });
          if (!isLineActive && fullTo - fullFrom > 2) {
            pushReplace(fullFrom, fullFrom + 1, Decoration.replace({}));
            pushReplace(fullTo - 1, fullTo, Decoration.replace({}));
          }
        }

        // `~Subscript~` (single tilde only, skipping `~~strikethrough~~` and URLs)
        SUBSCRIPT_RE.lastIndex = 0;
        let subM: RegExpExecArray | null;
        while ((subM = SUBSCRIPT_RE.exec(line.text)) !== null) {
          const fullFrom = line.from + subM.index;
          const fullTo = fullFrom + subM[0].length;
          if (isProtectedSpan(fullFrom, fullTo)) continue;
          rawItems.push({
            from: fullFrom + 1,
            to: fullTo - 1,
            isReplace: false,
            payload: Decoration.mark({ class: "on-sub-mark" }),
          });
          if (!isLineActive && fullTo - fullFrom > 2) {
            pushReplace(fullFrom, fullFrom + 1, Decoration.replace({}));
            pushReplace(fullTo - 1, fullTo, Decoration.replace({}));
          }
        }
      }

      if (line.to >= to) break;
      pos = line.to + 1;
    }
  }

  const safeRanges: Range<Decoration>[] = filterNonOverlappingReplaces(rawItems).map((item) =>
    item.from === item.to
      ? item.payload.range(item.from)
      : item.payload.range(item.from, item.to)
  );

  return Decoration.set(safeRanges, true);
}

const livePreviewStyles = EditorView.baseTheme({
  ".on-heading": { fontWeight: "700", letterSpacing: "-0.02em" },
  ".on-h1": { fontSize: "1.75em", lineHeight: "1.35" },
  ".on-h2": { fontSize: "1.4em", lineHeight: "1.4" },
  ".on-h3": { fontSize: "1.18em", lineHeight: "1.45" },
  ".on-h4": { fontSize: "1.06em", lineHeight: "1.5" },
  ".on-h5": { fontSize: "1em", lineHeight: "1.5" },
  ".on-h6": { fontSize: "0.94em", lineHeight: "1.5", color: "var(--fg-muted)" },
  ".on-strong": { fontWeight: "700" },
  ".on-em": { fontStyle: "italic" },
  ".on-strikethrough": { textDecoration: "line-through", opacity: "0.7" },
  ".on-underline-mark": {
    textDecoration: "underline",
    textUnderlineOffset: "3px",
    textDecorationSkipInk: "none",
  },
  ".on-highlight-mark": {
    backgroundColor: "var(--mark-bg, rgba(250, 204, 21, 0.32))",
    color: "inherit",
    borderRadius: "3px",
    padding: "0 2px",
  },
  ".on-sup-mark": {
    verticalAlign: "super",
    fontSize: "0.76em",
    lineHeight: "1",
  },
  ".on-sub-mark": {
    verticalAlign: "sub",
    fontSize: "0.76em",
    lineHeight: "1",
  },
  ".on-kbd-mark": {
    fontFamily: "var(--font-mono, ui-monospace, monospace)",
    fontSize: "0.82em",
    padding: "1px 6px",
    borderRadius: "5px",
    backgroundColor: "var(--bg-sidebar)",
    border: "1px solid var(--border-subtle)",
    boxShadow: "0 1px 0 var(--border-subtle)",
  },
  ".on-inline-code": {
    fontFamily: "var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace)",
    fontSize: "0.88em",
    padding: "1px 5px",
    borderRadius: "4px",
    backgroundColor: "rgba(127, 127, 140, 0.14)",
  },
  ".on-inline-math": {
    fontFamily: '"Cambria Math", "STIX Two Math", "Times New Roman", serif',
    fontSize: "1.03em",
    padding: "0 2px",
    color: "var(--fg-primary)",
  },
  ".cm-line.on-math-block-line": {
    fontFamily: '"Cambria Math", "STIX Two Math", "Times New Roman", serif',
    fontSize: "1.08em",
    textAlign: "center",
    backgroundColor: "color-mix(in srgb, var(--code-bg) 70%, transparent)",
    borderLeft: "1px solid var(--code-border)",
    borderRight: "1px solid var(--code-border)",
    padding: "2px 14px",
  },
  ".cm-line.on-math-block-first": {
    borderTop: "1px solid var(--code-border)",
    borderTopLeftRadius: "8px",
    borderTopRightRadius: "8px",
    marginTop: "6px",
    paddingTop: "6px",
  },
  ".cm-line.on-math-block-last": {
    borderBottom: "1px solid var(--code-border)",
    borderBottomLeftRadius: "8px",
    borderBottomRightRadius: "8px",
    marginBottom: "6px",
    paddingBottom: "6px",
  },
  ".cm-line.on-frontmatter-line": {
    fontFamily: "var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace)",
    fontSize: "0.82em",
    lineHeight: "1.55",
    color: "var(--fg-muted)",
    backgroundColor: "color-mix(in srgb, var(--bg-sidebar) 75%, transparent)",
    borderLeft: "1px solid var(--border-subtle)",
    borderRight: "1px solid var(--border-subtle)",
    paddingLeft: "12px",
    paddingRight: "12px",
  },
  ".cm-line.on-frontmatter-first": {
    borderTop: "1px solid var(--border-subtle)",
    borderTopLeftRadius: "8px",
    borderTopRightRadius: "8px",
    paddingTop: "4px",
  },
  ".cm-line.on-frontmatter-last": {
    borderBottom: "1px solid var(--border-subtle)",
    borderBottomLeftRadius: "8px",
    borderBottomRightRadius: "8px",
    paddingBottom: "4px",
    marginBottom: "8px",
  },
  ".cm-line.on-frontmatter-fence": {
    opacity: "0.45",
  },
  ".cm-line.on-list-line": {
    paddingTop: "1px",
    paddingBottom: "1px",
  },
  ".on-bullet-marker": {
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    width: "1.05em",
    color: "var(--accent)",
    fontWeight: "700",
    userSelect: "none",
  },
  ".on-bullet-marker.on-bullet-d0": {
    fontSize: "1.12em",
  },
  ".on-bullet-marker.on-bullet-d1": {
    fontSize: "1.08em",
    opacity: "0.85",
  },
  ".on-bullet-marker.on-bullet-d2": {
    fontSize: "0.82em",
    opacity: "0.75",
  },
  ".on-ordered-list-mark": {
    color: "var(--accent)",
    fontWeight: "600",
    fontVariantNumeric: "tabular-nums",
  },
  ".on-task-checkbox": {
    marginRight: "7px",
    verticalAlign: "middle",
    accentColor: "var(--accent)",
    cursor: "pointer",
  },
  ".on-task-done-text": {
    color: "var(--fg-muted)",
    textDecoration: "line-through",
    opacity: "0.78",
  },
  ".cm-line.on-codeblock-line": {
    fontFamily: "var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace)",
    fontSize: "0.875em",
    lineHeight: "1.6",
    backgroundColor: "var(--code-bg, rgba(127, 127, 140, 0.08))",
    borderLeft: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    borderRight: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    paddingLeft: "14px",
    paddingRight: "14px",
  },
  ".cm-line.on-codeblock-first": {
    borderTop: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    borderTopLeftRadius: "8px",
    borderTopRightRadius: "8px",
    paddingTop: "4px",
    marginTop: "6px",
  },
  ".cm-line.on-codeblock-last": {
    borderBottom: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    borderBottomLeftRadius: "8px",
    borderBottomRightRadius: "8px",
    paddingBottom: "6px",
    marginBottom: "6px",
  },
  ".cm-line.on-codeblock-collapsed-end": {
    lineHeight: "0.35",
    minHeight: "6px",
    paddingTop: "0",
    paddingBottom: "4px",
  },
  ".on-codeblock-header": {
    display: "inline-flex",
    width: "100%",
    alignItems: "center",
    justifyContent: "space-between",
    padding: "2px 0 4px",
    borderBottom: "1px solid var(--code-border, rgba(127, 127, 140, 0.16))",
    userSelect: "none",
  },
  ".on-codeblock-lang": {
    fontSize: "10px",
    fontWeight: "600",
    letterSpacing: "0.05em",
    color: "var(--fg-muted)",
  },
  ".on-codeblock-copy": {
    fontSize: "11px",
    color: "var(--fg-muted)",
    background: "transparent",
    border: "none",
    borderRadius: "4px",
    padding: "1px 6px",
    cursor: "pointer",
  },
  ".on-codeblock-copy:hover": {
    color: "var(--fg-primary)",
    backgroundColor: "rgba(127, 127, 140, 0.15)",
  },
  ".cm-line.on-blockquote-line": {
    borderLeft: "3px solid var(--accent)",
    backgroundColor: "var(--quote-bg, rgba(37, 99, 235, 0.05))",
    paddingLeft: "12px",
    color: "var(--fg-muted)",
  },
  ".on-quote-nest": {
    display: "inline-flex",
    alignItems: "stretch",
    verticalAlign: "middle",
    marginRight: "6px",
  },
  ".on-quote-nest-bar": {
    display: "inline-block",
    width: "2px",
    height: "1.1em",
    marginRight: "8px",
    borderRadius: "1px",
    backgroundColor: "color-mix(in srgb, var(--accent) 55%, transparent)",
  },
  ".on-hr-widget": {
    display: "inline-block",
    width: "100%",
    height: "1px",
    backgroundColor: "var(--border-subtle, rgba(127, 127, 140, 0.28))",
    verticalAlign: "middle",
  },
  ".on-image-card": {
    position: "relative",
    display: "inline-block",
    verticalAlign: "middle",
    maxWidth: "100%",
    margin: "6px 6px 6px 0",
    lineHeight: "1.4",
  },
  ".on-image-card.on-image-card-block": {
    display: "block",
    width: "fit-content",
    maxWidth: "100%",
    margin: "8px 0",
  },
  ".on-image-toolbar": {
    position: "absolute",
    top: "8px",
    right: "8px",
    zIndex: "8",
    display: "inline-flex",
    alignItems: "center",
    gap: "2px",
    padding: "3px 5px",
    borderRadius: "999px",
    backgroundColor: "rgba(22, 23, 28, 0.82)",
    backdropFilter: "blur(14px) saturate(160%)",
    WebkitBackdropFilter: "blur(14px) saturate(160%)",
    border: "1px solid rgba(255, 255, 255, 0.14)",
    boxShadow: "0 8px 24px -4px rgba(0, 0, 0, 0.34), 0 2px 6px rgba(0, 0, 0, 0.18)",
    opacity: "0",
    transform: "translateY(-2px)",
    pointerEvents: "none",
    transition: "opacity 140ms ease, transform 140ms ease",
    userSelect: "none",
  },
  ".on-image-card:hover .on-image-toolbar, .on-image-card.on-image-toolbar-pinned .on-image-toolbar": {
    opacity: "1",
    transform: "translateY(0)",
    pointerEvents: "auto",
  },
  ".on-img-tool-btn": {
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    fontFamily: "var(--font-sans, sans-serif)",
    fontSize: "11px",
    fontWeight: "500",
    lineHeight: "1",
    color: "rgba(255, 255, 255, 0.88)",
    background: "transparent",
    border: "none",
    borderRadius: "999px",
    height: "22px",
    padding: "0 7px",
    cursor: "pointer",
    whiteSpace: "nowrap",
    transition: "background-color 120ms ease, color 120ms ease",
  },
  ".on-img-icon-btn": {
    width: "24px",
    padding: "0",
  },
  ".on-img-tool-btn:hover": {
    color: "#ffffff",
    backgroundColor: "rgba(255, 255, 255, 0.16)",
  },
  ".on-img-zoom-pill.is-active": {
    color: "#ffffff",
    backgroundColor: "var(--accent)",
    fontWeight: "600",
  },
  ".on-img-tool-sep": {
    width: "1px",
    height: "12px",
    margin: "0 3px",
    backgroundColor: "rgba(255, 255, 255, 0.18)",
  },
  ".on-image-preview": {
    display: "block",
    maxWidth: "100%",
    maxHeight: "560px",
    height: "auto",
    borderRadius: "8px",
    border: "1px solid var(--border-subtle, rgba(127, 127, 140, 0.22))",
    boxShadow: "0 1px 4px rgba(0, 0, 0, 0.06)",
    transition: "box-shadow 140ms ease, border-color 140ms ease",
  },
  ".on-image-card:hover .on-image-preview": {
    borderColor: "color-mix(in srgb, var(--accent) 42%, var(--border-subtle))",
    boxShadow: "0 4px 16px rgba(0, 0, 0, 0.09)",
  },
  ".on-image-missing": {
    display: "inline-flex",
    alignItems: "center",
    fontSize: "12px",
    fontFamily: "var(--font-mono, ui-monospace, monospace)",
    color: "var(--fg-muted)",
    backgroundColor: "var(--code-bg, rgba(127, 127, 140, 0.1))",
    border: "1px dashed var(--border-subtle, rgba(127, 127, 140, 0.35))",
    borderRadius: "6px",
    padding: "4px 10px",
  },
  ".on-image-syntax-active": {
    fontFamily: "var(--font-mono, ui-monospace, monospace)",
    fontSize: "0.85em",
    color: "var(--fg-muted)",
    backgroundColor: "var(--code-bg, rgba(127, 127, 140, 0.1))",
    borderRadius: "4px",
    padding: "1px 5px",
    wordBreak: "break-all",
    boxDecorationBreak: "clone",
    WebkitBoxDecorationBreak: "clone",
  },
  ".on-wikilink, .on-md-link": {
    color: "var(--accent)",
    textDecoration: "underline",
    textUnderlineOffset: "3px",
    textDecorationSkipInk: "none",
    cursor: "pointer",
  },
});

export function livePreviewExtension(
  configOrCallback?: LivePreviewConfig | ((target: string) => void)
): Extension {
  const config: LivePreviewConfig =
    typeof configOrCallback === "function"
      ? { onWikiLinkClick: configOrCallback }
      : (configOrCallback ?? {});

  const plugin = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      activeKey: string;
      pinnedImageLine: number | null = null;

      constructor(view: EditorView) {
        const active = activeLineNumbers(view.state);
        this.activeKey = active.key;
        this.decorations = buildDecorations(view, active.set, this.pinnedImageLine, config);
      }

      update(update: ViewUpdate) {
        const treeChanged = syntaxTree(update.state) !== syntaxTree(update.startState);
        if (!update.docChanged && !update.viewportChanged && !update.selectionSet && !treeChanged) {
          return;
        }

        if (update.docChanged) {
          const newHeadLine = update.state.doc.lineAt(update.state.selection.main.head);
          const oldPos = Math.min(
            update.startState.selection.main.head,
            update.startState.doc.length
          );
          const oldHeadLine = update.startState.doc.lineAt(oldPos);
          const prevCount = extractImagesFromLine(oldHeadLine.text).length;
          const nextCount = extractImagesFromLine(newHeadLine.text).length;
          if (nextCount > prevCount) {
            this.pinnedImageLine = newHeadLine.number;
          } else if (this.pinnedImageLine !== null && nextCount === 0) {
            this.pinnedImageLine = null;
          }
        }

        const nextActive = activeLineNumbers(update.state);
        if (this.pinnedImageLine !== null && !nextActive.set.has(this.pinnedImageLine)) {
          this.pinnedImageLine = null;
        }

        if (!update.docChanged && !update.viewportChanged && !treeChanged && update.selectionSet) {
          if (nextActive.key === this.activeKey && this.pinnedImageLine === null) {
            return;
          }
          this.activeKey = nextActive.key;
          this.decorations = buildDecorations(
            update.view,
            nextActive.set,
            this.pinnedImageLine,
            config
          );
          return;
        }

        this.activeKey = nextActive.key;
        this.decorations = buildDecorations(
          update.view,
          nextActive.set,
          this.pinnedImageLine,
          config
        );
      }
    },
    {
      decorations: (v) => v.decorations,
    }
  );

  // Use mousedown for collapsed links (before selection moves onto the line and unfolds it!)
  // and Cmd/Ctrl+Click on active lines so both direct link-click and unfolded editing feel effortless.
  const clickHandler = EditorView.domEventHandlers({
    mousedown(event, view) {
      if (event.button !== 0 || event.altKey) return false;
      const target = event.target as HTMLElement | null;

      const wikiEl = target?.closest?.("[data-wikilink]");
      if (wikiEl && config.onWikiLinkClick) {
        const domPos = view.posAtDOM(wikiEl);
        const clickedLine = view.state.doc.lineAt(domPos).number;
        const isLineActive = activeLineNumbers(view.state).set.has(clickedLine);
        if (!isLineActive || event.metaKey || event.ctrlKey) {
          const linkTarget = wikiEl.getAttribute("data-wikilink");
          if (linkTarget) {
            event.preventDefault();
            config.onWikiLinkClick(linkTarget);
            return true;
          }
        }
      }

      const mdLinkEl = target?.closest?.("[data-md-link]");
      if (mdLinkEl && config.onLinkClick) {
        const domPos = view.posAtDOM(mdLinkEl);
        const clickedLine = view.state.doc.lineAt(domPos).number;
        const isLineActive = activeLineNumbers(view.state).set.has(clickedLine);
        const isCollapsedMarkdownLink = !isLineActive && !mdLinkEl.textContent?.startsWith("http");
        if (event.metaKey || event.ctrlKey || isCollapsedMarkdownLink || !isLineActive) {
          const href = mdLinkEl.getAttribute("data-md-link");
          if (href) {
            event.preventDefault();
            config.onLinkClick(href);
            return true;
          }
        }
      }

      return false;
    },
  });

  return [
    livePreviewStyles,
    tablePreviewExtension({
      onWikiLinkClick: config.onWikiLinkClick,
      onLinkClick: config.onLinkClick,
    }),
    diagramMathPreviewExtension(),
    plugin,
    clickHandler,
  ];
}
