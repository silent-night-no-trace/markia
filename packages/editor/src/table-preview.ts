import { syntaxTree } from "@codemirror/language";
import { type EditorState, type Extension, type Range, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";

export interface TablePreviewConfig {
  onWikiLinkClick?: (target: string) => void;
  onLinkClick?: (href: string) => void;
}

type CellAlign = "left" | "center" | "right";

interface ParsedMarkdownTable {
  headers: string[];
  alignments: CellAlign[];
  rows: string[][];
}

const DELIMITER_ROW_RE =
  /^\s*\|?\s*:?-{1,}:?(?:\s*\|\s*:?-{1,}:?)+\s*\|?\s*$/;

export function detectFrontmatterEndLine(doc: EditorState["doc"]): number {
  if (doc.lines < 2) return 0;
  if (doc.line(1).text.trim() !== "---") return 0;
  const maxScan = Math.min(doc.lines, 45);
  for (let l = 2; l <= maxScan; l++) {
    const t = doc.line(l).text.trim();
    if (t === "---" || t === "...") {
      return l;
    }
  }
  return 0;
}

export function splitGfmTableCells(line: string): string[] {
  let trimmed = line.trim();
  if (trimmed.startsWith("|")) trimmed = trimmed.slice(1);
  if (trimmed.endsWith("|") && !trimmed.endsWith("\\|")) {
    trimmed = trimmed.slice(0, -1);
  }

  const cells: string[] = [];
  let cur = "";
  let inCode = false;
  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i];
    if (ch === "\\" && i + 1 < trimmed.length) {
      if (trimmed[i + 1] === "|") {
        cur += "\\|";
      } else {
        cur += ch + trimmed[i + 1];
      }
      i++;
      continue;
    }
    if (ch === "`") {
      inCode = !inCode;
      cur += ch;
      continue;
    }
    if (ch === "|" && !inCode) {
      cells.push(cur.trim());
      cur = "";
    } else {
      cur += ch;
    }
  }
  cells.push(cur.trim());
  return cells;
}

function parseAlignments(delimCells: string[], colCount: number): CellAlign[] {
  const out: CellAlign[] = [];
  for (let c = 0; c < colCount; c++) {
    const raw = (delimCells[c] ?? "").trim();
    const left = raw.startsWith(":");
    const right = raw.endsWith(":");
    if (left && right) out.push("center");
    else if (right) out.push("right");
    else out.push("left");
  }
  return out;
}

export function parseGfmTableLines(lines: string[]): ParsedMarkdownTable | null {
  if (lines.length < 2) return null;
  if (!DELIMITER_ROW_RE.test(lines[1])) return null;

  const headers = splitGfmTableCells(lines[0]);
  const delimCells = splitGfmTableCells(lines[1]);
  const bodyRows = lines.slice(2).map(splitGfmTableCells);
  const colCount = Math.max(
    headers.length,
    delimCells.length,
    ...bodyRows.map((r) => r.length)
  );
  if (colCount === 0) return null;

  const normHeaders = Array.from({ length: colCount }, (_, i) => headers[i] ?? "");
  const alignments = parseAlignments(delimCells, colCount);
  const rows = bodyRows.map((row) =>
    Array.from({ length: colCount }, (_, i) => row[i] ?? "")
  );

  return { headers: normHeaders, alignments, rows };
}

const INLINE_CELL_TOKEN_RE =
  /(`[^`]+`|\[\[([^\]|#]+)(?:#[^\]|]+)?(?:\|([^\]]+))?\]\]|\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)|\*\*([^*]+)\*\*|__([^_]+)__|~~([^~]+)~~|==([^=]+)==|<u>([^<]+)<\/u>|\*([^*]+)\*|\\([\\`*_{}\[\]()#+\-.!|]))/gi;

/**
 * Safely render inline Markdown inside a table cell using pure DOM APIs (zero `innerHTML` XSS risk).
 */
