import { syntaxTree } from "@codemirror/language";
import { type Extension, Prec } from "@codemirror/state";
import { EditorView, keymap, ViewPlugin, type ViewUpdate } from "@codemirror/view";

export interface AutocompleteNoteItem {
  path: string;
  title: string;
}

export interface AutocompleteTagItem {
  name: string;
  noteCount: number;
}

export interface MarkdownAutocompleteConfig {
  getNotes?: () => AutocompleteNoteItem[];
  getTags?: () => AutocompleteTagItem[];
  getNoteHeadings?: (noteTarget: string) => Promise<string[]> | string[];
}

export type AutocompleteTrigger =
  | {
      kind: "wikilink";
      /** Offset within line right after `[[` */
      replaceFromOffset: number;
      replaceToOffset: number;
      query: string;
    }
  | {
      kind: "wiki_heading";
      noteTarget: string;
      /** Offset within line right after `#` */
      replaceFromOffset: number;
      replaceToOffset: number;
      query: string;
    }
  | {
      kind: "tag";
      /** Offset within line right after `#` */
      replaceFromOffset: number;
      replaceToOffset: number;
      query: string;
    };

interface CompletionOption {
  label: string;
  detail: string;
  badge?: string;
  insertText: string;
  kind: "wikilink" | "wiki_heading" | "tag";
  consumeClosingBrackets?: boolean;
}

export function noteStemFromPath(relPath: string): string {
  const file = relPath.split("/").pop() ?? relPath;
  return file.replace(/\.md$/i, "");
}

function noteFolderFromPath(relPath: string): string {
  const idx = relPath.lastIndexOf("/");
  return idx > 0 ? relPath.slice(0, idx) : "";
}

/**
 * Pure line-level detector for `[[Note`, `[[Note#Heading`, and `#tag` autocomplete triggers.
 */
export function detectMarkdownAutocompleteTrigger(
  lineText: string,
  cursorOffset: number
): AutocompleteTrigger | null {
  if (cursorOffset < 1 || cursorOffset > lineText.length) return null;
  const before = lineText.slice(0, cursorOffset);

  // 1. Check `[[...` unclosed before cursor on the current line
  const lastOpenWiki = before.lastIndexOf("[[");
  if (lastOpenWiki >= 0) {
    // Ignore escaped `\[[`
    if (lastOpenWiki === 0 || before[lastOpenWiki - 1] !== "\\") {
      const inside = before.slice(lastOpenWiki + 2);
      if (!inside.includes("]]") && !inside.includes("|") && !inside.includes("\n")) {
        const hashIdx = inside.indexOf("#");
        if (hashIdx >= 0) {
          const noteTarget = inside.slice(0, hashIdx).trim();
          const headingQuery = inside.slice(hashIdx + 1);
          if (noteTarget.length > 0) {
            return {
              kind: "wiki_heading",
              noteTarget,
              replaceFromOffset: lastOpenWiki + 2 + hashIdx + 1,
              replaceToOffset: cursorOffset,
              query: headingQuery,
            };
          }
        } else {
          return {
            kind: "wikilink",
            replaceFromOffset: lastOpenWiki + 2,
            replaceToOffset: cursorOffset,
            query: inside,
          };
        }
      }
    }
  }

  // 2. Check inline `#tag` trigger (start of line or preceded by whitespace, NOT ATX heading `# `)
  const tagMatch = /(?:^|\s)#([A-Za-z0-9_\-\u4e00-\u9fff/]*)$/.exec(before);
  if (tagMatch) {
    const query = tagMatch[1];
    const hashPos = cursorOffset - query.length - 1;
    // Do NOT trigger on bare `#` at column 0 until at least 1 tag character is typed,
    // so typing `# Title` for an H1 heading is never interrupted!
    if (hashPos === 0 && query.length === 0) {
      return null;
    }
    return {
      kind: "tag",
      replaceFromOffset: hashPos + 1,
      replaceToOffset: cursorOffset,
      query,
    };
  }

  return null;
}

