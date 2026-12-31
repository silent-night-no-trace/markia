import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap, placeholder } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import {
  type AutocompleteNoteItem,
  type AutocompleteTagItem,
  detectMarkdownAutocompleteTrigger,
  type MarkdownAutocompleteConfig,
  markdownAutocompleteExtension,
  rankNoteCompletions,
  rankTagCompletions,
} from "./autocomplete.ts";
import {
  type EditorFormattingCommandId,
  executeFormattingCommand,
  insertImagePath,
} from "./commands.ts";
import {
  clearEditorFind,
  type FindMatchSummary,
  findReplaceExtension,
  replaceAllFindMatches,
  replaceCurrentFindMatch,
  setEditorFindQuery,
  stepEditorFindMatch,
} from "./find-replace";
import { curatedCodeLanguages } from "./languages";
import {
  type ImageActionRequest,
  type ImagePatchPayload,
  type ImageToolbarActionType,
  livePreviewExtension,
} from "./live-preview";
import {
  formatMarkdownContent,
  type MarkdownFormatOptions,
  type MarkdownFormatResult,
  repairEditorMarkdown,
} from "./markdown-formatter";
import {
  extractImagesFromLine,
  filterNonOverlappingReplaces,
  formatAttachmentMarkdown,
  type ImageSyntaxKind,
  type ParsedImageSpan,
  serializeImageMarkup,
} from "./markdown-utils";
import {
  focusModeExtension,
  sourceModeExtension,
  typewriterModeExtension,
} from "./modes";
import { createSaveScheduler } from "./save-scheduler";

export interface EditorModeState {
  sourceMode?: boolean;
  focusMode?: boolean;
  typewriterMode?: boolean;
}

export interface MarkdownEditorOptions {
  parent: HTMLElement;
  initialPath?: string;
  initialDoc: string;
  debounceMs?: number;
  initialModes?: EditorModeState;
  onSave?: (path: string, content: string) => void | Promise<void>;
  onWikiLinkClick?: (target: string) => void;
  onLinkClick?: (href: string) => void;
  /**
   * Optional handler for pasted or dragged-and-dropped binary attachments (images, PDFs).
   * Receives both the `File` and the `activeNotePath` so the backend can store assets
   * in sibling `./<note_stem>.assets/` or configured directories.
   */
  onUploadAttachment?: (file: File, activeNotePath: string) => Promise<string | null>;
  resolveImageSrc?: (rawSrc: string, currentNotePath: string) => string | null;
  onImageAction?: (request: ImageActionRequest) => void;
  onRequestFind?: (withReplace: boolean) => void;
  onToggleSourceModeShortcut?: () => void;
  onRequestFormatMarkdown?: () => void;
  autocomplete?: MarkdownAutocompleteConfig;
}

export interface MarkdownEditorHandle {
  view: EditorView;
  openDocument: (path: string, nextDoc: string) => Promise<void>;
  applyExternalUpdate: (path: string, nextDoc: string) => boolean;
  flush: () => Promise<void>;
  discardPending: () => void;
  reparent: (nextParent: HTMLElement) => void;
  isDirty: () => boolean;
  getCurrentPath: () => string;
  getDoc: () => string;
  scrollToLine: (lineNumber: number) => void;
  insertSnippet: (prefix: string, suffix?: string) => void;
  insertImageLink: (pathStr: string, altText?: string) => void;
  runFormattingCommand: (cmd: EditorFormattingCommandId) => boolean;
  formatMarkdown: (forceFullDocument?: boolean) => MarkdownFormatResult;
  setModes: (modes: EditorModeState) => void;
  setFindQuery: (query: string, caseSensitive?: boolean) => FindMatchSummary;
  findNext: () => FindMatchSummary;
  findPrev: () => FindMatchSummary;
  replaceCurrent: (replacement: string) => FindMatchSummary;
  replaceAll: (replacement: string) => number;
  clearFind: () => void;
  focus: () => void;
  destroy: () => void;
}

