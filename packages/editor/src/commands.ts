import { redo, undo } from "@codemirror/commands";
import { type ChangeSpec, EditorSelection } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { encodeMarkdownTarget } from "./markdown-utils";

export type EditorFormattingCommandId =
  | "edit.undo"
  | "edit.redo"
  | "para.h1"
  | "para.h2"
  | "para.h3"
  | "para.h4"
  | "para.h5"
  | "para.h6"
  | "para.paragraph"
  | "para.promote"
  | "para.demote"
  | "para.table"
  | "para.code_block"
  | "para.math_block"
  | "para.blockquote"
  | "para.ordered_list"
  | "para.bullet_list"
  | "para.task_list"
  | "para.task_toggle"
  | "para.hr"
  | "fmt.bold"
  | "fmt.italic"
  | "fmt.underline"
  | "fmt.inline_code"
  | "fmt.strikethrough"
  | "fmt.highlight"
  | "fmt.hyperlink"
  | "fmt.wikilink"
  | "fmt.clear";

function countOuterAsterisks(docText: string, from: number, to: number): { before: number; after: number } {
  let before = 0;
  while (from - 1 - before >= 0 && docText[from - 1 - before] === "*") {
    before++;
  }
  let after = 0;
  while (to + after < docText.length && docText[to + after] === "*") {
    after++;
  }
  return { before, after };
}

/**
 * Smart symmetric inline Markdown toggle (`**`, `*`, `~~`, `==`, `` ` ``, `<u>...</u>`).
 * Correctly distinguishes `*italic*`, `**bold**`, and `***bold+italic***`,
 * unwrapping when already active and wrapping (or inserting paired markers) when inactive.
 */
export function toggleInlineMark(
  view: EditorView,
  openMark: string,
  closeMark: string = openMark
): boolean {
  const { state } = view;
  const docStr = state.doc.toString();

  if (openMark === "*" || openMark === "**") {
    const starCount = openMark.length; // 1 for italic, 2 for bold
    const tx = state.changeByRange((range) => {
      let { from, to } = range;
      const selected = docStr.slice(from, to);

      // Normalize if selection itself includes leading & trailing asterisks
      let innerFrom = from;
      let innerTo = to;
      if (selected.length >= starCount * 2) {
        let lead = 0;
        while (lead < selected.length && selected[lead] === "*") lead++;
        let trail = 0;
        while (trail < selected.length - lead && selected[selected.length - 1 - trail] === "*") {
          trail++;
        }
        const shared = Math.min(lead, trail);
        if (shared > 0) {
          innerFrom += shared;
          innerTo -= shared;
        }
      }

      const { before, after } = countOuterAsterisks(docStr, innerFrom, innerTo);
      const paired = Math.min(before, after);
      const isActive =
        starCount === 2 ? paired >= 2 : paired === 1 || paired === 3;

      if (isActive) {
        const nextStars = "*".repeat(paired - starCount);
        const outerFrom = innerFrom - paired;
        const outerTo = innerTo + paired;
        const innerText = docStr.slice(innerFrom, innerTo);
        const replacement = `${nextStars}${innerText}${nextStars}`;
        const nextAnchor = outerFrom + nextStars.length;
        const nextHead = nextAnchor + innerText.length;
        return {
          changes: { from: outerFrom, to: outerTo, insert: replacement },
          range: EditorSelection.range(nextAnchor, nextHead),
        };
      }

      const innerText = docStr.slice(innerFrom, innerTo);
      const insert = `${openMark}${innerText}${closeMark}`;
      if (innerFrom === innerTo) {
        const cursor = innerFrom + openMark.length;
        return {
          changes: { from: innerFrom, to: innerTo, insert },
          range: EditorSelection.cursor(cursor),
        };
      }
      return {
        changes: { from: innerFrom, to: innerTo, insert },
        range: EditorSelection.range(
          innerFrom + openMark.length,
          innerFrom + openMark.length + innerText.length
        ),
      };
    });
    view.dispatch(tx);
    view.focus();
    return true;
  }

  const tx = state.changeByRange((range) => {
    const { from, to } = range;
    const selected = state.doc.sliceString(from, to);

    // 1. Selection itself wraps openMark...closeMark
    if (
      selected.length >= openMark.length + closeMark.length &&
      selected.startsWith(openMark) &&
      selected.endsWith(closeMark)
    ) {
      const unwrapped = selected.slice(openMark.length, selected.length - closeMark.length);
      return {
        changes: { from, to, insert: unwrapped },
        range: EditorSelection.range(from, from + unwrapped.length),
      };
    }

    // 2. Immediately surrounded outside selection by openMark...closeMark
    const beforeStart = Math.max(0, from - openMark.length);
    const afterEnd = Math.min(state.doc.length, to + closeMark.length);
    const beforeStr = state.doc.sliceString(beforeStart, from);
    const afterStr = state.doc.sliceString(to, afterEnd);
    if (beforeStr === openMark && afterStr === closeMark) {
      return {
        changes: [
          { from: beforeStart, to: from, insert: "" },
          { from: to, to: afterEnd, insert: "" },
        ],
        range: EditorSelection.range(beforeStart, beforeStart + selected.length),
      };
    }

    // 3. Wrap selection or insert empty pair
    const insert = `${openMark}${selected}${closeMark}`;
    if (from === to) {
      return {
        changes: { from, to, insert },
        range: EditorSelection.cursor(from + openMark.length),
      };
    }
    return {
      changes: { from, to, insert },
      range: EditorSelection.range(
        from + openMark.length,
        from + openMark.length + selected.length
      ),
    };
  });

  view.dispatch(tx);
  view.focus();
  return true;
}