export function rankNoteCompletions(
  notes: AutocompleteNoteItem[],
  rawQuery: string,
  limit = 10
): AutocompleteNoteItem[] {
  const q = rawQuery.trim().toLowerCase();
  const scored: Array<{ item: AutocompleteNoteItem; score: number }> = [];

  for (const item of notes) {
    const stem = noteStemFromPath(item.path);
    const stemLower = stem.toLowerCase();
    const titleLower = (item.title || "").toLowerCase();
    const pathLower = item.path.toLowerCase();

    if (!q) {
      scored.push({ item, score: 10 });
      continue;
    }

    let score = -1;
    if (stemLower === q) score = 1000;
    else if (stemLower.startsWith(q)) score = 700 - Math.min(80, stemLower.length);
    else if (titleLower.startsWith(q)) score = 550;
    else if (stemLower.includes(q)) score = 420;
    else if (titleLower.includes(q)) score = 320;
    else if (pathLower.includes(q)) score = 220;

    if (score > 0) {
      scored.push({ item, score });
    }
  }

  scored.sort((a, b) => b.score - a.score);
  return scored.slice(0, limit).map((s) => s.item);
}

export function rankTagCompletions(
  tags: AutocompleteTagItem[],
  rawQuery: string,
  limit = 10
): AutocompleteTagItem[] {
  const q = rawQuery.trim().toLowerCase();
  return tags
    .filter((t) => !q || t.name.toLowerCase().includes(q))
    .sort((a, b) => {
      const aPre = q && a.name.toLowerCase().startsWith(q) ? 1 : 0;
      const bPre = q && b.name.toLowerCase().startsWith(q) ? 1 : 0;
      if (aPre !== bPre) return bPre - aPre;
      return b.noteCount - a.noteCount;
    })
    .slice(0, limit);
}

function isInsideCodeContext(view: EditorView, pos: number): boolean {
  let inside = false;
  syntaxTree(view.state).iterate({
    from: pos,
    to: pos,
    enter(node) {
      if (
        node.name === "FencedCode" ||
        node.name === "CodeText" ||
        node.name === "InlineCode"
      ) {
        inside = true;
        return false;
      }
    },
  });
  return inside;
}

class AutocompleteController {
  view: EditorView;
  config: MarkdownAutocompleteConfig;
  menuEl: HTMLDivElement | null = null;
  options: CompletionOption[] = [];
  selectedIndex = 0;
  activeRange: { from: number; to: number } | null = null;
  headingReqSeq = 0;
  dismissedAtPos: number | null = null;

  constructor(view: EditorView, config: MarkdownAutocompleteConfig) {
    this.view = view;
    this.config = config;
  }

  isOpen(): boolean {
    return this.options.length > 0 && this.activeRange !== null;
  }

  close() {
    this.options = [];
    this.selectedIndex = 0;
    this.activeRange = null;
    if (this.menuEl) {
      this.menuEl.style.display = "none";
      this.menuEl.replaceChildren();
    }
  }

  destroy() {
    this.close();
    if (this.menuEl && this.menuEl.parentElement) {
      this.menuEl.parentElement.removeChild(this.menuEl);
    }
    this.menuEl = null;
  }

  moveSelection(delta: number): boolean {
    if (!this.isOpen()) return false;
    const len = this.options.length;
    this.selectedIndex = (this.selectedIndex + delta + len) % len;
    this.renderMenu();
    return true;
  }