function renderCellInlineDom(
  container: HTMLElement,
  rawCell: string,
  config: TablePreviewConfig
) {
  const segments = rawCell.split(/<br\s*\/?>/gi);
  segments.forEach((seg, segIdx) => {
    if (segIdx > 0) {
      container.appendChild(document.createElement("br"));
    }
    INLINE_CELL_TOKEN_RE.lastIndex = 0;
    let lastPos = 0;
    let m: RegExpExecArray | null;
    while ((m = INLINE_CELL_TOKEN_RE.exec(seg)) !== null) {
      if (m.index > lastPos) {
        container.appendChild(
          document.createTextNode(seg.slice(lastPos, m.index).replace(/\\\|/g, "|"))
        );
      }
      const full = m[0];
      if (full.startsWith("`")) {
        const code = document.createElement("code");
        code.className = "on-inline-code";
        code.textContent = full.slice(1, -1).replace(/\\\|/g, "|");
        container.appendChild(code);
      } else if (full.startsWith("[[")) {
        const target = (m[2] ?? "").trim();
        const alias = (m[3] ?? target).trim();
        const a = document.createElement("span");
        a.className = "on-wikilink";
        a.setAttribute("data-wikilink", target);
        a.textContent = alias;
        a.addEventListener("mousedown", (e) => {
          e.preventDefault();
          e.stopPropagation();
          config.onWikiLinkClick?.(target);
        });
        container.appendChild(a);
      } else if (m[4] !== undefined && m[5] !== undefined) {
        const label = m[4];
        const href = m[5];
        const a = document.createElement("span");
        a.className = "on-md-link";
        a.setAttribute("data-md-link", href);
        a.title = href;
        a.textContent = label;
        a.addEventListener("mousedown", (e) => {
          e.preventDefault();
          e.stopPropagation();
          config.onLinkClick?.(href);
        });
        container.appendChild(a);
      } else if (m[6] !== undefined || m[7] !== undefined) {
        const strong = document.createElement("strong");
        strong.className = "on-strong";
        strong.textContent = (m[6] ?? m[7] ?? "").replace(/\\\|/g, "|");
        container.appendChild(strong);
      } else if (m[8] !== undefined) {
        const del = document.createElement("del");
        del.className = "on-strikethrough";
        del.textContent = m[8].replace(/\\\|/g, "|");
        container.appendChild(del);
      } else if (m[9] !== undefined) {
        const mark = document.createElement("mark");
        mark.className = "on-highlight-mark";
        mark.textContent = m[9].replace(/\\\|/g, "|");
        container.appendChild(mark);
      } else if (m[10] !== undefined) {
        const u = document.createElement("u");
        u.className = "on-underline-mark";
        u.textContent = m[10].replace(/\\\|/g, "|");
        container.appendChild(u);
      } else if (m[11] !== undefined) {
        const em = document.createElement("em");
        em.className = "on-em";
        em.textContent = m[11].replace(/\\\|/g, "|");
        container.appendChild(em);
      } else if (m[12] !== undefined) {
        container.appendChild(document.createTextNode(m[12]));
      }
      lastPos = m.index + full.length;
    }
    if (lastPos < seg.length) {
      container.appendChild(
        document.createTextNode(seg.slice(lastPos).replace(/\\\|/g, "|"))
      );
    }
  });
}

function serializeAlignedTable(parsed: ParsedMarkdownTable): string {
  const alignRow = parsed.alignments.map((a) =>
    a === "center" ? ":---:" : a === "right" ? "---:" : "---"
  );
  const allRows = [parsed.headers, alignRow, ...parsed.rows];
  return allRows.map((cells) => `| ${cells.join(" | ")} |`).join("\n");
}

class TablePreviewWidget extends WidgetType {
  readonly rawSource: string;
  readonly parsed: ParsedMarkdownTable;
  readonly lineCount: number;
  readonly config: TablePreviewConfig;

  constructor(
    rawSource: string,
    parsed: ParsedMarkdownTable,
    lineCount: number,
    config: TablePreviewConfig
  ) {
    super();
    this.rawSource = rawSource;
    this.parsed = parsed;
    this.lineCount = lineCount;
    this.config = config;
  }

  eq(other: TablePreviewWidget) {
    return other.rawSource === this.rawSource;
  }

  private resolveBlockBounds(view: EditorView, wrapEl: HTMLElement): { startLine: number; endLine: number } | null {
    if (!wrapEl.isConnected) return null;
    try {
      const pos = view.posAtDOM(wrapEl);
      const startLine = view.state.doc.lineAt(pos).number;
      const endLine = Math.min(view.state.doc.lines, startLine + this.lineCount - 1);
      return { startLine, endLine };
    } catch {
      return null;
    }
  }

