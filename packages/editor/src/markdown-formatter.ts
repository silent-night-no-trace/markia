import type { EditorView } from "@codemirror/view";
import { extractImagesFromLine, serializeImageMarkup } from "./markdown-utils.ts";

export interface MarkdownFormatOptions {
  /** When true, formats an inline or partial multi-line selection without forcing trailing EOF newline */
  isSelection?: boolean;
  /** True when `input` is a pure inline substring inside a single line (skip block blank-line expansion) */
  inlineOnly?: boolean;
}

export interface MarkdownFormatResult {
  changed: boolean;
  scope: "selection" | "document";
}

const CANONICAL_CODE_LANGS: Record<string, string> = {
  javascript: "javascript",
  js: "js",
  typescript: "typescript",
  ts: "ts",
  java: "java",
  xml: "xml",
  html: "html",
  css: "css",
  scss: "scss",
  sql: "sql",
  mysql: "sql",
  postgresql: "sql",
  sh: "sh",
  bash: "bash",
  zsh: "zsh",
  shell: "shell",
  yaml: "yaml",
  yml: "yaml",
  json: "json",
  jsonc: "jsonc",
  rust: "rust",
  rs: "rust",
  python: "python",
  py: "python",
  go: "go",
  golang: "go",
  c: "c",
  cpp: "cpp",
  "c++": "cpp",
  csharp: "csharp",
  "c#": "csharp",
  kotlin: "kotlin",
  scala: "scala",
  groovy: "groovy",
  properties: "properties",
  ini: "ini",
  toml: "toml",
  dockerfile: "dockerfile",
  nginx: "nginx",
  proto: "protobuf",
  protobuf: "protobuf",
  markdown: "markdown",
  md: "markdown",
  mermaid: "mermaid",
  diff: "diff",
};

function normalizeFenceLang(rawInfo: string): string {
  const trimmed = rawInfo.trim();
  if (!trimmed) return "";
  const firstToken = trimmed.split(/\s+/)[0];
  const rest = trimmed.slice(firstToken.length);
  const lower = firstToken.toLowerCase();
  const mapped = CANONICAL_CODE_LANGS[lower] ?? lower;
  return `${mapped}${rest}`;
}