  acceptSelection(index = this.selectedIndex): boolean {
    if (!this.isOpen() || !this.activeRange) return false;
    const opt = this.options[index];
    if (!opt) return false;

    let { from, to } = this.activeRange;
    if (opt.consumeClosingBrackets) {
      const after = this.view.state.doc.sliceString(to, Math.min(this.view.state.doc.length, to + 2));
      if (after === "]]") {
        to += 2;
      } else if (after.startsWith("]")) {
        to += 1;
      }
    }

    const insert = opt.insertText;
    this.close();
    this.view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: from + insert.length },
    });
    this.view.focus();
    return true;
  }

  update(update: ViewUpdate) {
    if (!update.docChanged && !update.selectionSet) return;
    if (!this.view.hasFocus) {
      this.close();
      return;
    }

    const sel = update.state.selection.main;
    if (!sel.empty) {
      this.close();
      return;
    }

    if (this.dismissedAtPos !== null) {
      if (sel.head === this.dismissedAtPos && !update.docChanged) {
        return;
      }
      this.dismissedAtPos = null;
    }

    if (isInsideCodeContext(this.view, sel.head)) {
      this.close();
      return;
    }

    const line = update.state.doc.lineAt(sel.head);
    const trigger = detectMarkdownAutocompleteTrigger(line.text, sel.head - line.from);
    if (!trigger) {
      this.close();
      return;
    }

    const absFrom = line.from + trigger.replaceFromOffset;
    const absTo = line.from + trigger.replaceToOffset;

    if (trigger.kind === "wikilink") {
      const notes = this.config.getNotes?.() ?? [];
      const ranked = rankNoteCompletions(notes, trigger.query, 9);
      const opts: CompletionOption[] = ranked.map((n) => {
        const stem = noteStemFromPath(n.path);
        const folder = noteFolderFromPath(n.path);
        const distinctTitle =
          n.title && n.title.trim().toLowerCase() !== stem.toLowerCase() ? n.title : "";
        return {
          label: stem,
          detail: distinctTitle,
          badge: folder || undefined,
          insertText: `${stem}]]`,
          kind: "wikilink",
          consumeClosingBrackets: true,
        };
      });
      this.applyOptions(opts, { from: absFrom, to: absTo });
    } else if (trigger.kind === "tag") {
      const tags = this.config.getTags?.() ?? [];
      const ranked = rankTagCompletions(tags, trigger.query, 8);
      const opts: CompletionOption[] = ranked.map((t) => ({
        label: `#${t.name}`,
        detail: `${t.noteCount} 篇`,
        insertText: `${t.name} `,
        kind: "tag",
      }));
      this.applyOptions(opts, { from: absFrom, to: absTo });
    } else if (trigger.kind === "wiki_heading") {
      const seq = ++this.headingReqSeq;
      const rawRes = this.config.getNoteHeadings?.(trigger.noteTarget);
      if (!rawRes) {
        this.close();
        return;
      }
      void Promise.resolve(rawRes).then((headings) => {
        if (seq !== this.headingReqSeq) return;
        const q = trigger.query.trim().toLowerCase();
        const filtered = headings
          .filter((h) => !q || h.toLowerCase().includes(q))
          .slice(0, 9);
        const opts: CompletionOption[] = filtered.map((h) => ({
          label: `# ${h}`,
          detail: trigger.noteTarget,
          insertText: `${h}]]`,
          kind: "wiki_heading",
          consumeClosingBrackets: true,
        }));
        this.applyOptions(opts, { from: absFrom, to: absTo });
      });
    }
  }

  private applyOptions(opts: CompletionOption[], range: { from: number; to: number }) {
    if (opts.length === 0) {
      this.close();
      return;
    }
    this.options = opts;
    this.activeRange = range;
    this.selectedIndex = Math.min(this.selectedIndex, opts.length - 1);
    this.renderMenu();
  }

  private ensureMenuDOM(): HTMLDivElement {
    if (!this.menuEl) {
      const el = document.createElement("div");
      el.className = "on-autocomplete-popover no-print";
      document.body.appendChild(el);
      this.menuEl = el;
    }
    return this.menuEl;
  }

  private renderMenu() {
    if (!this.activeRange || this.options.length === 0) return;
    const coords = this.view.coordsAtPos(this.activeRange.from);
    if (!coords) {
      this.close();
      return;
    }

    const menu = this.ensureMenuDOM();
    menu.replaceChildren();

    this.options.forEach((opt, idx) => {
      const row = document.createElement("button");
      row.type = "button";
      row.className =
        idx === this.selectedIndex
          ? "on-ac-item on-ac-item-active"
          : "on-ac-item";

      const left = document.createElement("span");
      left.className = "on-ac-label";
      left.textContent = opt.label;
      row.appendChild(left);

      if (opt.detail || opt.badge) {
        const right = document.createElement("span");
        right.className = "on-ac-meta";
        right.textContent = [opt.badge, opt.detail].filter(Boolean).join(" · ");
        row.appendChild(right);
      }

      row.addEventListener("mousedown", (e) => {
        e.preventDefault();
        e.stopPropagation();
        this.acceptSelection(idx);
      });

      menu.appendChild(row);
    });

    menu.style.display = "flex";
    const maxLeft = Math.max(12, window.innerWidth - 316);
    const leftPx = Math.min(Math.max(12, coords.left), maxLeft);
    const spaceBelow = window.innerHeight - coords.bottom;
    if (spaceBelow < 220 && coords.top > 230) {
      menu.style.top = "";
      menu.style.bottom = `${window.innerHeight - coords.top + 6}px`;
    } else {
      menu.style.bottom = "";
      menu.style.top = `${coords.bottom + 6}px`;
    }
    menu.style.left = `${leftPx}px`;
  }
}