  toDOM(view: EditorView) {
    const wrap = document.createElement("div");
    wrap.className = "on-table-card";

    // Subtle top-right hover action bar (`+ 行`, `+ 列`, `源码编辑`)
    const bar = document.createElement("div");
    bar.className = "on-table-toolbar";

    const addRowBtn = document.createElement("button");
    addRowBtn.type = "button";
    addRowBtn.className = "on-table-tool-btn";
    addRowBtn.textContent = "+ 行";
    addRowBtn.title = "在表格末尾新增一行";
    addRowBtn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const bounds = this.resolveBlockBounds(view, wrap);
      if (!bounds) return;
      const nextParsed: ParsedMarkdownTable = {
        headers: this.parsed.headers,
        alignments: this.parsed.alignments,
        rows: [...this.parsed.rows, this.parsed.headers.map(() => "")],
      };
      const firstLine = view.state.doc.line(bounds.startLine);
      const lastLine = view.state.doc.line(bounds.endLine);
      const insert = serializeAlignedTable(nextParsed);
      const newCursorOffset = firstLine.from + insert.lastIndexOf("|", insert.length - 2) - (this.parsed.headers.length - 1) * 3;
      view.dispatch({
        changes: { from: firstLine.from, to: lastLine.to, insert },
        selection: {
          anchor: Math.max(firstLine.from, Math.min(firstLine.from + insert.length - 2, newCursorOffset)),
        },
      });
      view.focus();
    });
    bar.appendChild(addRowBtn);

    const addColBtn = document.createElement("button");
    addColBtn.type = "button";
    addColBtn.className = "on-table-tool-btn";
    addColBtn.textContent = "+ 列";
    addColBtn.title = "在表格右侧新增一列";
    addColBtn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const bounds = this.resolveBlockBounds(view, wrap);
      if (!bounds) return;
      const nextParsed: ParsedMarkdownTable = {
        headers: [...this.parsed.headers, `列 ${this.parsed.headers.length + 1}`],
        alignments: [...this.parsed.alignments, "left"],
        rows: this.parsed.rows.map((r) => [...r, ""]),
      };
      const firstLine = view.state.doc.line(bounds.startLine);
      const lastLine = view.state.doc.line(bounds.endLine);
      const insert = serializeAlignedTable(nextParsed);
      const firstNewline = insert.indexOf("\n");
      const cursor = firstLine.from + (firstNewline > 2 ? firstNewline - 2 : 2);
      view.dispatch({
        changes: { from: firstLine.from, to: lastLine.to, insert },
        selection: { anchor: cursor },
      });
      view.focus();
    });
    bar.appendChild(addColBtn);

    const editBtn = document.createElement("button");
    editBtn.type = "button";
    editBtn.className = "on-table-tool-btn";
    editBtn.textContent = "编辑";
    editBtn.title = "展开 Markdown 表格源码编辑";
    editBtn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const bounds = this.resolveBlockBounds(view, wrap);
      if (!bounds) return;
      const line = view.state.doc.line(bounds.startLine);
      view.dispatch({ selection: { anchor: Math.min(line.to, line.from + 2) } });
      view.focus();
    });
    bar.appendChild(editBtn);

    wrap.appendChild(bar);

    const scrollBox = document.createElement("div");
    scrollBox.className = "on-table-scroll";

    const table = document.createElement("table");
    table.className = "on-md-table";

    const jumpToTableCell = (lineOffset: number, colIdx: number) => {
      const bounds = this.resolveBlockBounds(view, wrap);
      if (!bounds) return;
      const targetLineNum = Math.min(bounds.endLine, bounds.startLine + lineOffset);
      const line = view.state.doc.line(targetLineNum);
      // Locate approximate pipe column offset so the cursor lands inside the clicked cell!
      let pipesSeen = 0;
      let targetOffset = line.text.startsWith("|") ? 1 : 0;
      const desiredPipe = line.text.trimStart().startsWith("|") ? colIdx + 1 : colIdx;
      for (let i = 0; i < line.text.length; i++) {
        if (line.text[i] === "|" && (i === 0 || line.text[i - 1] !== "\\")) {
          pipesSeen++;
          if (pipesSeen === desiredPipe) {
            targetOffset = Math.min(line.text.length, i + 2);
            break;
          }
        }
      }
      view.dispatch({
        selection: { anchor: Math.min(line.to, line.from + targetOffset) },
      });
      view.focus();
    };

    const thead = document.createElement("thead");
    const headTr = document.createElement("tr");
    this.parsed.headers.forEach((hText, colIdx) => {
      const th = document.createElement("th");
      th.style.textAlign = this.parsed.alignments[colIdx] ?? "left";
      renderCellInlineDom(th, hText, this.config);
      th.addEventListener("mousedown", (e) => {
        if ((e.target as HTMLElement | null)?.closest?.("[data-md-link],[data-wikilink]")) {
          return;
        }
        e.preventDefault();
        jumpToTableCell(0, colIdx);
      });
      headTr.appendChild(th);
    });
    thead.appendChild(headTr);
    table.appendChild(thead);

    const tbody = document.createElement("tbody");
    this.parsed.rows.forEach((row, rowIdx) => {
      const tr = document.createElement("tr");
      row.forEach((cellText, colIdx) => {
        const td = document.createElement("td");
        td.style.textAlign = this.parsed.alignments[colIdx] ?? "left";
        renderCellInlineDom(td, cellText, this.config);
        td.addEventListener("mousedown", (e) => {
          if ((e.target as HTMLElement | null)?.closest?.("[data-md-link],[data-wikilink]")) {
            return;
          }
          e.preventDefault();
          jumpToTableCell(rowIdx + 2, colIdx);
        });
        tr.appendChild(td);
      });
      tbody.appendChild(tr);
    });
    table.appendChild(tbody);

    scrollBox.appendChild(table);
    wrap.appendChild(scrollBox);
    return wrap;
  }

  ignoreEvent(event: Event) {
    return event.type === "mousedown";
  }
}