const markiaHighlightStyle = HighlightStyle.define([
  { tag: tags.heading, fontWeight: "700", color: "var(--fg-primary)" },
  { tag: tags.strong, fontWeight: "700" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through", color: "var(--fg-muted)" },
  {
    tag: [
      tags.keyword,
      tags.controlKeyword,
      tags.definitionKeyword,
      tags.moduleKeyword,
      tags.operatorKeyword,
      tags.modifier,
      tags.self,
    ],
    color: "var(--syn-keyword, #9333ea)",
  },
  {
    tag: [tags.tagName],
    color: "var(--syn-tag, #be123c)",
  },
  {
    tag: [tags.attributeName, tags.propertyName, tags.definition(tags.propertyName)],
    color: "var(--syn-attr, #0369a1)",
  },
  {
    tag: [
      tags.string,
      tags.attributeValue,
      tags.special(tags.string),
      tags.regexp,
      tags.escape,
    ],
    color: "var(--syn-string, #15803d)",
  },
  {
    tag: [tags.number, tags.bool, tags.null, tags.atom, tags.unit],
    color: "var(--syn-number, #b45309)",
  },
  {
    tag: [
      tags.function(tags.variableName),
      tags.function(tags.propertyName),
      tags.definition(tags.function(tags.variableName)),
      tags.labelName,
    ],
    color: "var(--syn-fn, #1d4ed8)",
  },
  {
    tag: [
      tags.typeName,
      tags.className,
      tags.namespace,
      tags.macroName,
      tags.definition(tags.typeName),
    ],
    color: "var(--syn-type, #0e7490)",
  },
  {
    tag: [tags.annotation, tags.processingInstruction, tags.documentMeta],
    color: "var(--syn-meta, #7c3aed)",
  },
  {
    tag: [tags.operator, tags.compareOperator, tags.angleBracket],
    color: "var(--syn-operator, #52525b)",
  },
  { tag: [tags.comment, tags.meta], color: "var(--fg-muted)", fontStyle: "italic" },
  { tag: [tags.link, tags.url], color: "var(--accent)" },
]);

const markiaTheme = EditorView.theme({
  "&": {
    height: "100%",
    fontSize: "var(--editor-font-size, 15px)",
    backgroundColor: "transparent",
    color: "var(--fg-primary)",
  },
  ".cm-scroller": {
    overflow: "auto",
    fontFamily: "var(--font-editor, var(--font-sans))",
    fontVariantNumeric: "lining-nums",
    fontFeatureSettings: '"onum" 0, "zero" 0',
    lineHeight: "var(--editor-line-height, 1.75)",
    padding: "24px clamp(16px, 5vw, 40px) calc(80px + var(--kb-offset, 0px))",
  },
  ".cm-content": {
    maxWidth: "var(--editor-max-width, 740px)",
    margin: "0 auto",
    caretColor: "var(--accent)",
  },
  ".cm-selectionBackground, ::selection": {
    backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent) !important",
  },
  "&.cm-focused": {
    outline: "none",
  },
});