const autocompleteStyles = EditorView.baseTheme({
  ".on-autocomplete-popover": {
    position: "fixed",
    zIndex: "80",
    display: "none",
    flexDirection: "column",
    width: "296px",
    maxHeight: "240px",
    overflowY: "auto",
    padding: "4px",
    borderRadius: "10px",
    backgroundColor: "color-mix(in srgb, var(--bg-canvas, #ffffff) 94%, transparent)",
    backdropFilter: "blur(14px)",
    WebkitBackdropFilter: "blur(14px)",
    border: "1px solid var(--border-subtle, rgba(127, 127, 140, 0.28))",
    boxShadow: "0 12px 32px rgba(0, 0, 0, 0.16)",
    fontFamily: "var(--font-sans, sans-serif)",
  },
  ".on-ac-item": {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "8px",
    width: "100%",
    padding: "6px 9px",
    border: "none",
    borderRadius: "6px",
    background: "transparent",
    color: "var(--fg-primary, #0f172a)",
    fontSize: "12.5px",
    textAlign: "left",
    cursor: "pointer",
  },
  ".on-ac-item:hover, .on-ac-item-active": {
    backgroundColor: "color-mix(in srgb, var(--accent, #2563eb) 14%, var(--bg-hover, rgba(127,127,140,0.1)))",
    color: "var(--accent, #2563eb)",
  },
  ".on-ac-label": {
    fontWeight: "500",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  ".on-ac-meta": {
    flexShrink: "0",
    maxWidth: "125px",
    fontSize: "11px",
    color: "var(--fg-muted, #64748b)",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
});

export function markdownAutocompleteExtension(
  config: MarkdownAutocompleteConfig = {}
): Extension {
  let activeCtrl: AutocompleteController | null = null;

  const plugin = ViewPlugin.fromClass(
    class {
      ctrl: AutocompleteController;
      constructor(view: EditorView) {
        this.ctrl = new AutocompleteController(view, config);
        activeCtrl = this.ctrl;
      }
      update(u: ViewUpdate) {
        activeCtrl = this.ctrl;
        this.ctrl.update(u);
      }
      destroy() {
        if (activeCtrl === this.ctrl) activeCtrl = null;
        this.ctrl.destroy();
      }
    }
  );

  const completionKeymap = Prec.highest(
    keymap.of([
      {
        key: "ArrowDown",
        run: () => (activeCtrl?.isOpen() ? activeCtrl.moveSelection(1) : false),
      },
      {
        key: "ArrowUp",
        run: () => (activeCtrl?.isOpen() ? activeCtrl.moveSelection(-1) : false),
      },
      {
        key: "Enter",
        run: () => (activeCtrl?.isOpen() ? activeCtrl.acceptSelection() : false),
      },
      {
        key: "Tab",
        run: () => (activeCtrl?.isOpen() ? activeCtrl.acceptSelection() : false),
      },
      {
        key: "Escape",
        run: (view) => {
          if (!activeCtrl?.isOpen()) return false;
          activeCtrl.dismissedAtPos = view.state.selection.main.head;
          activeCtrl.close();
          return true;
        },
      },
    ])
  );

  const blurCloser = EditorView.domEventHandlers({
    blur() {
      activeCtrl?.close();
      return false;
    },
  });

  return [autocompleteStyles, completionKeymap, plugin, blurCloser];
}