export function clearInlineFormatting(view: EditorView): boolean {
  const { state } = view;
  const main = state.selection.main;
  const line = state.doc.lineAt(main.from);
  const from = main.empty ? line.from : main.from;
  const to = main.empty ? line.to : main.to;
  const raw = state.doc.sliceString(from, to);

  const cleaned = raw
    .replace(/\*\*\*([^*]+)\*\*\*/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/\*([^*]+)\*/g, "$1")
    .replace(/~~([^~]+)~~/g, "$1")
    .replace(/==([^=]+)==/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/<\/?u>/gi, "")
    .replace(/!\[([^\]]*)\]\([^)]+\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1");

  if (cleaned !== raw) {
    view.dispatch({
      changes: { from, to, insert: cleaned },
      selection: main.empty
        ? { anchor: Math.min(from + cleaned.length, line.from + cleaned.length) }
        : { anchor: from, head: from + cleaned.length },
    });
  }
  view.focus();
  return true;
}

export function insertHyperlink(view: EditorView): boolean {
  const { state } = view;
  const { from, to } = state.selection.main;
  const selected = state.doc.sliceString(from, to).trim();

  if (/^https?:\/\/\S+$/i.test(selected)) {
    const label = "链接文本";
    const insert = `[${label}](${selected})`;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: from + 1, head: from + 1 + label.length },
    });
  } else if (selected.length > 0) {
    const urlPlaceholder = "https://";
    const insert = `[${selected}](${urlPlaceholder})`;
    const urlStart = from + selected.length + 3;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: urlStart, head: urlStart + urlPlaceholder.length },
    });
  } else {
    const label = "链接文本";
    const insert = `[${label}](https://)`;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: from + 1, head: from + 1 + label.length },
    });
  }
  view.focus();
  return true;
}

export function insertImagePath(view: EditorView, pathStr: string, altText?: string): boolean {
  const { from, to } = view.state.selection.main;
  const fileName = pathStr.split(/[\\/]/).pop() ?? "image";
  const cleanAlt = (altText ?? fileName.replace(/\.[^.]+$/, "")).replace(/[\[\]]/g, "");
  const insert = `![${cleanAlt}](${encodeMarkdownTarget(pathStr)})`;
  view.dispatch({
    changes: { from, to, insert },
    selection: { anchor: from + insert.length },
  });
  view.focus();
  return true;
}

function selectedLineNumbers(view: EditorView): number[] {
  const { state } = view;
  const nums = new Set<number>();
  for (const r of state.selection.ranges) {
    const start = state.doc.lineAt(r.from).number;
    const end = state.doc.lineAt(r.to).number;
    for (let l = start; l <= end; l++) nums.add(l);
  }
  return Array.from(nums).sort((a, b) => a - b);
}

/**
 * Set or toggle ATX heading level (`0` = plain paragraph, `1..6` = `#`..`######`).
 * Pressing the same heading level again (e.g. `Cmd+2` on `## Title`) toggles back to body paragraph.
 */