export function createMarkdownEditor(
  options: MarkdownEditorOptions
): MarkdownEditorHandle {
  const scheduler = createSaveScheduler({
    debounceMs: options.debounceMs ?? 350,
    onSave: options.onSave,
  });
  scheduler.setPath(options.initialPath ?? "");
  let suppressChange = false;

  const livePreviewCompartment = new Compartment();
  const focusModeCompartment = new Compartment();
  const typewriterModeCompartment = new Compartment();

  let currentModes: Required<EditorModeState> = {
    sourceMode: options.initialModes?.sourceMode ?? false,
    focusMode: options.initialModes?.focusMode ?? false,
    typewriterMode: options.initialModes?.typewriterMode ?? false,
  };

  function makeLivePreviewExt() {
    return currentModes.sourceMode
      ? sourceModeExtension
      : livePreviewExtension({
          onWikiLinkClick: options.onWikiLinkClick,
          onLinkClick: options.onLinkClick,
          resolveImageSrc: options.resolveImageSrc,
          getCurrentPath: () => scheduler.getPath(),
          onImageAction: options.onImageAction,
        });
  }

  async function handleAttachmentFiles(
    viewInstance: EditorView,
    files: File[],
    insertPos?: number
  ) {
    const activePath = scheduler.getPath();
    if (!options.onUploadAttachment || files.length === 0 || !activePath) return;
    const snippets: string[] = [];

    for (const file of files) {
      const relPath = await options.onUploadAttachment(file, activePath);
      if (relPath) {
        snippets.push(formatAttachmentMarkdown(file, relPath));
      }
    }

    if (snippets.length === 0 || scheduler.getPath() !== activePath) return;
    const text = snippets.join("\n");
    const pos =
      insertPos !== undefined
        ? Math.min(insertPos, viewInstance.state.doc.length)
        : viewInstance.state.selection.main.head;
    viewInstance.dispatch({
      changes: { from: pos, to: pos, insert: text },
      selection: { anchor: pos + text.length },
    });
    viewInstance.focus();
  }

  const updateListener = EditorView.updateListener.of((update) => {
    if (!update.docChanged || suppressChange) {
      return;
    }
    scheduler.markDirtyAndSchedule(() => update.view.state.doc.toString());
  });

  const lifecycleHandlers = EditorView.domEventHandlers({
    blur(_event, viewInstance) {
      scheduler.flushSync(() => viewInstance.state.doc.toString());
      return false;
    },
    paste(event, viewInstance) {
      if (!options.onUploadAttachment || !event.clipboardData) return false;
      const files: File[] = [];
      for (const item of Array.from(event.clipboardData.items)) {
        if (item.kind === "file") {
          const f = item.getAsFile();
          if (f && !f.name.toLowerCase().endsWith(".md")) {
            files.push(f);
          }
        }
      }
      if (files.length === 0) return false;
      event.preventDefault();
      void handleAttachmentFiles(viewInstance, files);
      return true;
    },
    drop(event, viewInstance) {
      if (!options.onUploadAttachment || !event.dataTransfer) return false;
      const files = Array.from(event.dataTransfer.files).filter(
        (f) => !f.name.toLowerCase().endsWith(".md")
      );
      if (files.length === 0) return false;
      event.preventDefault();
      const coordsPos = viewInstance.posAtCoords({
        x: event.clientX,
        y: event.clientY,
      });
      void handleAttachmentFiles(viewInstance, files, coordsPos ?? undefined);
      return true;
    },
  });

  function buildState(doc: string): EditorState {
    return EditorState.create({
      doc,
      extensions: [
        history(),
        keymap.of([
          {
            key: "Mod-s",
            run(viewInstance) {
              scheduler.flushSync(() => viewInstance.state.doc.toString());
              return true;
            },
          },
          {
            key: "Mod-b",
            run: (v) => executeFormattingCommand(v, "fmt.bold"),
          },
          {
            key: "Mod-i",
            run: (v) => executeFormattingCommand(v, "fmt.italic"),
          },
          {
            key: "Mod-u",
            run: (v) => executeFormattingCommand(v, "fmt.underline"),
          },
          {
            key: "Mod-k",
            run: (v) => executeFormattingCommand(v, "fmt.hyperlink"),
          },
          {
            key: "Mod-Shift-`",
            run: (v) => executeFormattingCommand(v, "fmt.inline_code"),
          },
          {
            key: "Mod-Shift-x",
            run: (v) => executeFormattingCommand(v, "fmt.strikethrough"),
          },
          {
            key: "Mod-Shift-h",
            run: (v) => executeFormattingCommand(v, "fmt.highlight"),
          },
          {
            key: "Mod-Alt-l",
            run: (v) => executeFormattingCommand(v, "fmt.wikilink"),
          },
          {
            key: "Mod-\\",
            run: (v) => executeFormattingCommand(v, "fmt.clear"),
          },
          {
            key: "Mod-1",
            run: (v) => executeFormattingCommand(v, "para.h1"),
          },
          {
            key: "Mod-2",
            run: (v) => executeFormattingCommand(v, "para.h2"),
          },
          {
            key: "Mod-3",
            run: (v) => executeFormattingCommand(v, "para.h3"),
          },
          {
            key: "Mod-4",
            run: (v) => executeFormattingCommand(v, "para.h4"),
          },
          {
            key: "Mod-5",
            run: (v) => executeFormattingCommand(v, "para.h5"),
          },
          {
            key: "Mod-6",
            run: (v) => executeFormattingCommand(v, "para.h6"),
          },
          {
            key: "Mod-0",
            run: (v) => executeFormattingCommand(v, "para.paragraph"),
          },
          {
            key: "Mod-=",
            run: (v) => executeFormattingCommand(v, "para.promote"),
          },
          {
            key: "Mod--",
            run: (v) => executeFormattingCommand(v, "para.demote"),
          },
          {
            key: "Mod-Alt-t",
            run: (v) => executeFormattingCommand(v, "para.table"),
          },
          {
            key: "Mod-Alt-c",
            run: (v) => executeFormattingCommand(v, "para.code_block"),
          },
          {
            key: "Mod-Alt-m",
            run: (v) => executeFormattingCommand(v, "para.math_block"),
          },
          {
            key: "Mod-Alt-q",
            run: (v) => executeFormattingCommand(v, "para.blockquote"),
          },
          {
            key: "Mod-Alt-o",
            run: (v) => executeFormattingCommand(v, "para.ordered_list"),
          },
          {
            key: "Mod-Alt-u",
            run: (v) => executeFormattingCommand(v, "para.bullet_list"),
          },
          {
            key: "Mod-Alt-x",
            run: (v) => executeFormattingCommand(v, "para.task_list"),
          },
          {
            key: "Mod-Alt--",
            run: (v) => executeFormattingCommand(v, "para.hr"),
          },
          {
            key: "Mod-f",
            run() {
              options.onRequestFind?.(false);
              return true;
            },
          },
          {
            key: "Mod-Alt-f",
            run() {
              options.onRequestFind?.(true);
              return true;
            },
          },
          {
            key: "Mod-/",
            run() {
              options.onToggleSourceModeShortcut?.();
              return true;
            },
          },
          {
            key: "Shift-Alt-f",
            run(v) {
              if (options.onRequestFormatMarkdown) {
                options.onRequestFormatMarkdown();
              } else {
                repairEditorMarkdown(v, false);
              }
              return true;
            },
          },
          indentWithTab,
          ...defaultKeymap,
          ...historyKeymap,
        ]),
        markdown({ base: markdownLanguage, codeLanguages: curatedCodeLanguages }),
        syntaxHighlighting(markiaHighlightStyle),
        findReplaceExtension(),
        ...(options.autocomplete ? [markdownAutocompleteExtension(options.autocomplete)] : []),
        livePreviewCompartment.of(makeLivePreviewExt()),
        focusModeCompartment.of(currentModes.focusMode ? focusModeExtension() : []),
        typewriterModeCompartment.of(
          currentModes.typewriterMode ? typewriterModeExtension() : []
        ),
        EditorView.lineWrapping,
        placeholder("开始书写纯文本 Markdown（支持直接粘贴或拖入图片至同级 .assets 目录）..."),
        markiaTheme,
        updateListener,
        lifecycleHandlers,
      ],
    });
  }

  const view = new EditorView({
    state: buildState(options.initialDoc),
    parent: options.parent,
  });

  const readCurrentDoc = () => view.state.doc.toString();

  return {
    view,
    async openDocument(path: string, nextDoc: string) {
      await scheduler.flushAndWait(readCurrentDoc);

      if (path !== scheduler.getPath()) {
        scheduler.setPath(path);
        scheduler.discardPending();
        view.setState(buildState(nextDoc));
        return;
      }

      if (view.state.doc.toString() === nextDoc) return;
      suppressChange = true;
      const clampedHead = Math.min(view.state.selection.main.head, nextDoc.length);
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: nextDoc },
        selection: { anchor: clampedHead },
      });
      suppressChange = false;
    },
    applyExternalUpdate(path: string, nextDoc: string): boolean {
      if (path !== scheduler.getPath() || scheduler.isDirty()) {
        return false;
      }
      if (view.state.doc.toString() === nextDoc) {
        return false;
      }
      suppressChange = true;
      const clampedHead = Math.min(view.state.selection.main.head, nextDoc.length);
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: nextDoc },
        selection: { anchor: clampedHead },
      });
      suppressChange = false;
      return true;
    },
    flush() {
      return scheduler.flushAndWait(readCurrentDoc);
    },
    discardPending() {
      scheduler.discardPending();
    },
    reparent(nextParent: HTMLElement) {
      if (view.dom.parentElement !== nextParent) {
        nextParent.appendChild(view.dom);
        view.requestMeasure();
      }
    },
    isDirty() {
      return scheduler.isDirty();
    },
    getCurrentPath() {
      return scheduler.getPath();
    },
    getDoc() {
      return view.state.doc.toString();
    },
    scrollToLine(lineNumber: number) {
      const clamped = Math.max(1, Math.min(lineNumber, view.state.doc.lines));
      const line = view.state.doc.line(clamped);
      view.dispatch({
        selection: { anchor: line.from },
        effects: EditorView.scrollIntoView(line.from, { y: "start", yMargin: 48 }),
      });
      view.focus();
    },
    insertSnippet(prefix: string, suffix = "") {
      const { from, to } = view.state.selection.main;
      const selected = view.state.doc.sliceString(from, to);
      const insert = `${prefix}${selected}${suffix}`;
      const cursor = selected ? from + insert.length : from + prefix.length;
      view.dispatch({
        changes: { from, to, insert },
        selection: { anchor: cursor },
      });
      view.focus();
    },
    insertImageLink(pathStr: string, altText?: string) {
      insertImagePath(view, pathStr, altText);
    },
    runFormattingCommand(cmd: EditorFormattingCommandId) {
      return executeFormattingCommand(view, cmd);
    },
    formatMarkdown(forceFullDocument = false) {
      return repairEditorMarkdown(view, forceFullDocument);
    },
    setModes(modes: EditorModeState) {
      const effects = [];
      if (modes.sourceMode !== undefined && modes.sourceMode !== currentModes.sourceMode) {
        currentModes.sourceMode = modes.sourceMode;
        effects.push(livePreviewCompartment.reconfigure(makeLivePreviewExt()));
      }
      if (modes.focusMode !== undefined && modes.focusMode !== currentModes.focusMode) {
        currentModes.focusMode = modes.focusMode;
        effects.push(
          focusModeCompartment.reconfigure(
            currentModes.focusMode ? focusModeExtension() : []
          )
        );
      }
      if (
        modes.typewriterMode !== undefined &&
        modes.typewriterMode !== currentModes.typewriterMode
      ) {
        currentModes.typewriterMode = modes.typewriterMode;
        effects.push(
          typewriterModeCompartment.reconfigure(
            currentModes.typewriterMode ? typewriterModeExtension() : []
          )
        );
      }
      if (effects.length > 0) {
        view.dispatch({ effects });
      }
    },
    setFindQuery(query: string, caseSensitive = false) {
      return setEditorFindQuery(view, query, caseSensitive);
    },
    findNext() {
      return stepEditorFindMatch(view, 1);
    },
    findPrev() {
      return stepEditorFindMatch(view, -1);
    },
    replaceCurrent(replacement: string) {
      return replaceCurrentFindMatch(view, replacement);
    },
    replaceAll(replacement: string) {
      return replaceAllFindMatches(view, replacement);
    },
    clearFind() {
      clearEditorFind(view);
    },
    focus() {
      view.focus();
    },
    destroy() {
      scheduler.flushSync(readCurrentDoc);
      view.destroy();
    },
  };
}

export {
  type AutocompleteNoteItem,
  type AutocompleteTagItem,
  createSaveScheduler,
  detectMarkdownAutocompleteTrigger,
  type EditorFormattingCommandId,
  executeFormattingCommand,
  extractImagesFromLine,
  filterNonOverlappingReplaces,
  type FindMatchSummary,
  formatAttachmentMarkdown,
  formatMarkdownContent,
  type ImageActionRequest,
  type ImagePatchPayload,
  type ImageSyntaxKind,
  type ImageToolbarActionType,
  type MarkdownAutocompleteConfig,
  type MarkdownFormatOptions,
  type MarkdownFormatResult,
  type ParsedImageSpan,
  rankNoteCompletions,
  rankTagCompletions,
  repairEditorMarkdown,
  serializeImageMarkup,
};