function selectionTouchesRange(state: EditorState, from: number, to: number): boolean {
  for (const r of state.selection.ranges) {
    if (r.from <= to && r.to >= from) {
      return true;
    }
  }
  return false;
}

function buildTableDecorations(
  state: EditorState,
  config: TablePreviewConfig
): DecorationSet {
  const ranges: Range<Decoration>[] = [];
  const fmEndLine = detectFrontmatterEndLine(state.doc);

  syntaxTree(state).iterate({
    enter(node) {
      if (node.name !== "Table") return;
      const firstLine = state.doc.lineAt(node.from);
      if (firstLine.number <= fmEndLine) return false;
      const lastLine = state.doc.lineAt(Math.max(node.from, node.to - 1));
      if (lastLine.number <= firstLine.number) return false;

      if (selectionTouchesRange(state, firstLine.from, lastLine.to)) {
        for (let l = firstLine.number; l <= lastLine.number; l++) {
          const lineObj = state.doc.line(l);
          let cls = "on-table-source-line";
          if (l === firstLine.number) cls += " on-table-source-first on-table-source-header";
          if (l === firstLine.number + 1) cls += " on-table-source-delim";
          if (l === lastLine.number) cls += " on-table-source-last";
          ranges.push(Decoration.line({ class: cls }).range(lineObj.from));
        }
        return false;
      }

      const rawLines: string[] = [];
      for (let l = firstLine.number; l <= lastLine.number; l++) {
        rawLines.push(state.doc.line(l).text);
      }
      const parsed = parseGfmTableLines(rawLines);
      if (!parsed) return false;

      const rawSource = rawLines.join("\n");
      ranges.push(
        Decoration.replace({
          widget: new TablePreviewWidget(
            rawSource,
            parsed,
            lastLine.number - firstLine.number + 1,
            config
          ),
          block: true,
        }).range(firstLine.from, lastLine.to)
      );
      return false;
    },
  });

  return Decoration.set(ranges, true);
}