function decodeHtmlEntities(text: string): string {
  return text
    .replace(/&nbsp;/gi, " ")
    .replace(/&lt;/gi, "<")
    .replace(/&gt;/gi, ">")
    .replace(/&quot;/gi, '"')
    .replace(/&#39;|&apos;/gi, "'")
    .replace(/&amp;/gi, "&");
}

function stripSimpleHtmlTags(html: string): string {
  return decodeHtmlEntities(html.replace(/<\/?[a-zA-Z][^>]*>/g, "")).trim();
}

/**
 * Normalize HTML `<img>` tags in a line:
 * - Scaled images (`zoom:50%` or `width="400"`) keep canonical `<img src="..." alt="..." style="zoom:50%;">`
 * - Plain `<img src="..." alt="...">` without scaling converts cleanly to standard Markdown `![alt](src)`
 */
function normalizeHtmlImagesInLine(line: string): string {
  if (!/<img\b/i.test(line)) return line;
  const spans = extractImagesFromLine(line).filter((s) => s.syntaxKind === "html");
  if (spans.length === 0) return line;

  let out = "";
  let cursor = 0;
  for (const span of spans) {
    out += line.slice(cursor, span.fromOffset);
    if (span.zoomPercent !== undefined && span.zoomPercent !== 100) {
      out += serializeImageMarkup({
        src: span.src,
        alt: span.alt,
        zoomPercent: span.zoomPercent,
      });
    } else if (span.maxWidthPx !== undefined) {
      out += serializeImageMarkup({
        src: span.src,
        alt: span.alt,
        existingSyntaxKind: "html",
        existingMaxWidthPx: span.maxWidthPx,
      });
    } else {
      out += serializeImageMarkup({
        src: span.src,
        alt: span.alt,
        zoomPercent: 100,
      });
    }
    cursor = span.toOffset;
  }
  out += line.slice(cursor);
  return out;
}

/**
 * Convert rich-text / web-copied HTML fragments into clean Markdown inside a prose segment
 * (fenced code blocks and math blocks are already shielded before this runs).
 */
function convertHtmlInProseSegment(
  segment: string,
  stashProtectedBlock: (markdownBlock: string) => string
): string {
  let text = segment;

  // 1. `<pre><code class="language-xxx">...</code></pre>` or `<pre>...</pre>`
  text = text.replace(
    /<pre\b[^>]*>\s*(?:<code\b([^>]*)>([\s\S]*?)<\/code>|([\s\S]*?))\s*<\/pre>/gi,
    (_m, codeAttrs: string | undefined, codeInner: string | undefined, preInner: string | undefined) => {
      let lang = "";
      if (codeAttrs) {
        const langMatch = /\b(?:language|lang)-([a-zA-Z0-9_+-]+)/i.exec(codeAttrs);
        if (langMatch) lang = normalizeFenceLang(langMatch[1]);
      }
      const rawBody = (codeInner ?? preInner ?? "").replace(/<br\s*\/?>/gi, "\n");
      const cleanCode = decodeHtmlEntities(rawBody.replace(/<\/?[a-zA-Z][^>]*>/g, "")).replace(
        /^\n+|\n+$/g,
        ""
      );
      const token = stashProtectedBlock(`\`\`\`${lang}\n${cleanCode}\n\`\`\``);
      return `\n\n${token}\n\n`;
    }
  );

  // 2. HTML Headings `<h1>..<h6>`
  text = text.replace(/<h([1-6])\b[^>]*>([\s\S]*?)<\/h\1>/gi, (_m, lvl: string, inner: string) => {
    const clean = stripSimpleHtmlTags(inner.replace(/\s+/g, " "));
    return clean ? `\n\n${"#".repeat(Number(lvl))} ${clean}\n\n` : "";
  });

  // 3. HTML `<hr>`
  text = text.replace(/<hr\b[^>]*\/?>/gi, "\n\n---\n\n");

  // 4. HTML Lists `<ul>` / `<ol>`
  text = text.replace(/<ul\b[^>]*>([\s\S]*?)<\/ul>/gi, (_m, inner: string) => {
    const items: string[] = [];
    inner.replace(/<li\b[^>]*>([\s\S]*?)<\/li>/gi, (_lm, liBody: string) => {
      const clean = stripSimpleHtmlTags(liBody.replace(/\s+/g, " "));
      if (clean) items.push(`- ${clean}`);
      return "";
    });
    return items.length > 0 ? `\n\n${items.join("\n")}\n\n` : inner;
  });

  text = text.replace(/<ol\b[^>]*>([\s\S]*?)<\/ol>/gi, (_m, inner: string) => {
    const items: string[] = [];
    let idx = 1;
    inner.replace(/<li\b[^>]*>([\s\S]*?)<\/li>/gi, (_lm, liBody: string) => {
      const clean = stripSimpleHtmlTags(liBody.replace(/\s+/g, " "));
      if (clean) items.push(`${idx++}. ${clean}`);
      return "";
    });
    return items.length > 0 ? `\n\n${items.join("\n")}\n\n` : inner;
  });

  // 5. HTML `<blockquote>`
  text = text.replace(/<blockquote\b[^>]*>([\s\S]*?)<\/blockquote>/gi, (_m, inner: string) => {
    const lines = stripSimpleHtmlTags(inner)
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean)
      .map((l) => `> ${l}`);
    return lines.length > 0 ? `\n\n${lines.join("\n")}\n\n` : "";
  });

  // 6. `<p>` / `<div>` block wrappers
  text = text.replace(/<\/?(?:p|div|section|article)\b[^>]*>/gi, "\n\n");

  // 7. Inline HTML formatting tags & hyperlinks (convert inner emphasis/code first so `<a><strong>...</strong></a>` preserves bold!)
  text = text.replace(/<(?:strong|b)\b[^>]*>([\s\S]*?)<\/(?:strong|b)>/gi, (_m, s: string) => {
    const clean = s.trim();
    return clean ? `**${clean}**` : "";
  });
  text = text.replace(/<(?:em|i)\b[^>]*>([\s\S]*?)<\/(?:em|i)>/gi, (_m, s: string) => {
    const clean = s.trim();
    return clean ? `*${clean}*` : "";
  });
  text = text.replace(
    /<(?:del|s|strike)\b[^>]*>([\s\S]*?)<\/(?:del|s|strike)>/gi,
    (_m, s: string) => {
      const clean = s.trim();
      return clean ? `~~${clean}~~` : "";
    }
  );
  text = text.replace(/<mark\b[^>]*>([\s\S]*?)<\/mark>/gi, (_m, s: string) => {
    const clean = s.trim();
    return clean ? `==${clean}==` : "";
  });
  text = text.replace(/<code\b[^>]*>([\s\S]*?)<\/code>/gi, (_m, s: string) => {
    const clean = decodeHtmlEntities(s).trim();
    return clean ? `\`${clean}\`` : "";
  });
  text = text.replace(
    /<a\b[^>]*?\bhref=(["'])([^"']+)\1[^>]*>([\s\S]*?)<\/a>/gi,
    (_m, _q, href: string, inner: string) => {
      const label = stripSimpleHtmlTags(inner.replace(/\s+/g, " ")) || href.trim();
      return `[${label}](${href.trim()})`;
    }
  );
  text = text.replace(/<\/?span\b[^>]*>/gi, "");
  text = text.replace(/&nbsp;/gi, " ");

  return text;
}

/**
 * Apply an inline repair function ONLY outside backtick inline-code spans (`` `...` ``).
 */
function transformOutsideInlineCode(line: string, fn: (chunk: string) => string): string {
  if (!line.includes("`")) return fn(line);
  const parts = line.split(/(`+[^`]*`+)/g);
  return parts
    .map((part, idx) => (idx % 2 === 1 && part.startsWith("`") ? part : fn(part)))
    .join("");
}

function repairInlineMarkdownChunk(chunk: string): string {
  let s = chunk;

  // 1. Repair Chinese IME full-width brackets/parens on image & hyperlink syntax:
  //    e.g. `！【图示】（./a.png）`, `![图示]（./a.png）`, `[文档]（https://...）`, `【文档】(https://...)`
  s = s.replace(/[！!][【\[]([^】\]]*)[】\]][（(]([^）)\s]+)[）)]/g, "![$1]($2)");
  s = s.replace(
    /[【\[]([^】\]]+)[】\]][（(]((?:https?:\/\/|mailto:|\.?\.?\/|#)[^）)\s]+)[）)]/g,
    "[$1]($2)"
  );
  s = s.replace(/\[([^\]]+)\]（([^）)\s]+)）/g, "[$1]($2)");

  // 2. Remove accidental space between `]` and `(url)` on Markdown links/images
  s = s.replace(
    /(!?\[[^\]]*\])\s+\(((?:https?:\/\/|mailto:|\.?\.?\/|\/|[A-Za-z0-9_.-]+\.assets\/)[^)\s]+)\)/g,
    "$1($2)"
  );

  // 3. Fix broken inner spaces inside `** bold **`, `~~ strike ~~`, `== highlight ==`
  s = s.replace(/\*\*\s+([^\s*](?:[^*]*?[^\s*])?)\s+\*\*/g, "**$1**");
  s = s.replace(/~~\s+([^\s~](?:[^~]*?[^\s~])?)\s+~~/g, "~~$1~~");
  s = s.replace(/==\s+([^\s=](?:[^=]*?[^\s=])?)\s+==/g, "==$1==");

  return s;
}