export function setHeadingLevel(view: EditorView, level: 0 | 1 | 2 | 3 | 4 | 5 | 6): boolean {
  const { state } = view;
  const lines = selectedLineNumbers(view);
  const changes: ChangeSpec[] = [];

  for (const ln of lines) {
    const line = state.doc.line(ln);
    const m = /^(\s*)(#{1,6})\s+/.exec(line.text);
    const currentLevel = m ? m[2].length : 0;
    const bodyStart = m ? line.from + m[0].length : line.from;

    if (level === 0 || currentLevel === level) {
      if (m) {
        changes.push({ from: line.from, to: bodyStart, insert: m[1] });
      }
    } else {
      const prefix = `${m ? m[1] : ""}${"#".repeat(level)} `;
      changes.push({ from: line.from, to: bodyStart, insert: prefix });
    }
  }

  if (changes.length > 0) {
    view.dispatch({ changes });
  }
  view.focus();
  return true;
}

export function shiftHeadingLevel(view: EditorView, delta: -1 | 1): boolean {
  // delta = -1 -> promote (H3 -> H2 -> H1; body -> H6)
  // delta = +1 -> demote  (H1 -> H2 -> ... -> H6 -> body)
  const { state } = view;
  const lines = selectedLineNumbers(view);
  const changes: ChangeSpec[] = [];

  for (const ln of lines) {
    const line = state.doc.line(ln);
    const m = /^(\s*)(#{1,6})\s+/.exec(line.text);
    const indent = m ? m[1] : "";
    const current = m ? m[2].length : 0;
    const bodyStart = m ? line.from + m[0].length : line.from;

    let nextLevel = 0;
    if (delta === -1) {
      nextLevel = current === 0 ? 6 : Math.max(1, current - 1);
    } else {
      nextLevel = current === 0 ? 0 : current >= 6 ? 0 : current + 1;
    }

    if (nextLevel === current) continue;
    const insert = nextLevel === 0 ? indent : `${indent}${"#".repeat(nextLevel)} `;
    changes.push({ from: line.from, to: bodyStart, insert });
  }

  if (changes.length > 0) {
    view.dispatch({ changes });
  }
  view.focus();
  return true;
}

export function toggleLinePrefix(
  view: EditorView,
  kind: "blockquote" | "bullet" | "ordered" | "task"
): boolean {
  const { state } = view;
  const lines = selectedLineNumbers(view);
  const parsed = lines.map((ln) => state.doc.line(ln));

  const checkRe =
    kind === "blockquote"
      ? /^\s*>\s?/
      : kind === "task"
        ? /^\s*[-*+]\s+\[[ xX]\]\s+/
        : kind === "bullet"
          ? /^\s*[-*+]\s+(?!\[[ xX]\])/
          : /^\s*\d+\.\s+/;

  const allHave = parsed.every((l) => checkRe.test(l.text));
  const changes: ChangeSpec[] = [];

  parsed.forEach((line, idx) => {
    if (allHave) {
      const m = checkRe.exec(line.text);
      if (m) {
        const keepIndent = /^(\s*)/.exec(line.text)?.[1] ?? "";
        changes.push({ from: line.from, to: line.from + m[0].length, insert: keepIndent });
      }
    } else {
      // Strip existing conflicting list markers before applying new list kind
      const existingList = /^(\s*)(?:[-*+]\s+\[[ xX]\]\s+|[-*+]\s+|\d+\.\s+)/.exec(line.text);
      if (kind === "blockquote") {
        changes.push({ from: line.from, to: line.from, insert: "> " });
      } else {
        const indent = existingList ? existingList[1] : (/^(\s*)/.exec(line.text)?.[1] ?? "");
        const replaceEnd = existingList ? line.from + existingList[0].length : line.from + indent.length;
        const marker =
          kind === "bullet"
            ? "- "
            : kind === "task"
              ? "- [ ] "
              : `${idx + 1}. `;
        changes.push({ from: line.from, to: replaceEnd, insert: `${indent}${marker}` });
      }
    }
  });

  if (changes.length > 0) {
    view.dispatch({ changes });
  }
  view.focus();
  return true;
}

export function toggleTaskCheckboxOnLines(view: EditorView): boolean {
  const { state } = view;
  const lines = selectedLineNumbers(view);
  const changes: ChangeSpec[] = [];

  for (const ln of lines) {
    const line = state.doc.line(ln);
    const m = /^(\s*[-*+]\s+)(\[[ xX]\])/.exec(line.text);
    if (m) {
      const boxFrom = line.from + m[1].length;
      const isChecked = m[2].toLowerCase() === "[x]";
      changes.push({ from: boxFrom, to: boxFrom + 3, insert: isChecked ? "[ ]" : "[x]" });
    }
  }

  if (changes.length > 0) {
    view.dispatch({ changes });
  }
  view.focus();
  return true;
}

export function insertBlockConstruct(
  view: EditorView,
  kind: "code_block" | "math_block" | "table" | "hr"
): boolean {
  const { state } = view;
  const { from, to } = state.selection.main;
  const selected = state.doc.sliceString(from, to);
  const startLine = state.doc.lineAt(from);
  const needLeadingNewline = from > startLine.from;

  if (kind === "code_block") {
    const prefix = `${needLeadingNewline ? "\n" : ""}\`\`\``;
    const body = selected || "";
    const insert = `${prefix}\n${body}\n\`\`\`\n`;
    // Place cursor right after opening ``` so user can immediately type language name (e.g. `java`, `xml`)
    const langCursor = from + prefix.length;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: langCursor },
    });
  } else if (kind === "math_block") {
    const prefix = `${needLeadingNewline ? "\n" : ""}$$\n`;
    const body = selected || "";
    const insert = `${prefix}${body}\n$$\n`;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: from + prefix.length + body.length },
    });
  } else if (kind === "table") {
    const prefix = needLeadingNewline ? "\n\n" : "";
    const h1 = "列 1";
    const tpl = `${prefix}| ${h1} | 列 2 | 列 3 |\n| :--- | :--- | :--- |\n| 内容 | 内容 | 内容 |\n| 内容 | 内容 | 内容 |\n`;
    const selStart = from + prefix.length + 2;
    view.dispatch({
      changes: { from, to, insert: tpl },
      selection: { anchor: selStart, head: selStart + h1.length },
    });
  } else if (kind === "hr") {
    const prefix = needLeadingNewline ? "\n\n" : "";
    const insert = `${prefix}---\n\n`;
    view.dispatch({
      changes: { from, to, insert },
      selection: { anchor: from + insert.length },
    });
  }

  view.focus();
  return true;
}