const tablePreviewStyles = EditorView.baseTheme({
  ".on-table-card": {
    position: "relative",
    margin: "10px 0",
    borderRadius: "8px",
    border: "1px solid var(--border-subtle, rgba(127, 127, 140, 0.25))",
    backgroundColor: "var(--bg-canvas)",
    overflow: "hidden",
  },
  ".on-table-toolbar": {
    position: "absolute",
    top: "6px",
    right: "6px",
    zIndex: "4",
    display: "inline-flex",
    alignItems: "center",
    gap: "2px",
    padding: "2px 4px",
    borderRadius: "999px",
    backgroundColor: "rgba(22, 23, 28, 0.8)",
    backdropFilter: "blur(10px)",
    WebkitBackdropFilter: "blur(10px)",
    border: "1px solid rgba(255, 255, 255, 0.14)",
    opacity: "0",
    pointerEvents: "none",
    transition: "opacity 130ms ease",
    userSelect: "none",
  },
  ".on-table-card:hover .on-table-toolbar": {
    opacity: "1",
    pointerEvents: "auto",
  },
  ".on-table-tool-btn": {
    fontFamily: "var(--font-sans, sans-serif)",
    fontSize: "10.5px",
    color: "rgba(255, 255, 255, 0.9)",
    background: "transparent",
    border: "none",
    borderRadius: "999px",
    padding: "2px 7px",
    cursor: "pointer",
  },
  ".on-table-tool-btn:hover": {
    color: "#ffffff",
    backgroundColor: "rgba(255, 255, 255, 0.18)",
  },
  ".on-table-scroll": {
    width: "100%",
    overflowX: "auto",
  },
  ".on-md-table": {
    width: "100%",
    borderCollapse: "collapse",
    fontSize: "0.92em",
    lineHeight: "1.55",
  },
  ".on-md-table th": {
    backgroundColor: "var(--bg-sidebar, rgba(127, 127, 140, 0.08))",
    fontWeight: "600",
    padding: "7px 12px",
    borderBottom: "1px solid var(--border-subtle, rgba(127, 127, 140, 0.28))",
    borderRight: "1px solid color-mix(in srgb, var(--border-subtle) 65%, transparent)",
    cursor: "text",
  },
  ".on-md-table th:last-child, .on-md-table td:last-child": {
    borderRight: "none",
  },
  ".on-md-table td": {
    padding: "6px 12px",
    borderBottom: "1px solid color-mix(in srgb, var(--border-subtle) 60%, transparent)",
    borderRight: "1px solid color-mix(in srgb, var(--border-subtle) 55%, transparent)",
    cursor: "text",
  },
  ".on-md-table tbody tr:last-child td": {
    borderBottom: "none",
  },
  ".on-md-table tbody tr:nth-child(even) td": {
    backgroundColor: "color-mix(in srgb, var(--bg-sidebar) 45%, transparent)",
  },
  ".on-md-table tbody tr:hover td": {
    backgroundColor: "color-mix(in srgb, var(--bg-hover) 55%, transparent)",
  },
  ".cm-line.on-table-source-line": {
    fontFamily: "var(--font-mono, ui-monospace, SFMono-Regular, Menlo, monospace)",
    fontSize: "0.875em",
    backgroundColor: "var(--code-bg, rgba(127, 127, 140, 0.07))",
    borderLeft: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    borderRight: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    paddingLeft: "10px",
    paddingRight: "10px",
  },
  ".cm-line.on-table-source-first": {
    borderTop: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    borderTopLeftRadius: "8px",
    borderTopRightRadius: "8px",
    paddingTop: "4px",
    marginTop: "6px",
  },
  ".cm-line.on-table-source-header": {
    fontWeight: "600",
  },
  ".cm-line.on-table-source-delim": {
    color: "var(--fg-muted)",
  },
  ".cm-line.on-table-source-last": {
    borderBottom: "1px solid var(--code-border, rgba(127, 127, 140, 0.22))",
    borderBottomLeftRadius: "8px",
    borderBottomRightRadius: "8px",
    paddingBottom: "4px",
    marginBottom: "6px",
  },
});

export function tablePreviewExtension(config: TablePreviewConfig = {}): Extension {
  const field = StateField.define<DecorationSet>({
    create(state) {
      return buildTableDecorations(state, config);
    },
    update(prev, tr) {
      if (
        !tr.docChanged &&
        !tr.selection &&
        syntaxTree(tr.state) === syntaxTree(tr.startState)
      ) {
        return prev;
      }
      return buildTableDecorations(tr.state, config);
    },
    provide: (f) => EditorView.decorations.from(f),
  });

  return [tablePreviewStyles, field];
}