const TABLE_DELIMITER_ROW_RE =
  /^\s*\|?\s*:?-{2,}:?(?:\s*\|\s*:?-{2,}:?)+\s*\|?\s*$/;

function splitTableCells(line: string): string[] {
  let trimmed = line.trim();
  if (trimmed.startsWith("|")) trimmed = trimmed.slice(1);
  if (trimmed.endsWith("|") && !trimmed.endsWith("\\|")) trimmed = trimmed.slice(0, -1);

  const cells: string[] = [];
  let cur = "";
  let inCode = false;
  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i];
    if (ch === "\\" && i + 1 < trimmed.length) {
      cur += ch + trimmed[i + 1];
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

function normalizeDelimiterCell(raw: string): string {
  const t = raw.trim();
  const left = t.startsWith(":");
  const right = t.endsWith(":");
  if (left && right) return ":---:";
  if (left) return ":---";
  if (right) return "---:";
  return "---";
}

function formatTableBlock(tableLines: string[]): string[] {
  if (tableLines.length < 2) return tableLines;
  const parsedRows = tableLines.map(splitTableCells);
  const colCount = Math.max(...parsedRows.map((r) => r.length));

  return parsedRows.map((cells, rowIdx) => {
    const padded: string[] = [];
    for (let c = 0; c < colCount; c++) {
      const val = cells[c] ?? "";
      padded.push(rowIdx === 1 ? normalizeDelimiterCell(val) : val);
    }
    return `| ${padded.join(" | ")} |`;
  });
}

function isLikelyStandaloneHashtagLine(restAfterSingleHash: string): boolean {
  const trimmed = restAfterSingleHash.trim();
  // Keep `#markia` or `#tag1 #tag2` as tags; treat CJK or numbered/sentence headings like `#一、概述` / `#Spring Security` as headings
  if (/^[A-Za-z0-9_-]{1,24}(?:\s+#[A-Za-z0-9_\u4e00-\u9fa5-]+)*$/.test(trimmed)) {
    return true;
  }
  if (/^[\u4e00-\u9fa5A-Za-z0-9_-]{1,10}(?:\s+#[\u4e00-\u9fa5A-Za-z0-9_-]{1,16})+$/.test(trimmed)) {
    return true;
  }
  return false;
}

function repairSingleProseLine(rawLine: string): string {
  // Handle `<br>` outside table rows
  let line = rawLine.replace(/\t+$/g, "").replace(/[ \u3000]+$/g, "");
  if (!line.trim()) return "";

  // Normalize HTML `<img>` tags (plain `<img>` -> `![alt](src)`, zoomed `<img>` -> canonical zoom tag)
  line = normalizeHtmlImagesInLine(line);

  // Repair inline syntax outside backtick code spans
  line = transformOutsideInlineCode(line, repairInlineMarkdownChunk);

  // 1. Horizontal Rule (`* * *`, `___`, `----`) — careful not to eat 2-col table delimiter `--- | ---`
  if (
    !line.includes("|") &&
    /^\s*(?:\*(?:\s*\*){2,}|-(?:\s*-){2,}|_(?:\s*_){2,})\s*$/.test(line)
  ) {
    return "---";
  }

  // 2. ATX Headings (`##标题` -> `## 标题`, `#   标题 ##` -> `# 标题`)
  const headingMatch = /^\s*(#{1,6})(?:\s+([^\s].*?)|([^\s#].*?))(?:\s+#+\s*)?$/.exec(line);
  if (headingMatch) {
    const hashes = headingMatch[1];
    const spacedTitle = headingMatch[2];
    const tightTitle = headingMatch[3];
    if (spacedTitle !== undefined) {
      return `${hashes} ${spacedTitle.trim()}`;
    }
    if (tightTitle !== undefined) {
      if (hashes.length >= 2 || !isLikelyStandaloneHashtagLine(tightTitle)) {
        return `${hashes} ${tightTitle.trim()}`;
      }
    }
  }

  // 3. Blockquotes (`>引用`, `>>嵌套引用` -> `> 引用`, `> > 嵌套引用`)
  const bqMatch = /^(\s*(?:>\s*)+)(.*)$/.exec(line);
  if (bqMatch) {
    const depth = (bqMatch[1].match(/>/g) ?? []).length;
    const prefix = Array.from({ length: depth }, () => ">").join(" ");
    const content = bqMatch[2].trim();
    return content ? `${prefix} ${content}` : prefix;
  }

  // 4. Task Lists (`-[ ] 待办`, `* [X]完成`, `• [ ] 任务` -> `- [ ] 待办`, `- [x] 完成`)
  const taskMatch = /^(\s*)(?:[-*+•●▪◦])\s*\[(\s*|[xX✓✔])\]\s*(.+)$/.exec(line);
  if (taskMatch) {
    const indent = taskMatch[1];
    const checked = /[xX✓✔]/.test(taskMatch[2]);
    return `${indent}- [${checked ? "x" : " "}] ${taskMatch[3].trim()}`;
  }

  // 5. Non-standard Unicode bullets (`• 第一项`, `● 第二项`, `▪ 第三项` -> `- 第一项`)
  const unicodeBullet = /^(\s*)[•●▪◦·]\s*(.+)$/.exec(line);
  if (unicodeBullet) {
    return `${unicodeBullet[1]}- ${unicodeBullet[2].trim()}`;
  }

  // 6. Unordered lists missing space (`-第一项`, `+第二项`) or excessive spaces (`-   第一项`)
  const tightDashList = /^(\s*)[-+](?:\s{2,}(.+)|([^\s\-+0-9\[].*))$/.exec(line);
  if (tightDashList) {
    const body = (tightDashList[2] ?? tightDashList[3] ?? "").trim();
    if (body) return `${tightDashList[1]}- ${body}`;
  }
  const spacedStarList = /^(\s*)\*\s{2,}(.+)$/.exec(line);
  if (spacedStarList) {
    return `${spacedStarList[1]}- ${spacedStarList[2].trim()}`;
  }

  // 7. Ordered lists (`1、第一项`, `1．第一项`, `1.第一项`, `1.   第一项` -> `1. 第一项`, skipping `3.14`)
  const orderedChinese = /^(\s*)(\d{1,3})[、．]\s*(.+)$/.exec(line);
  if (orderedChinese) {
    return `${orderedChinese[1]}${orderedChinese[2]}. ${orderedChinese[3].trim()}`;
  }
  const orderedTightOrWide = /^(\s*)(\d{1,3})\.(?:\s{2,}(.+)|([^\s0-9.).].*))$/.exec(line);
  if (orderedTightOrWide) {
    const body = (orderedTightOrWide[3] ?? orderedTightOrWide[4] ?? "").trim();
    if (body) return `${orderedTightOrWide[1]}${orderedTightOrWide[2]}. ${body}`;
  }

  return line;
}

const PROTECTED_TOKEN_PREFIX = "\u0000ON_BLOCK_";
const PROTECTED_TOKEN_RE = /^\u0000ON_BLOCK_(\d+)\u0000$/;

/**
 * Deterministic, lossless Markdown format repair & normalizer.
 * Converts pasted HTML fragments, fixes broken Markdown headings/lists/tables/emphasis/links,
 * normalizes fenced code language headers, and preserves YAML frontmatter, code blocks, math blocks,
 * and Typora `<img style="zoom:50%;">` image tags intact.
 */
export function formatMarkdownContent(
  input: string,
  options: MarkdownFormatOptions = {}
): string {
  if (!input) return input;

  const hadTrailingNewline = input.endsWith("\n");
  let working = input
    .replace(/\r\n?/g, "\n")
    .replace(/[\uFEFF\u200B\u200C\u200D]/g, "");

  if (options.inlineOnly) {
    const inlineHtmlConverted = convertHtmlInProseSegment(working, (b) => b)
      .replace(/\n{2,}/g, " ")
      .trim();
    const inlineImgNormalized = normalizeHtmlImagesInLine(inlineHtmlConverted);
    return transformOutsideInlineCode(inlineImgNormalized, repairInlineMarkdownChunk);
  }

  // 1. Preserve top-of-file YAML frontmatter verbatim when formatting a full document
  let frontmatter = "";
  if (!options.isSelection && working.startsWith("---\n")) {
    const fmMatch = /^---\n[\s\S]*?\n---(?:\n|$)/.exec(working);
    if (fmMatch) {
      frontmatter = fmMatch[0].trimEnd();
      working = working.slice(fmMatch[0].length);
    }
  }

  // 2. Partition existing fenced code blocks (` ``` ` / ` ~~~ `) and display math blocks (`$$`)
  //    into protected tokens so prose/HTML rules NEVER touch code or LaTeX internals.
  const protectedBlocks: string[] = [];
  const stashBlock = (blockText: string): string => {
    const id = protectedBlocks.length;
    protectedBlocks.push(blockText);
    return `${PROTECTED_TOKEN_PREFIX}${id}\u0000`;
  };

  const rawLines = working.split("\n");
  const proseAndTokens: string[] = [];

  let i = 0;
  while (i < rawLines.length) {
    const line = rawLines[i];
    const fenceOpen = /^(\s*)(`{3,}|~{3,})(.*)$/.exec(line);
    if (fenceOpen) {
      const indent = fenceOpen[1];
      const marker = fenceOpen[2];
      const fenceChar = marker[0];
      const minLen = marker.length;
      const lang = normalizeFenceLang(fenceOpen[3]);
      const blockLines: string[] = [`${indent}${marker}${lang}`];
      const closeRe = new RegExp(`^\\s*${fenceChar}{${minLen},}\\s*$`);
      i++;
      let closed = false;
      while (i < rawLines.length) {
        if (closeRe.test(rawLines[i])) {
          blockLines.push(`${indent}${marker}`);
          closed = true;
          i++;
          break;
        }
        blockLines.push(rawLines[i]);
        i++;
      }
      if (!closed) {
        blockLines.push(`${indent}${marker}`);
      }
      proseAndTokens.push(stashBlock(blockLines.join("\n")));
      continue;
    }

    if (/^\s*\$\$\s*$/.test(line)) {
      const mathLines: string[] = ["$$"];
      i++;
      let closed = false;
      while (i < rawLines.length) {
        if (/^\s*\$\$\s*$/.test(rawLines[i])) {
          mathLines.push("$$");
          closed = true;
          i++;
          break;
        }
        mathLines.push(rawLines[i]);
        i++;
      }
      if (!closed) mathLines.push("$$");
      proseAndTokens.push(stashBlock(mathLines.join("\n")));
      continue;
    }

    proseAndTokens.push(line);
    i++;
  }

  // 3. Convert pasted HTML structures inside prose segments
  const htmlConverted = convertHtmlInProseSegment(proseAndTokens.join("\n"), stashBlock);

  // 4. Expand `<br>` tags outside table lines and repair prose lines
  const stageLines: string[] = [];
  for (const rawL of htmlConverted.split("\n")) {
    if (PROTECTED_TOKEN_RE.test(rawL.trim())) {
      stageLines.push(rawL.trim());
      continue;
    }
    if (!rawL.includes("|") && /<br\s*\/?>/i.test(rawL)) {
      for (const sub of rawL.split(/<br\s*\/?>/gi)) {
        stageLines.push(repairSingleProseLine(sub));
      }
    } else {
      stageLines.push(repairSingleProseLine(rawL));
    }
  }

  // 5. Detect & normalize contiguous GFM Tables
  const tableNormalized: string[] = [];
  let t = 0;
  while (t < stageLines.length) {
    const cur = stageLines[t];
    const next = stageLines[t + 1];
    if (
      cur &&
      next &&
      !PROTECTED_TOKEN_RE.test(cur) &&
      cur.includes("|") &&
      TABLE_DELIMITER_ROW_RE.test(next)
    ) {
      const tbl: string[] = [cur, next];
      t += 2;
      while (
        t < stageLines.length &&
        stageLines[t].trim().length > 0 &&
        !PROTECTED_TOKEN_RE.test(stageLines[t]) &&
        stageLines[t].includes("|")
      ) {
        tbl.push(stageLines[t]);
        t++;
      }
      if (tableNormalized.length > 0 && tableNormalized[tableNormalized.length - 1] !== "") {
        tableNormalized.push("");
      }
      tableNormalized.push(...formatTableBlock(tbl));
      if (t < stageLines.length && stageLines[t].trim() !== "") {
        tableNormalized.push("");
      }
      continue;
    }
    tableNormalized.push(cur);
    t++;
  }

  // 6. Enforce clean block spacing around headings, HRs, and protected code/math blocks,
  //    restore protected blocks, and collapse excessive consecutive blank lines (max 1 blank line).
  const spacedLines: string[] = [];
  const isBlockBoundaryLine = (l: string) =>
    PROTECTED_TOKEN_RE.test(l) || /^#{1,6}\s/.test(l) || l === "---";

  for (let k = 0; k < tableNormalized.length; k++) {
    const line = tableNormalized[k];
    if (line === "") {
      if (spacedLines.length > 0 && spacedLines[spacedLines.length - 1] !== "") {
        spacedLines.push("");
      }
      continue;
    }

    const prev = spacedLines.length > 0 ? spacedLines[spacedLines.length - 1] : null;
    if (prev !== null && prev !== "" && isBlockBoundaryLine(line)) {
      spacedLines.push("");
    }

    const tokenMatch = PROTECTED_TOKEN_RE.exec(line);
    if (tokenMatch) {
      spacedLines.push(protectedBlocks[Number(tokenMatch[1])] ?? "");
    } else {
      spacedLines.push(line);
    }

    const nextNonSelf = tableNormalized[k + 1];
    if (
      nextNonSelf !== undefined &&
      nextNonSelf !== "" &&
      isBlockBoundaryLine(line)
    ) {
      spacedLines.push("");
    }
  }

  // Trim leading/trailing blank lines
  while (spacedLines.length > 0 && spacedLines[0] === "") {
    spacedLines.shift();
  }
  while (spacedLines.length > 0 && spacedLines[spacedLines.length - 1] === "") {
    spacedLines.pop();
  }

  let body = spacedLines.join("\n");
  if (frontmatter) {
    body = body ? `${frontmatter}\n\n${body}` : frontmatter;
  }

  if (options.isSelection) {
    return hadTrailingNewline && body.length > 0 ? `${body}\n` : body;
  }

  return body.length > 0 ? `${body}\n` : "";
}

/**
 * Repair Markdown formatting in a live CodeMirror 6 `EditorView`:
 * - When `forceFullDocument` is false and the user has selected text, repairs ONLY the selected range
 *   (expanding multi-line selections to full line boundaries so block rules apply cleanly).
 * - Otherwise repairs the entire document while preserving cursor line position and `⌘Z` undo history.
 */
export function repairEditorMarkdown(
  view: EditorView,
  forceFullDocument = false
): MarkdownFormatResult {
  const { state } = view;
  const sel = state.selection.main;

  if (!forceFullDocument && !sel.empty) {
    const startLine = state.doc.lineAt(sel.from);
    const endLine = state.doc.lineAt(sel.to);
    const isSingleLinePartial =
      startLine.number === endLine.number &&
      (sel.from > startLine.from || sel.to < endLine.to);

    const rangeFrom = isSingleLinePartial ? sel.from : startLine.from;
    const rangeTo = isSingleLinePartial
      ? sel.to
      : sel.to === endLine.from && endLine.number > startLine.number
        ? sel.to
        : endLine.to;

    const original = state.doc.sliceString(rangeFrom, rangeTo);
    const formatted = formatMarkdownContent(original, {
      isSelection: true,
      inlineOnly: isSingleLinePartial,
    });

    if (formatted === original) {
      return { changed: false, scope: "selection" };
    }

    view.dispatch({
      changes: { from: rangeFrom, to: rangeTo, insert: formatted },
      selection: { anchor: rangeFrom, head: rangeFrom + formatted.length },
    });
    view.focus();
    return { changed: true, scope: "selection" };
  }

  const originalDoc = state.doc.toString();
  const oldLineNumber = state.doc.lineAt(sel.head).number;
  const oldColOffset = sel.head - state.doc.line(oldLineNumber).from;

  const formattedDoc = formatMarkdownContent(originalDoc, { isSelection: false });
  if (formattedDoc === originalDoc) {
    return { changed: false, scope: "document" };
  }

  const newLines = formattedDoc.split("\n");
  const nextLineIdx = Math.max(0, Math.min(oldLineNumber - 1, newLines.length - 1));
  let lineStartOffset = 0;
  for (let l = 0; l < nextLineIdx; l++) {
    lineStartOffset += newLines[l].length + 1;
  }
  const nextAnchor = Math.min(
    lineStartOffset + oldColOffset,
    lineStartOffset + newLines[nextLineIdx].length
  );

  view.dispatch({
    changes: { from: 0, to: state.doc.length, insert: formattedDoc },
    selection: { anchor: nextAnchor },
  });
  view.focus();
  return { changed: true, scope: "document" };
}
