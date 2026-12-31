export interface ReplaceableSpan<T> {
  from: number;
  to: number;
  isReplace: boolean;
  payload: T;
}

export type ImageSyntaxKind = "markdown" | "wiki" | "html";

export interface ParsedImageSpan {
  fromOffset: number;
  toOffset: number;
  rawText: string;
  syntaxKind: ImageSyntaxKind;
  alt: string;
  src: string;
  maxWidthPx?: number;
  zoomPercent?: number;
}

export interface SerializeImageOptions {
  alt: string;
  src: string;
  /**
   * - `number` != 100 (e.g. `50`): serialize as Typora `<img src="..." alt="..." style="zoom:50%;">`
   * - `100` or `null`: restore to standard Markdown `![alt](src)`
   * - `undefined`: preserve existing zoom/width style while updating `src` / `alt`
   */
  zoomPercent?: number | null;
  existingZoomPercent?: number;
  existingMaxWidthPx?: number;
  existingSyntaxKind?: ImageSyntaxKind;
}

export const IMAGE_EXT_RE = /\.(png|jpe?g|gif|webp|svg|avif|bmp|ico|tiff?)$/i;

const WIKI_IMAGE_EMBED_RE = /!\[\[([^\]|#]+)(?:#[^\]|]+)?(?:\|([^\]]+))?\]\]/g;
const HTML_IMG_TAG_RE = /<img\b[^>]*?\bsrc=(["'])([^"']+)\1[^>]*?\/?>/gi;

export function isImageTargetPath(path: string): boolean {
  const clean = path.trim().split("?")[0].split("#")[0];
  return IMAGE_EXT_RE.test(clean);
}

function escapeHtmlAttr(val: string): string {
  return val
    .replace(/&/g, "&amp;")
    .replace(/"/g, "&quot;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

export function encodeMarkdownTarget(target: string): string {
  const clean = target.trim();
  return clean.includes(" ") || clean.includes("(") || clean.includes(")")
    ? `<${clean}>`
    : clean;
}

export function formatAttachmentMarkdown(
  file: { name: string; type: string },
  relPath: string
): string {
  const isImage =
    file.type.startsWith("image/") ||
    IMAGE_EXT_RE.test(file.name) ||
    IMAGE_EXT_RE.test(relPath);
  const cleanAlt = (file.name || "image")
    .replace(/\.[^.]+$/, "")
    .replace(/[\[\]]/g, "");
  const encodedTarget = encodeMarkdownTarget(relPath);
  return isImage
    ? `![${cleanAlt}](${encodedTarget})`
    : `[${file.name || relPath}](${encodedTarget})`;
}

/**
 * Serialize an image span into either standard Markdown `![alt](src)` (at 100% original scale)
 * or Typora-compatible `<img src="..." alt="..." style="zoom:50%;">` when scaled.
 */
export function serializeImageMarkup(opts: SerializeImageOptions): string {
  const cleanSrc = opts.src.trim();
  const cleanAlt = (opts.alt ?? "").replace(/\r?\n/g, " ");

  const effectiveZoom =
    opts.zoomPercent === null
      ? undefined
      : opts.zoomPercent !== undefined
        ? opts.zoomPercent
        : opts.existingZoomPercent;

  if (effectiveZoom !== undefined && effectiveZoom > 0 && effectiveZoom !== 100) {
    const rounded = Number.isInteger(effectiveZoom)
      ? String(effectiveZoom)
      : effectiveZoom.toFixed(1).replace(/\.0$/, "");
    return `<img src="${escapeHtmlAttr(cleanSrc)}" alt="${escapeHtmlAttr(cleanAlt)}" style="zoom:${rounded}%;">`;
  }

  if (
    opts.zoomPercent === undefined &&
    opts.existingSyntaxKind === "html" &&
    opts.existingMaxWidthPx
  ) {
    return `<img src="${escapeHtmlAttr(cleanSrc)}" alt="${escapeHtmlAttr(cleanAlt)}" width="${opts.existingMaxWidthPx}">`;
  }

  const mdAlt = cleanAlt.replace(/[\[\]]/g, "");
  return `![${mdAlt}](${encodeMarkdownTarget(cleanSrc)})`;
}

function stripTrailingImageTitle(rawDest: string): string {
  const trimmed = rawDest.trim();
  const titleMatch = /^(.*?)\s+(?:"[^"]*"|'[^']*')$/.exec(trimmed);
  return titleMatch ? titleMatch[1].trim() : trimmed;
}

/**
 * Extract Markdown `![alt](src)` (supporting spaces & balanced parentheses in local Typora paths),
 * Obsidian `![[image.png|480]]` image embeds, and inline HTML `<img src="..." style="zoom:50%;">` tags.
 */
export function extractImagesFromLine(lineText: string): ParsedImageSpan[] {
  const results: ParsedImageSpan[] = [];

  // 1. Standard Markdown images `![alt](dest)` with balanced `(...)` & `<...>` support
  let idx = 0;
  while (idx < lineText.length) {
    const bang = lineText.indexOf("![", idx);
    if (bang === -1) break;

    // Skip `![[` wiki-embed syntax (handled separately below)
    if (lineText[bang + 2] === "[") {
      idx = bang + 3;
      continue;
    }

    let altEnd = -1;
    for (let j = bang + 2; j < lineText.length; j++) {
      if (lineText[j] === "\\" && j + 1 < lineText.length) {
        j++;
        continue;
      }
      if (lineText[j] === "]") {
        altEnd = j;
        break;
      }
    }

    if (altEnd === -1 || lineText[altEnd + 1] !== "(") {
      idx = bang + 2;
      continue;
    }

    const alt = lineText.slice(bang + 2, altEnd);
    let p = altEnd + 2;
    while (p < lineText.length && (lineText[p] === " " || lineText[p] === "\t")) {
      p++;
    }

    let src = "";
    let closeParen = -1;

    if (lineText[p] === "<") {
      const gt = lineText.indexOf(">", p + 1);
      if (gt !== -1) {
        src = lineText.slice(p + 1, gt).trim();
        const cp = lineText.indexOf(")", gt + 1);
        if (cp !== -1) {
          closeParen = cp;
        }
      }
    } else {
      let depth = 0;
      for (let k = p; k < lineText.length; k++) {
        const ch = lineText[k];
        if (ch === "\\" && k + 1 < lineText.length) {
          k++;
          continue;
        }
        if (ch === "(") {
          depth++;
        } else if (ch === ")") {
          if (depth > 0) {
            depth--;
          } else {
            closeParen = k;
            break;
          }
        }
      }
      if (closeParen !== -1) {
        src = stripTrailingImageTitle(lineText.slice(p, closeParen));
      }
    }

    if (closeParen !== -1 && src.length > 0) {
      const widthMatch = /^(\d{2,4})(?:x\d+)?$/.exec(alt.trim());
      results.push({
        fromOffset: bang,
        toOffset: closeParen + 1,
        rawText: lineText.slice(bang, closeParen + 1),
        syntaxKind: "markdown",
        alt,
        src,
        maxWidthPx: widthMatch ? Number(widthMatch[1]) : undefined,
      });
      idx = closeParen + 1;
    } else {
      idx = bang + 2;
    }
  }

  // 2. Obsidian image wiki-embeds `![[assets/foo.png]]` or `![[foo.png|500]]`
  WIKI_IMAGE_EMBED_RE.lastIndex = 0;
  let wm: RegExpExecArray | null;
  while ((wm = WIKI_IMAGE_EMBED_RE.exec(lineText)) !== null) {
    const target = wm[1].trim();
    if (!isImageTargetPath(target)) continue;
    const param = wm[2]?.trim() ?? "";
    const widthNum = /^\d{2,4}$/.test(param) ? Number(param) : undefined;
    results.push({
      fromOffset: wm.index,
      toOffset: wm.index + wm[0].length,
      rawText: wm[0],
      syntaxKind: "wiki",
      alt: target.split("/").pop() ?? target,
      src: target,
      maxWidthPx: widthNum,
    });
  }

  // 3. Inline HTML `<img src="..." alt="..." style="zoom:50%;" width="..." />`
  HTML_IMG_TAG_RE.lastIndex = 0;
  let hm: RegExpExecArray | null;
  while ((hm = HTML_IMG_TAG_RE.exec(lineText)) !== null) {
    const tagStr = hm[0];
    const src = hm[2].trim();
    if (!src) continue;
    const altMatch = /\balt=(["'])([^"']*)\1/i.exec(tagStr);
    const styleMatch = /\bstyle=(["'])([^"']*)\1/i.exec(tagStr);
    let zoomPercent: number | undefined;
    let maxWidthPx: number | undefined;

    if (styleMatch) {
      const styleStr = styleMatch[2];
      const zoomMatch = /\bzoom\s*:\s*(\d+(?:\.\d+)?)%/i.exec(styleStr);
      const stylePctWidth = /\bwidth\s*:\s*(\d+(?:\.\d+)?)%/i.exec(styleStr);
      const stylePxWidth = /\bwidth\s*:\s*(\d{2,4})px\b/i.exec(styleStr);
      if (zoomMatch) {
        zoomPercent = Number(zoomMatch[1]);
      } else if (stylePctWidth) {
        zoomPercent = Number(stylePctWidth[1]);
      } else if (stylePxWidth) {
        maxWidthPx = Number(stylePxWidth[1]);
      }
    }

    const widthAttr = /\bwidth=(["']?)(\d+(?:\.\d+)?)(%?)\1/i.exec(tagStr);
    if (widthAttr) {
      const num = Number(widthAttr[2]);
      if (widthAttr[3] === "%") {
        if (zoomPercent === undefined) zoomPercent = num;
      } else if (maxWidthPx === undefined && num >= 16) {
        maxWidthPx = num;
      }
    }

    results.push({
      fromOffset: hm.index,
      toOffset: hm.index + tagStr.length,
      rawText: tagStr,
      syntaxKind: "html",
      alt: altMatch?.[2] ?? "",
      src,
      maxWidthPx,
      zoomPercent,
    });
  }

  results.sort((a, b) => a.fromOffset - b.fromOffset);
  return results;
}

/**
 * Sort and filter decoration spans so two `Decoration.replace` ranges never overlap
 * (e.g. `**[[wikilink]]**` or `# **Heading**`), preventing CodeMirror 6 range exceptions.
 */
export function filterNonOverlappingReplaces<T>(
  items: ReplaceableSpan<T>[]
): ReplaceableSpan<T>[] {
  const sorted = items
    .slice()
    .sort((a, b) => a.from - b.from || Number(b.isReplace) - Number(a.isReplace) || b.to - a.to);
  const out: ReplaceableSpan<T>[] = [];
  let maxReplaceEnd = -1;

  for (const item of sorted) {
    if (item.isReplace) {
      if (item.from < maxReplaceEnd) {
        continue;
      }
      maxReplaceEnd = item.to;
    }
    out.push(item);
  }
  return out;
}