export function executeFormattingCommand(
  view: EditorView,
  cmd: EditorFormattingCommandId
): boolean {
  switch (cmd) {
    case "edit.undo":
      undo(view);
      view.focus();
      return true;
    case "edit.redo":
      redo(view);
      view.focus();
      return true;
    case "para.h1":
      return setHeadingLevel(view, 1);
    case "para.h2":
      return setHeadingLevel(view, 2);
    case "para.h3":
      return setHeadingLevel(view, 3);
    case "para.h4":
      return setHeadingLevel(view, 4);
    case "para.h5":
      return setHeadingLevel(view, 5);
    case "para.h6":
      return setHeadingLevel(view, 6);
    case "para.paragraph":
      return setHeadingLevel(view, 0);
    case "para.promote":
      return shiftHeadingLevel(view, -1);
    case "para.demote":
      return shiftHeadingLevel(view, 1);
    case "para.blockquote":
      return toggleLinePrefix(view, "blockquote");
    case "para.bullet_list":
      return toggleLinePrefix(view, "bullet");
    case "para.ordered_list":
      return toggleLinePrefix(view, "ordered");
    case "para.task_list":
      return toggleLinePrefix(view, "task");
    case "para.task_toggle":
      return toggleTaskCheckboxOnLines(view);
    case "para.code_block":
      return insertBlockConstruct(view, "code_block");
    case "para.math_block":
      return insertBlockConstruct(view, "math_block");
    case "para.table":
      return insertBlockConstruct(view, "table");
    case "para.hr":
      return insertBlockConstruct(view, "hr");
    case "fmt.bold":
      return toggleInlineMark(view, "**", "**");
    case "fmt.italic":
      return toggleInlineMark(view, "*", "*");
    case "fmt.underline":
      return toggleInlineMark(view, "<u>", "</u>");
    case "fmt.inline_code":
      return toggleInlineMark(view, "`", "`");
    case "fmt.strikethrough":
      return toggleInlineMark(view, "~~", "~~");
    case "fmt.highlight":
      return toggleInlineMark(view, "==", "==");
    case "fmt.hyperlink":
      return insertHyperlink(view);
    case "fmt.wikilink":
      return toggleInlineMark(view, "[[", "]]");
    case "fmt.clear":
      return clearInlineFormatting(view);
  }
}
