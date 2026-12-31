/**
 * Lightweight, zero-dependency, lazy-loaded pure-SVG Mermaid renderer for Markia.
 *
 * Loaded strictly on-demand via dynamic `import("./mermaid-renderer.ts")` so cold start
 * (`< 0.5s`) and desktop binary size (`< 15 MB`) remain completely unaffected.
 *
 * Uses semantic CSS variables (`var(--bg-canvas)`, `var(--bg-sidebar)`, `var(--fg-primary)`,
 * `var(--fg-muted)`, `var(--accent)`, `var(--border-subtle)`) so theme & day/night switches
 * update diagrams instantaneously without re-rendering.
 */

export interface MermaidRenderResult {
  svg: string;
  diagramType: "flowchart" | "sequence" | "class" | "state" | "pie" | "unknown";
  error?: string;
}

function escapeXml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function splitLabelLines(raw: string): string[] {
  const unquoted = raw.trim().replace(/^"(.*)"$/, "$1");
  return unquoted
    .replace(/<br\s*\/?>/gi, "\n")
    .replace(/\\n/g, "\n")
    .split("\n")
    .map((s) => s.trim())
    .filter((s, idx, arr) => s.length > 0 || arr.length === 1);
}

function measureLinePx(line: string, fontSize = 12.5): number {
  let width = 0;
  for (const ch of line) {
    const code = ch.codePointAt(0) ?? 0;
    if (
      (code >= 0x2e80 && code <= 0x9fff) ||
      (code >= 0xf900 && code <= 0xfaff) ||
      (code >= 0xff00 && code <= 0xffef)
    ) {
      width += fontSize * 1.06;
    } else if (code > 0x7f) {
      width += fontSize * 0.9;
    } else if ("WM@%#".includes(ch)) {
      width += fontSize * 0.78;
    } else if ("il1|.,:;!()[]{}".includes(ch)) {
      width += fontSize * 0.38;
    } else {
      width += fontSize * 0.6;
    }
  }
  return Math.ceil(width);
}

function measureTextBlock(lines: string[], fontSize = 12.5, lineHeight = 18): { w: number; h: number } {
  let maxW = 0;
  for (const l of lines) {
    maxW = Math.max(maxW, measureLinePx(l, fontSize));
  }
  return {
    w: maxW,
    h: Math.max(lineHeight, lines.length * lineHeight),
  };
}

function svgDefs(uid: string): string {
  return `<defs>
    <marker id="${uid}-arrow" viewBox="0 0 10 10" refX="8.8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path d="M 1 1.5 L 9 5 L 1 8.5 z" fill="var(--fg-muted, #64748b)" />
    </marker>
    <marker id="${uid}-arrow-accent" viewBox="0 0 10 10" refX="8.8" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
      <path d="M 1 1.5 L 9 5 L 1 8.5 z" fill="var(--accent, #2563eb)" />
    </marker>
    <marker id="${uid}-arrow-open" viewBox="0 0 10 10" refX="8.8" refY="5" markerWidth="7.5" markerHeight="7.5" orient="auto-start-reverse">
      <path d="M 1.5 1.5 L 8.8 5 L 1.5 8.5" fill="none" stroke="var(--fg-muted, #64748b)" stroke-width="1.5" />
    </marker>
    <marker id="${uid}-uml-inherit" viewBox="0 0 12 12" refX="10.5" refY="6" markerWidth="8.5" markerHeight="8.5" orient="auto-start-reverse">
      <path d="M 1 1.5 L 10.5 6 L 1 10.5 z" fill="var(--bg-canvas, #ffffff)" stroke="var(--fg-muted, #64748b)" stroke-width="1.4" />
    </marker>
    <marker id="${uid}-uml-comp" viewBox="0 0 14 10" refX="13" refY="5" markerWidth="9.5" markerHeight="7" orient="auto-start-reverse">
      <path d="M 1 5 L 7 1 L 13 5 L 7 9 z" fill="var(--fg-muted, #64748b)" />
    </marker>
    <marker id="${uid}-uml-aggr" viewBox="0 0 14 10" refX="13" refY="5" markerWidth="9.5" markerHeight="7" orient="auto-start-reverse">
      <path d="M 1 5 L 7 1 L 13 5 L 7 9 z" fill="var(--bg-canvas, #ffffff)" stroke="var(--fg-muted, #64748b)" stroke-width="1.3" />
    </marker>
  </defs>`;
}

// ============================================================================
// 1. Flowchart / Graph / StateDiagram Renderer
// ============================================================================

type FlowDirection = "TD" | "LR" | "BT" | "RL";
type NodeShape =
  | "rect"
  | "round"
  | "stadium"
  | "subroutine"
  | "cylinder"
  | "circle"
  | "diamond"
  | "hexagon"
  | "parallelogram"
  | "start_dot"
  | "end_dot";

interface FlowNode {
  id: string;
  lines: string[];
  shape: NodeShape;
  subgraph?: string;
  w: number;
  h: number;
  rank: number;
  order: number;
  x: number;
  y: number;
}

interface FlowEdge {
  from: string;
  to: string;
  label: string;
  style: "solid" | "dashed" | "thick";
  arrowEnd: boolean;
  arrowStart: boolean;
}

function parseNodeToken(
  rawToken: string
): { id: string; label?: string; shape?: NodeShape } | null {
  const token = rawToken.trim();
  if (!token) return null;

  if (token === "[*]") {
    return { id: "__state_star__", label: "", shape: "start_dot" };
  }

  const patterns: Array<{ re: RegExp; shape: NodeShape }> = [
    { re: /^(.+?)\(\[([\s\S]+)\]\)$/, shape: "stadium" },
    { re: /^(.+?)\[\[([\s\S]+)\]\]$/, shape: "subroutine" },
    { re: /^(.+?)\[\(([\s\S]+)\)\]$/, shape: "cylinder" },
    { re: /^(.+?)\(\(([\s\S]+)\)\)$/, shape: "circle" },
    { re: /^(.+?)\{\{([\s\S]+)\}\}$/, shape: "hexagon" },
    { re: /^(.+?)\[\/([\s\S]+)\/\]$/, shape: "parallelogram" },
    { re: /^(.+?)\{([\s\S]+)\}$/, shape: "diamond" },
    { re: /^(.+?)\(([\s\S]+)\)$/, shape: "round" },
    { re: /^(.+?)\[([\s\S]+)\]$/, shape: "rect" },
  ];

  for (const { re, shape } of patterns) {
    const m = re.exec(token);
    if (m) {
      const id = m[1].trim();
      const label = m[2].trim();
      if (id) {
        return { id, label, shape };
      }
    }
  }

  return { id: token.replace(/^"(.*)"$/, "$1").trim() };
}

interface EdgeOperatorMatch {
  index: number;
  length: number;
  label: string;
  style: "solid" | "dashed" | "thick";
  arrowEnd: boolean;
  arrowStart: boolean;
}

function findFirstEdgeOperator(line: string): EdgeOperatorMatch | null {
  let depthSquare = 0;
  let depthRound = 0;
  let depthCurly = 0;
  let inQuote = false;

  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (ch === '"' && line[i - 1] !== "\\") {
      inQuote = !inQuote;
      continue;
    }
    if (inQuote) continue;
    if (ch === "[") depthSquare++;
    else if (ch === "]" && depthSquare > 0) depthSquare--;
    else if (ch === "(") depthRound++;
    else if (ch === ")" && depthRound > 0) depthRound--;
    else if (ch === "{") depthCurly++;
    else if (ch === "}" && depthCurly > 0) depthCurly--;

    if (depthSquare > 0 || depthRound > 0 || depthCurly > 0) continue;

    const rest = line.slice(i);

    // Labeled inline operators: `-- text -->`, `-. text .->`, `== text ==>`
    const inlineDash = /^--\s+([^-\n]+?)\s+-->/.exec(rest);
    if (inlineDash) {
      return {
        index: i,
        length: inlineDash[0].length,
        label: inlineDash[1].trim(),
        style: "solid",
        arrowEnd: true,
        arrowStart: false,
      };
    }
    const inlineDot = /^-\.\s*([^\n]+?)\s*\.->/.exec(rest);
    if (inlineDot) {
      return {
        index: i,
        length: inlineDot[0].length,
        label: inlineDot[1].trim(),
        style: "dashed",
        arrowEnd: true,
        arrowStart: false,
      };
    }
    const inlineThick = /^==\s+([^=\n]+?)\s+==>/.exec(rest);
    if (inlineThick) {
      return {
        index: i,
        length: inlineThick[0].length,
        label: inlineThick[1].trim(),
        style: "thick",
        arrowEnd: true,
        arrowStart: false,
      };
    }

    // Standard operators with optional `|label|`
    const opMatch =
      /^(<-->|-\.->|-\.-|==>|===|-->|---)(?:\|([^|]*)\|)?/.exec(rest);
    if (opMatch) {
      const op = opMatch[1];
      const label = (opMatch[2] ?? "").trim();
      return {
        index: i,
        length: opMatch[0].length,
        label,
        style: op.includes(".") ? "dashed" : op.startsWith("=") ? "thick" : "solid",
        arrowEnd: op.endsWith(">"),
        arrowStart: op.startsWith("<"),
      };
    }
  }
  return null;
}

function splitEdgeChain(
  line: string
): { segments: string[]; ops: Array<Omit<EdgeOperatorMatch, "index" | "length">> } | null {
  const segments: string[] = [];
  const ops: Array<Omit<EdgeOperatorMatch, "index" | "length">> = [];
  let cursor = line.trim();

  while (cursor.length > 0) {
    const found = findFirstEdgeOperator(cursor);
    if (!found) {
      segments.push(cursor.trim());
      break;
    }
    const left = cursor.slice(0, found.index).trim();
    if (!left) return null;
    segments.push(left);
    ops.push({
      label: found.label,
      style: found.style,
      arrowEnd: found.arrowEnd,
      arrowStart: found.arrowStart,
    });
    cursor = cursor.slice(found.index + found.length).trim();
  }

  return ops.length > 0 && segments.length === ops.length + 1 ? { segments, ops } : null;
}

function renderFlowchartSvg(
  rawLines: string[],
  direction: FlowDirection,
  isStateMode: boolean,
  uid: string
): string {
  const nodes = new Map<string, FlowNode>();
  const edges: FlowEdge[] = [];
  const subgraphStack: string[] = [];
  let starCounter = 0;

  const ensureNode = (
    rawToken: string,
    isTargetOfStar = false
  ): string[] => {
    const parts = rawToken
      .split(/\s+&\s+/)
      .map((s) => s.trim())
      .filter(Boolean);
    const ids: string[] = [];

    for (const part of parts) {
      const parsed = parseNodeToken(part);
      if (!parsed || !parsed.id) continue;
      let id = parsed.id;
      let shape = parsed.shape;
      if (id === "__state_star__") {
        id = isTargetOfStar ? `__end_${++starCounter}` : `__start_${++starCounter}`;
        shape = isTargetOfStar ? "end_dot" : "start_dot";
      }

      const existing = nodes.get(id);
      const nextLines =
        parsed.label !== undefined
          ? splitLabelLines(parsed.label)
          : existing?.lines ?? splitLabelLines(id);
      const nextShape = shape ?? existing?.shape ?? (isStateMode ? "round" : "rect");

      if (!existing) {
        nodes.set(id, {
          id,
          lines: nextLines,
          shape: nextShape,
          subgraph: subgraphStack[subgraphStack.length - 1],
          w: 0,
          h: 0,
          rank: 0,
          order: nodes.size,
          x: 0,
          y: 0,
        });
      } else {
        if (parsed.label !== undefined) existing.lines = nextLines;
        if (shape) existing.shape = shape;
      }
      ids.push(id);
    }
    return ids;
  };

  for (const raw of rawLines) {
    const line = raw.trim().replace(/;$/, "").trim();
    if (!line || line.startsWith("%%")) continue;
    if (/^(classDef|class|style|linkStyle|click|direction)\b/i.test(line)) continue;

    const subMatch = /^subgraph\s+(.+)$/i.exec(line);
    if (subMatch) {
      const rawSub = subMatch[1].trim();
      const bracketMatch = /^[^\[]+\[(.+)\]$/.exec(rawSub);
      subgraphStack.push((bracketMatch ? bracketMatch[1] : rawSub).replace(/^"(.*)"$/, "$1"));
      continue;
    }
    if (/^end$/i.test(line)) {
      subgraphStack.pop();
      continue;
    }

    if (isStateMode) {
      const stateAlias = /^state\s+"([^"]+)"\s+as\s+([A-Za-z0-9_]+)$/i.exec(line);
      if (stateAlias) {
        ensureNode(`${stateAlias[2]}(${stateAlias[1]})`);
        continue;
      }
      const stateTrans = /^(.+?)\s*-->\s*(.+?)(?:\s*:\s*(.+))?$/.exec(line);
      if (stateTrans) {
        const leftIds = ensureNode(stateTrans[1], false);
        const rightIds = ensureNode(stateTrans[2], true);
        const lbl = (stateTrans[3] ?? "").trim();
        for (const l of leftIds) {
          for (const r of rightIds) {
            edges.push({
              from: l,
              to: r,
              label: lbl,
              style: "solid",
              arrowEnd: true,
              arrowStart: false,
            });
          }
        }
        continue;
      }
    }

    const chain = splitEdgeChain(line);
    if (chain) {
      let prevIds = ensureNode(chain.segments[0], false);
      for (let i = 0; i < chain.ops.length; i++) {
        const nextIds = ensureNode(chain.segments[i + 1], true);
        const op = chain.ops[i];
        for (const fromId of prevIds) {
          for (const toId of nextIds) {
            edges.push({
              from: fromId,
              to: toId,
              label: op.label,
              style: op.style,
              arrowEnd: op.arrowEnd,
              arrowStart: op.arrowStart,
            });
          }
        }
        prevIds = nextIds;
      }
    } else {
      ensureNode(line, false);
    }
  }

  if (nodes.size === 0) {
    return renderFallbackCard("空白流程图");
  }

  // Measure every node
  for (const node of nodes.values()) {
    if (node.shape === "start_dot" || node.shape === "end_dot") {
      node.w = 22;
      node.h = 22;
      continue;
    }
    const { w, h } = measureTextBlock(node.lines, 12.5, 18);
    if (node.shape === "diamond") {
      node.w = Math.max(88, Math.round(w * 1.45 + 38));
      node.h = Math.max(54, Math.round(h * 1.4 + 26));
    } else if (node.shape === "circle") {
      const d = Math.max(52, Math.max(w + 26, h + 22));
      node.w = d;
      node.h = d;
    } else if (node.shape === "hexagon" || node.shape === "parallelogram") {
      node.w = Math.max(84, w + 40);
      node.h = Math.max(38, h + 18);
    } else if (node.shape === "cylinder") {
      node.w = Math.max(78, w + 30);
      node.h = Math.max(46, h + 26);
    } else {
      node.w = Math.max(74, w + 28);
      node.h = Math.max(36, h + 16);
    }
  }

  // Break cycles via DFS & assign ranks (longest path from sources)
  const adj = new Map<string, string[]>();
  const indeg = new Map<string, number>();
  for (const id of nodes.keys()) {
    adj.set(id, []);
    indeg.set(id, 0);
  }

  const visiting = new Set<string>();
  const visited = new Set<string>();
  const dagEdges: Array<[string, string]> = [];

  const rawAdj = new Map<string, string[]>();
  for (const id of nodes.keys()) rawAdj.set(id, []);
  for (const e of edges) {
    if (e.from !== e.to) {
      rawAdj.get(e.from)?.push(e.to);
    }
  }

  const backEdges = new Set<string>();
  const dfs = (u: string) => {
    visiting.add(u);
    visited.add(u);
    for (const v of rawAdj.get(u) ?? []) {
      if (visiting.has(v)) {
        backEdges.add(`${u}->${v}`);
      } else if (!visited.has(v)) {
        dfs(v);
      }
    }
    visiting.delete(u);
  };
  for (const id of nodes.keys()) {
    if (!visited.has(id)) dfs(id);
  }

  for (const e of edges) {
    if (e.from === e.to) continue;
    const key = `${e.from}->${e.to}`;
    if (backEdges.has(key)) continue;
    adj.get(e.from)?.push(e.to);
    indeg.set(e.to, (indeg.get(e.to) ?? 0) + 1);
    dagEdges.push([e.from, e.to]);
  }

  const queue: string[] = [];
  for (const [id, d] of indeg.entries()) {
    if (d === 0) queue.push(id);
  }
  while (queue.length > 0) {
    const u = queue.shift()!;
    const uRank = nodes.get(u)!.rank;
    for (const v of adj.get(u) ?? []) {
      const vn = nodes.get(v)!;
      if (uRank + 1 > vn.rank) vn.rank = uRank + 1;
      const nd = (indeg.get(v) ?? 1) - 1;
      indeg.set(v, nd);
      if (nd === 0) queue.push(v);
    }
  }

  let maxRank = 0;
  for (const n of nodes.values()) maxRank = Math.max(maxRank, n.rank);

  const layers: FlowNode[][] = Array.from({ length: maxRank + 1 }, () => []);
  for (const n of nodes.values()) {
    layers[n.rank].push(n);
  }

  // 3-pass barycenter crossing reduction
  const parentsOf = new Map<string, string[]>();
  for (const id of nodes.keys()) parentsOf.set(id, []);
  for (const [u, v] of dagEdges) parentsOf.get(v)?.push(u);

  for (let pass = 0; pass < 3; pass++) {
    for (let r = 1; r <= maxRank; r++) {
      layers[r].forEach((n, idx) => {
        const ps = parentsOf.get(n.id) ?? [];
        if (ps.length > 0) {
          const avg =
            ps.reduce((acc, pid) => acc + (nodes.get(pid)?.order ?? 0), 0) / ps.length;
          n.order = avg + idx * 0.001;
        }
      });
      layers[r].sort((a, b) => a.order - b.order);
      layers[r].forEach((n, i) => (n.order = i));
    }
  }

  const isHorizontal = direction === "LR" || direction === "RL";
  const maxEdgeLabelW = edges.reduce(
    (acc, e) => Math.max(acc, e.label ? measureLinePx(e.label, 11) + 18 : 0),
    0
  );
  const rankGap = Math.max(isHorizontal ? 64 : 54, Math.min(130, maxEdgeLabelW + 28));
  const siblingGap = isHorizontal ? 26 : 28;
  const pad = 24;

  // Compute layer primary thickness & secondary breadth
  const layerThickness: number[] = [];
  const layerBreadth: number[] = [];

  for (let r = 0; r <= maxRank; r++) {
    const group = layers[r];
    let thick = 0;
    let breadth = 0;
    group.forEach((n, i) => {
      const pSize = isHorizontal ? n.w : n.h;
      const sSize = isHorizontal ? n.h : n.w;
      thick = Math.max(thick, pSize);
      breadth += sSize + (i > 0 ? siblingGap : 0);
    });
    layerThickness.push(thick);
    layerBreadth.push(breadth);
  }

  const maxBreadth = Math.max(120, ...layerBreadth);
  const totalPrimary =
    layerThickness.reduce((a, b) => a + b, 0) + Math.max(0, maxRank) * rankGap;

  let cursorPrimary = pad;
  for (let idx = 0; idx <= maxRank; idx++) {
    const r =
      direction === "BT" || direction === "RL" ? maxRank - idx : idx;
    const group = layers[r];
    const thick = layerThickness[r];
    const breadth = layerBreadth[r];
    let cursorSecondary = pad + (maxBreadth - breadth) / 2;

    for (const n of group) {
      if (isHorizontal) {
        n.x = cursorPrimary + thick / 2;
        n.y = cursorSecondary + n.h / 2;
        cursorSecondary += n.h + siblingGap;
      } else {
        n.x = cursorSecondary + n.w / 2;
        n.y = cursorPrimary + thick / 2;
        cursorSecondary += n.w + siblingGap;
      }
    }
    cursorPrimary += thick + rankGap;
  }

  const totalW = Math.ceil((isHorizontal ? totalPrimary : maxBreadth) + pad * 2);
  const totalH = Math.ceil((isHorizontal ? maxBreadth : totalPrimary) + pad * 2);

  const svgParts: string[] = [];

  // Optional Subgraph background boxes
  const subGroups = new Map<string, FlowNode[]>();
  for (const n of nodes.values()) {
    if (n.subgraph) {
      const list = subGroups.get(n.subgraph) ?? [];
      list.push(n);
      subGroups.set(n.subgraph, list);
    }
  }
  for (const [title, list] of subGroups.entries()) {
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const n of list) {
      minX = Math.min(minX, n.x - n.w / 2 - 14);
      minY = Math.min(minY, n.y - n.h / 2 - 26);
      maxX = Math.max(maxX, n.x + n.w / 2 + 14);
      maxY = Math.max(maxY, n.y + n.h / 2 + 12);
    }
    svgParts.push(
      `<rect x="${minX}" y="${minY}" width="${maxX - minX}" height="${maxY - minY}" rx="8" fill="color-mix(in srgb, var(--accent) 5%, transparent)" stroke="var(--border-subtle, rgba(127,127,140,0.35))" stroke-dasharray="4 3" />`,
      `<text x="${minX + 10}" y="${minY + 16}" font-size="11" font-weight="600" fill="var(--fg-muted, #64748b)">${escapeXml(title)}</text>`
    );
  }

  // Edges
  const edgeLabelParts: string[] = [];
  for (const e of edges) {
    const u = nodes.get(e.from);
    const v = nodes.get(e.to);
    if (!u || !v) continue;

    const strokeWidth = e.style === "thick" ? "2.2" : "1.45";
    const dashAttr = e.style === "dashed" ? ` stroke-dasharray="5 4"` : "";
    const markerEnd = e.arrowEnd ? ` marker-end="url(#${uid}-arrow)"` : "";
    const markerStart = e.arrowStart ? ` marker-start="url(#${uid}-arrow)"` : "";

    let d = "";
    let lx = (u.x + v.x) / 2;
    let ly = (u.y + v.y) / 2;

    if (u.id === v.id) {
      const sx = u.x + u.w / 2;
      const sy = u.y - 6;
      const ex = u.x + u.w / 2;
      const ey = u.y + 6;
      d = `M ${sx} ${sy} C ${sx + 36} ${sy - 20}, ${ex + 36} ${ey + 20}, ${ex} ${ey}`;
      lx = sx + 36;
      ly = u.y;
    } else if (isHorizontal) {
      const forward = v.x >= u.x;
      const sx = forward ? u.x + u.w / 2 : u.x - u.w / 2;
      const sy = u.y;
      const ex = forward ? v.x - v.w / 2 : v.x + v.w / 2;
      const ey = v.y;
      const cx = (sx + ex) / 2;
      d = `M ${sx} ${sy} C ${cx} ${sy}, ${cx} ${ey}, ${ex} ${ey}`;
      lx = cx;
      ly = (sy + ey) / 2;
    } else {
      const downward = v.y >= u.y;
      const sx = u.x;
      const sy = downward ? u.y + u.h / 2 : u.y - u.h / 2;
      const ex = v.x;
      const ey = downward ? v.y - v.h / 2 : v.y + v.h / 2;
      const cy = (sy + ey) / 2;
      d = `M ${sx} ${sy} C ${sx} ${cy}, ${ex} ${cy}, ${ex} ${ey}`;
      lx = (sx + ex) / 2;
      ly = cy;
    }

    svgParts.push(
      `<path d="${d}" fill="none" stroke="var(--fg-muted, #64748b)" stroke-width="${strokeWidth}"${dashAttr}${markerStart}${markerEnd} />`
    );

    if (e.label) {
      const lw = measureLinePx(e.label, 11) + 12;
      const lh = 18;
      edgeLabelParts.push(
        `<rect x="${lx - lw / 2}" y="${ly - lh / 2}" width="${lw}" height="${lh}" rx="4" fill="var(--bg-canvas, #ffffff)" stroke="var(--border-subtle, rgba(127,127,140,0.3))" />`,
        `<text x="${lx}" y="${ly + 3.8}" text-anchor="middle" font-size="11" fill="var(--fg-muted, #64748b)">${escapeXml(e.label)}</text>`
      );
    }
  }
  svgParts.push(...edgeLabelParts);

  // Nodes
  for (const n of nodes.values()) {
    const left = n.x - n.w / 2;
    const top = n.y - n.h / 2;
    const fill = "var(--bg-sidebar, #f8fafc)";
    const stroke = "color-mix(in srgb, var(--accent, #2563eb) 42%, var(--border-subtle, #cbd5e1))";

    if (n.shape === "start_dot") {
      svgParts.push(`<circle cx="${n.x}" cy="${n.y}" r="8" fill="var(--fg-primary, #1e293b)" />`);
      continue;
    }
    if (n.shape === "end_dot") {
      svgParts.push(
        `<circle cx="${n.x}" cy="${n.y}" r="9.5" fill="none" stroke="var(--fg-primary, #1e293b)" stroke-width="1.8" />`,
        `<circle cx="${n.x}" cy="${n.y}" r="5.5" fill="var(--fg-primary, #1e293b)" />`
      );
      continue;
    }
    if (n.shape === "diamond") {
      const pts = `${n.x},${top} ${left + n.w},${n.y} ${n.x},${top + n.h} ${left},${n.y}`;
      svgParts.push(
        `<polygon points="${pts}" fill="color-mix(in srgb, var(--accent) 10%, var(--bg-canvas))" stroke="${stroke}" stroke-width="1.4" />`
      );
    } else if (n.shape === "hexagon") {
      const inset = 13;
      const pts = `${left + inset},${top} ${left + n.w - inset},${top} ${left + n.w},${n.y} ${left + n.w - inset},${top + n.h} ${left + inset},${top + n.h} ${left},${n.y}`;
      svgParts.push(`<polygon points="${pts}" fill="${fill}" stroke="${stroke}" stroke-width="1.35" />`);
    } else if (n.shape === "parallelogram") {
      const sk = 12;
      const pts = `${left + sk},${top} ${left + n.w},${top} ${left + n.w - sk},${top + n.h} ${left},${top + n.h}`;
      svgParts.push(`<polygon points="${pts}" fill="${fill}" stroke="${stroke}" stroke-width="1.35" />`);
    } else if (n.shape === "circle") {
      svgParts.push(
        `<circle cx="${n.x}" cy="${n.y}" r="${n.w / 2}" fill="${fill}" stroke="${stroke}" stroke-width="1.35" />`
      );
    } else if (n.shape === "cylinder") {
      const ry = 6;
      svgParts.push(
        `<path d="M ${left} ${top + ry} L ${left} ${top + n.h - ry} A ${n.w / 2} ${ry} 0 0 0 ${left + n.w} ${top + n.h - ry} L ${left + n.w} ${top + ry} Z" fill="${fill}" stroke="${stroke}" stroke-width="1.35" />`,
        `<ellipse cx="${n.x}" cy="${top + ry}" rx="${n.w / 2}" ry="${ry}" fill="${fill}" stroke="${stroke}" stroke-width="1.35" />`
      );
    } else if (n.shape === "subroutine") {
      svgParts.push(
        `<rect x="${left}" y="${top}" width="${n.w}" height="${n.h}" rx="4" fill="${fill}" stroke="${stroke}" stroke-width="1.35" />`,
        `<line x1="${left + 7}" y1="${top}" x2="${left + 7}" y2="${top + n.h}" stroke="${stroke}" stroke-width="1.2" />`,
        `<line x1="${left + n.w - 7}" y1="${top}" x2="${left + n.w - 7}" y2="${top + n.h}" stroke="${stroke}" stroke-width="1.2" />`
      );
    } else {
      const rx = n.shape === "stadium" ? Math.round(n.h / 2) : n.shape === "round" ? 10 : 6;
      svgParts.push(
        `<rect x="${left}" y="${top}" width="${n.w}" height="${n.h}" rx="${rx}" fill="${fill}" stroke="${stroke}" stroke-width="1.35" />`
      );
    }

    const lineH = 17;
    const blockH = n.lines.length * lineH;
    const startY = n.y - blockH / 2 + 12.5;
    n.lines.forEach((lineStr, idx) => {
      svgParts.push(
        `<text x="${n.x}" y="${startY + idx * lineH}" text-anchor="middle" font-size="12.5" fill="var(--fg-primary, #0f172a)">${escapeXml(lineStr)}</text>`
      );
    });
  }

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${totalW} ${totalH}" width="${totalW}" style="max-width:100%;height:auto;font-family:var(--font-sans,sans-serif);">
    ${svgDefs(uid)}
    ${svgParts.join("\n")}
  </svg>`;
}

// ============================================================================
// 2. Sequence Diagram Renderer (`sequenceDiagram`)
// ============================================================================

interface SeqParticipant {
  id: string;
  lines: string[];
  isActor: boolean;
  boxW: number;
  boxH: number;
  x: number;
}

type SeqEvent =
  | {
      kind: "msg";
      from: string;
      to: string;
      text: string;
      dashed: boolean;
      openHead: boolean;
    }
  | {
      kind: "note";
      pos: "left" | "right" | "over";
      actors: [string, string];
      lines: string[];
    }
  | { kind: "frame_start"; frameKind: string; label: string; depth: number }
  | { kind: "frame_divider"; label: string; depth: number }
  | { kind: "frame_end"; depth: number };

function renderSequenceSvg(rawLines: string[], uid: string): string {
  const participants = new Map<string, SeqParticipant>();
  const events: SeqEvent[] = [];
  let frameDepth = 0;
  let autoNum = false;
  let msgSeq = 0;

  const ensureActor = (id: string, label?: string, isActor = false) => {
    const cleanId = id.trim();
    if (!cleanId) return;
    const existing = participants.get(cleanId);
    if (!existing) {
      const lines = splitLabelLines(label ?? cleanId);
      const { w, h } = measureTextBlock(lines, 12.5, 17);
      participants.set(cleanId, {
        id: cleanId,
        lines,
        isActor,
        boxW: Math.max(92, w + 26),
        boxH: Math.max(38, h + 16),
        x: 0,
      });
    } else if (label) {
      existing.lines = splitLabelLines(label);
      const { w, h } = measureTextBlock(existing.lines, 12.5, 17);
      existing.boxW = Math.max(92, w + 26);
      existing.boxH = Math.max(38, h + 16);
    }
  };

  for (const raw of rawLines) {
    const line = raw.trim();
    if (!line || line.startsWith("%%")) continue;
    if (/^autonumber\b/i.test(line)) {
      autoNum = true;
      continue;
    }
    if (/^(activate|deactivate)\b/i.test(line)) continue;

    const partMatch = /^(participant|actor)\s+([^\s]+?)(?:\s+as\s+(.+))?$/i.exec(line);
    if (partMatch) {
      ensureActor(
        partMatch[2],
        partMatch[3]?.trim(),
        partMatch[1].toLowerCase() === "actor"
      );
      continue;
    }

    const noteMatch =
      /^Note\s+(left of|right of|over)\s+([^:]+):\s*(.+)$/i.exec(line);
    if (noteMatch) {
      const modeRaw = noteMatch[1].toLowerCase();
      const pos: "left" | "right" | "over" = modeRaw.startsWith("left")
        ? "left"
        : modeRaw.startsWith("right")
          ? "right"
          : "over";
      const actorTokens = noteMatch[2]
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      const a1 = actorTokens[0] ?? "";
      const a2 = actorTokens[1] ?? a1;
      ensureActor(a1);
      ensureActor(a2);
      events.push({
        kind: "note",
        pos,
        actors: [a1, a2],
        lines: splitLabelLines(noteMatch[3]),
      });
      continue;
    }

    const frameOpen = /^(loop|alt|opt|par|critical|rect)\b(.*)$/i.exec(line);
    if (frameOpen) {
      frameDepth++;
      events.push({
        kind: "frame_start",
        frameKind: frameOpen[1].toUpperCase(),
        label: frameOpen[2].trim(),
        depth: frameDepth,
      });
      continue;
    }

    const frameMid = /^(else|and|option)\b(.*)$/i.exec(line);
    if (frameMid && frameDepth > 0) {
      events.push({
        kind: "frame_divider",
        label: frameMid[2].trim() || frameMid[1].toLowerCase(),
        depth: frameDepth,
      });
      continue;
    }

    if (/^end$/i.test(line) && frameDepth > 0) {
      events.push({ kind: "frame_end", depth: frameDepth });
      frameDepth--;
      continue;
    }

    const msgMatch =
      /^([^-:\s]+)\s*(-->>|->>|-->|->|--x|-x|--\)|-\))\s*([+-]?[^-:\s]+)\s*:\s*(.*)$/.exec(
        line
      );
    if (msgMatch) {
      const from = msgMatch[1].trim();
      const arrow = msgMatch[2];
      const to = msgMatch[3].replace(/^[+-]/, "").trim();
      ensureActor(from);
      ensureActor(to);
      msgSeq++;
      const text = autoNum ? `${msgSeq}. ${msgMatch[4].trim()}` : msgMatch[4].trim();
      events.push({
        kind: "msg",
        from,
        to,
        text,
        dashed: arrow.startsWith("--"),
        openHead: !arrow.includes(">>") && !arrow.endsWith("x"),
      });
    }
  }

  const actorList = Array.from(participants.values());
  if (actorList.length === 0) {
    return renderFallbackCard("空白时序图");
  }

  // Ensure adjacent actors have enough horizontal distance for message labels
  const minGap = new Array<number>(Math.max(0, actorList.length - 1)).fill(40);
  const actorIndex = new Map<string, number>();
  actorList.forEach((a, idx) => {
    minGap[idx] = Math.max(minGap[idx] ?? 0, a.boxW / 2 + (actorList[idx + 1]?.boxW ?? 0) / 2 + 28);
    actorIndex.set(a.id, idx);
  });

  for (const ev of events) {
    if (ev.kind === "msg" && ev.from !== ev.to) {
      const i1 = actorIndex.get(ev.from) ?? 0;
      const i2 = actorIndex.get(ev.to) ?? 0;
      const lo = Math.min(i1, i2);
      const hi = Math.max(i1, i2);
      const needed = measureLinePx(ev.text, 11.5) + 34;
      if (hi === lo + 1) {
        minGap[lo] = Math.max(minGap[lo], Math.min(260, needed));
      }
    }
  }

  let leftMargin = 28;
  let rightExtra = 28;
  for (const ev of events) {
    if (ev.kind === "note") {
      const { w } = measureTextBlock(ev.lines, 11.5, 16);
      const noteW = w + 22;
      if (ev.pos === "left" && actorIndex.get(ev.actors[0]) === 0) {
        leftMargin = Math.max(leftMargin, noteW + 18);
      }
      if (ev.pos === "right" && actorIndex.get(ev.actors[0]) === actorList.length - 1) {
        rightExtra = Math.max(rightExtra, noteW + 24);
      }
    }
    if (ev.kind === "msg" && ev.from === ev.to && actorIndex.get(ev.from) === actorList.length - 1) {
      rightExtra = Math.max(rightExtra, measureLinePx(ev.text, 11.5) + 70);
    }
  }

  actorList[0].x = leftMargin + actorList[0].boxW / 2;
  for (let i = 1; i < actorList.length; i++) {
    actorList[i].x = actorList[i - 1].x + minGap[i - 1];
  }

  const maxHeaderH = Math.max(...actorList.map((a) => a.boxH));
  const topPad = 20;
  let curY = topPad + maxHeaderH + 22;

  const bodyParts: string[] = [];
  const openFrames: Array<{
    frameKind: string;
    label: string;
    startY: number;
    depth: number;
    dividers: Array<{ y: number; label: string }>;
  }> = [];

  for (const ev of events) {
    if (ev.kind === "frame_start") {
      openFrames.push({
        frameKind: ev.frameKind,
        label: ev.label,
        startY: curY - 8,
        depth: ev.depth,
        dividers: [],
      });
      curY += 26;
    } else if (ev.kind === "frame_divider") {
      const topFrame = openFrames[openFrames.length - 1];
      if (topFrame) {
        topFrame.dividers.push({ y: curY, label: ev.label });
      }
      curY += 24;
    } else if (ev.kind === "frame_end") {
      const frame = openFrames.pop();
      if (frame) {
        const inset = (frame.depth - 1) * 10;
        const fx = actorList[0].x - actorList[0].boxW / 2 - 14 + inset;
        const fw =
          actorList[actorList.length - 1].x +
          actorList[actorList.length - 1].boxW / 2 +
          14 -
          inset -
          fx;
        const fh = Math.max(32, curY - frame.startY + 4);
        const tagW = measureLinePx(frame.frameKind, 10) + 18;
        bodyParts.unshift(
          `<g>
            <rect x="${fx}" y="${frame.startY}" width="${fw}" height="${fh}" rx="5" fill="color-mix(in srgb, var(--accent) 3.5%, transparent)" stroke="var(--border-subtle, rgba(127,127,140,0.4))" stroke-width="1.2" />
            <path d="M ${fx} ${frame.startY} H ${fx + tagW} V ${frame.startY + 14} L ${fx + tagW - 6} ${frame.startY + 19} H ${fx} Z" fill="var(--bg-sidebar, #f1f5f9)" stroke="var(--border-subtle, rgba(127,127,140,0.4))" stroke-width="1.1" />
            <text x="${fx + 6}" y="${frame.startY + 13}" font-size="10" font-weight="700" fill="var(--fg-muted, #64748b)">${escapeXml(frame.frameKind)}</text>
            ${frame.label ? `<text x="${fx + tagW + 8}" y="${frame.startY + 14}" font-size="11" font-weight="600" fill="var(--fg-primary, #1e293b)">[${escapeXml(frame.label)}]</text>` : ""}
            ${frame.dividers
              .map(
                (d) =>
                  `<line x1="${fx}" y1="${d.y - 4}" x2="${fx + fw}" y2="${d.y - 4}" stroke="var(--border-subtle, rgba(127,127,140,0.45))" stroke-dasharray="4 3" />` +
                  `<text x="${fx + 10}" y="${d.y + 11}" font-size="10.5" font-weight="600" fill="var(--fg-muted, #64748b)">[${escapeXml(d.label)}]</text>`
              )
              .join("")}
          </g>`
        );
      }
      curY += 12;
    } else if (ev.kind === "note") {
      const a1 = participants.get(ev.actors[0])!;
      const a2 = participants.get(ev.actors[1])!;
      const { w, h } = measureTextBlock(ev.lines, 11.5, 16);
      const nw = Math.max(96, w + 22);
      const nh = h + 14;
      let nx = (a1.x + a2.x) / 2 - nw / 2;
      if (ev.pos === "left") {
        nx = a1.x - a1.boxW / 2 - nw - 10;
      } else if (ev.pos === "right") {
        nx = a1.x + a1.boxW / 2 + 10;
      } else if (a1.id !== a2.id) {
        const spanW = Math.abs(a2.x - a1.x) + 60;
        const finalW = Math.max(nw, spanW);
        nx = (a1.x + a2.x) / 2 - finalW / 2;
        bodyParts.push(
          `<rect x="${nx}" y="${curY}" width="${finalW}" height="${nh}" rx="4" fill="color-mix(in srgb, #f59e0b 14%, var(--bg-canvas, #fffbeb))" stroke="color-mix(in srgb, #f59e0b 45%, var(--border-subtle))" />`
        );
        ev.lines.forEach((ln, idx) => {
          bodyParts.push(
            `<text x="${nx + finalW / 2}" y="${curY + 18 + idx * 16}" text-anchor="middle" font-size="11.5" fill="var(--fg-primary, #1e293b)">${escapeXml(ln)}</text>`
          );
        });
        curY += nh + 16;
        continue;
      }

      bodyParts.push(
        `<rect x="${nx}" y="${curY}" width="${nw}" height="${nh}" rx="4" fill="color-mix(in srgb, #f59e0b 14%, var(--bg-canvas, #fffbeb))" stroke="color-mix(in srgb, #f59e0b 45%, var(--border-subtle))" />`
      );
      ev.lines.forEach((ln, idx) => {
        bodyParts.push(
          `<text x="${nx + nw / 2}" y="${curY + 18 + idx * 16}" text-anchor="middle" font-size="11.5" fill="var(--fg-primary, #1e293b)">${escapeXml(ln)}</text>`
        );
      });
      curY += nh + 16;
    } else if (ev.kind === "msg") {
      const u = participants.get(ev.from)!;
      const v = participants.get(ev.to)!;
      const dashAttr = ev.dashed ? ` stroke-dasharray="5 3.5"` : "";
      const marker = ev.openHead ? `${uid}-arrow-open` : `${uid}-arrow-accent`;

      if (u.id === v.id) {
        const y1 = curY + 10;
        const y2 = curY + 32;
        bodyParts.push(
          `<text x="${u.x + 10}" y="${curY + 4}" font-size="11.5" fill="var(--fg-primary, #0f172a)">${escapeXml(ev.text)}</text>`,
          `<path d="M ${u.x} ${y1} H ${u.x + 36} V ${y2} H ${u.x + 3}" fill="none" stroke="var(--accent, #2563eb)" stroke-width="1.45"${dashAttr} marker-end="url(#${marker})" />`
        );
        curY += 46;
      } else {
        const y = curY + 14;
        const midX = (u.x + v.x) / 2;
        bodyParts.push(
          `<text x="${midX}" y="${y - 6}" text-anchor="middle" font-size="11.5" fill="var(--fg-primary, #0f172a)">${escapeXml(ev.text)}</text>`,
          `<line x1="${u.x}" y1="${y}" x2="${v.x}" y2="${y}" stroke="var(--accent, #2563eb)" stroke-width="1.45"${dashAttr} marker-end="url(#${marker})" />`
        );
        curY += 36;
      }
    }
  }

  const footerTop = curY + 10;
  const totalH = Math.ceil(footerTop + maxHeaderH + 20);
  const lastActor = actorList[actorList.length - 1];
  const totalW = Math.ceil(lastActor.x + lastActor.boxW / 2 + rightExtra);

  const lifelinesAndBoxes: string[] = [];
  for (const a of actorList) {
    const bx = a.x - a.boxW / 2;
    const stroke = "color-mix(in srgb, var(--accent, #2563eb) 42%, var(--border-subtle, #cbd5e1))";
    lifelinesAndBoxes.push(
      `<line x1="${a.x}" y1="${topPad + a.boxH}" x2="${a.x}" y2="${footerTop}" stroke="var(--border-subtle, rgba(127,127,140,0.45))" stroke-width="1.2" stroke-dasharray="4 4" />`,
      `<rect x="${bx}" y="${topPad}" width="${a.boxW}" height="${a.boxH}" rx="6" fill="var(--bg-sidebar, #f8fafc)" stroke="${stroke}" stroke-width="1.4" />`,
      `<rect x="${bx}" y="${footerTop}" width="${a.boxW}" height="${a.boxH}" rx="6" fill="var(--bg-sidebar, #f8fafc)" stroke="${stroke}" stroke-width="1.2" opacity="0.88" />`
    );
    const startTop = topPad + a.boxH / 2 - (a.lines.length * 16) / 2 + 12;
    const startBot = footerTop + a.boxH / 2 - (a.lines.length * 16) / 2 + 12;
    a.lines.forEach((ln, idx) => {
      lifelinesAndBoxes.push(
        `<text x="${a.x}" y="${startTop + idx * 16}" text-anchor="middle" font-size="12" font-weight="600" fill="var(--fg-primary, #0f172a)">${escapeXml(ln)}</text>`,
        `<text x="${a.x}" y="${startBot + idx * 16}" text-anchor="middle" font-size="11.5" font-weight="500" fill="var(--fg-muted, #64748b)">${escapeXml(ln)}</text>`
      );
    });
  }

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${totalW} ${totalH}" width="${totalW}" style="max-width:100%;height:auto;font-family:var(--font-sans,sans-serif);">
    ${svgDefs(uid)}
    ${lifelinesAndBoxes.join("\n")}
    ${bodyParts.join("\n")}
  </svg>`;
}

// ============================================================================
// 3. Class Diagram Renderer (`classDiagram`)
// ============================================================================

interface UmlClassNode {
  name: string;
  stereotype?: string;
  fields: string[];
  methods: string[];
  w: number;
  h: number;
  rank: number;
  x: number;
  y: number;
}

interface UmlRelation {
  from: string;
  to: string;
  fromCard: string;
  toCard: string;
  op: string;
  label: string;
}

function renderClassDiagramSvg(rawLines: string[], uid: string): string {
  const classes = new Map<string, UmlClassNode>();
  const relations: UmlRelation[] = [];
  let activeClass: UmlClassNode | null = null;

  const ensureClass = (rawName: string): UmlClassNode => {
    const name = rawName.trim().replace(/^"(.*)"$/, "$1");
    let c = classes.get(name);
    if (!c) {
      c = { name, fields: [], methods: [], w: 0, h: 0, rank: 0, x: 0, y: 0 };
      classes.set(name, c);
    }
    return c;
  };

  const addMember = (cls: UmlClassNode, member: string) => {
    const m = member.trim();
    if (!m) return;
    const stereo = /^<<(.+)>>$/.exec(m);
    if (stereo) {
      cls.stereotype = stereo[1].trim();
      return;
    }
    if (m.includes("(") && m.includes(")")) {
      cls.methods.push(m);
    } else {
      cls.fields.push(m);
    }
  };

  for (const raw of rawLines) {
    const line = raw.trim();
    if (!line || line.startsWith("%%")) continue;

    if (activeClass) {
      if (line === "}") {
        activeClass = null;
      } else {
        addMember(activeClass, line);
      }
      continue;
    }

    const openBlock = /^class\s+([A-Za-z0-9_~<>]+)\s*\{\s*$/.exec(line);
    if (openBlock) {
      activeClass = ensureClass(openBlock[1]);
      continue;
    }

    const singleClass = /^class\s+([A-Za-z0-9_~<>]+)$/.exec(line);
    if (singleClass) {
      ensureClass(singleClass[1]);
      continue;
    }

    const relMatch =
      /^([A-Za-z0-9_]+)(?:\s+"([^"]*)")?\s*(<\|\.\.|\.\.\|>|<\|--|--\|>|\*--|--\*|o--|--o|<--|-->|<\.\.|\.\.>|--|\.\.)\s*(?:"([^"]*)"\s+)?([A-Za-z0-9_]+)(?:\s*:\s*(.+))?$/.exec(
        line
      );
    if (relMatch) {
      ensureClass(relMatch[1]);
      ensureClass(relMatch[5]);
      relations.push({
        from: relMatch[1],
        fromCard: (relMatch[2] ?? "").trim(),
        op: relMatch[3],
        toCard: (relMatch[4] ?? "").trim(),
        to: relMatch[5],
        label: (relMatch[6] ?? "").trim(),
      });
      continue;
    }

    const inlineMember = /^([A-Za-z0-9_]+)\s*:\s*(.+)$/.exec(line);
    if (inlineMember) {
      addMember(ensureClass(inlineMember[1]), inlineMember[2]);
    }
  }

  const list = Array.from(classes.values());
  if (list.length === 0) {
    return renderFallbackCard("空白类图");
  }

  for (const c of list) {
    const headerW = Math.max(
      measureLinePx(c.name, 13),
      c.stereotype ? measureLinePx(`«${c.stereotype}»`, 10.5) : 0
    );
    const fieldW = c.fields.reduce((a, f) => Math.max(a, measureLinePx(f, 11.5)), 0);
    const methodW = c.methods.reduce((a, m) => Math.max(a, measureLinePx(m, 11.5)), 0);
    c.w = Math.max(146, Math.max(headerW, fieldW, methodW) + 28);

    const headerH = c.stereotype ? 44 : 30;
    const fieldsH = c.fields.length > 0 ? c.fields.length * 17 + 10 : 0;
    const methodsH = c.methods.length > 0 ? c.methods.length * 17 + 10 : 0;
    c.h = Math.max(40, headerH + fieldsH + methodsH + (fieldsH === 0 && methodsH === 0 ? 6 : 0));
  }

  // Assign ranks from relations & wrap overly wide ranks into balanced rows (max 4 columns per row)
  const adj = new Map<string, string[]>();
  const indeg = new Map<string, number>();
  for (const c of list) {
    adj.set(c.name, []);
    indeg.set(c.name, 0);
  }
  for (const r of relations) {
    if (r.from !== r.to) {
      adj.get(r.from)?.push(r.to);
      indeg.set(r.to, (indeg.get(r.to) ?? 0) + 1);
    }
  }
  const q: string[] = [];
  for (const [k, d] of indeg.entries()) if (d === 0) q.push(k);
  const visited = new Set<string>();
  while (q.length > 0) {
    const u = q.shift()!;
    visited.add(u);
    const ur = classes.get(u)!.rank;
    for (const v of adj.get(u) ?? []) {
      const vc = classes.get(v)!;
      if (!visited.has(v)) {
        vc.rank = Math.min(6, Math.max(vc.rank, ur + 1));
      }
      const nd = (indeg.get(v) ?? 1) - 1;
      indeg.set(v, nd);
      if (nd === 0) q.push(v);
    }
  }

  const rawBuckets = new Map<number, UmlClassNode[]>();
  for (const c of list) {
    const b = rawBuckets.get(c.rank) ?? [];
    b.push(c);
    rawBuckets.set(c.rank, b);
  }
  const sortedRanks = Array.from(rawBuckets.keys()).sort((a, b) => a - b);
  const rows: UmlClassNode[][] = [];
  const maxCols = 4;
  for (const r of sortedRanks) {
    const group = rawBuckets.get(r)!;
    for (let i = 0; i < group.length; i += maxCols) {
      rows.push(group.slice(i, i + maxCols));
    }
  }

  const colGap = 42;
  const rowGap = 54;
  const pad = 26;
  const rowWidths = rows.map(
    (row) => row.reduce((a, c) => a + c.w, 0) + Math.max(0, row.length - 1) * colGap
  );
  const maxRowW = Math.max(200, ...rowWidths);

  let curY = pad;
  rows.forEach((row, rIdx) => {
    const rowH = Math.max(...row.map((c) => c.h));
    let curX = pad + (maxRowW - rowWidths[rIdx]) / 2;
    for (const c of row) {
      c.x = curX + c.w / 2;
      c.y = curY + rowH / 2;
      curX += c.w + colGap;
    }
    curY += rowH + rowGap;
  });

  const totalW = Math.ceil(maxRowW + pad * 2);
  const totalH = Math.ceil(curY - rowGap + pad);

  const svgParts: string[] = [];

  // Relations
  for (const r of relations) {
    const u = classes.get(r.from);
    const v = classes.get(r.to);
    if (!u || !v || u === v) continue;

    const dy = v.y - u.y;
    const dx = v.x - u.x;
    let sx = u.x;
    let sy = u.y;
    let ex = v.x;
    let ey = v.y;

    if (Math.abs(dy) > (u.h + v.h) / 2) {
      sy = dy > 0 ? u.y + u.h / 2 : u.y - u.h / 2;
      ey = dy > 0 ? v.y - v.h / 2 : v.y + v.h / 2;
    } else {
      sx = dx > 0 ? u.x + u.w / 2 : u.x - u.w / 2;
      ex = dx > 0 ? v.x - v.w / 2 : v.x + v.w / 2;
    }

    const dashed = r.op.includes("..") ? ` stroke-dasharray="5 4"` : "";
    let mStart = "";
    let mEnd = "";
    if (r.op.startsWith("<|")) mStart = ` marker-start="url(#${uid}-uml-inherit)"`;
    else if (r.op.startsWith("*")) mStart = ` marker-start="url(#${uid}-uml-comp)"`;
    else if (r.op.startsWith("o")) mStart = ` marker-start="url(#${uid}-uml-aggr)"`;
    else if (r.op.startsWith("<")) mStart = ` marker-start="url(#${uid}-arrow)"`;

    if (r.op.endsWith("|>")) mEnd = ` marker-end="url(#${uid}-uml-inherit)"`;
    else if (r.op.endsWith("*")) mEnd = ` marker-end="url(#${uid}-uml-comp)"`;
    else if (r.op.endsWith("o")) mEnd = ` marker-end="url(#${uid}-uml-aggr)"`;
    else if (r.op.endsWith(">")) mEnd = ` marker-end="url(#${uid}-arrow)"`;

    const midY = (sy + ey) / 2;
    const d =
      Math.abs(dy) > (u.h + v.h) / 2
        ? `M ${sx} ${sy} C ${sx} ${midY}, ${ex} ${midY}, ${ex} ${ey}`
        : `M ${sx} ${sy} L ${ex} ${ey}`;

    svgParts.push(
      `<path d="${d}" fill="none" stroke="var(--fg-muted, #64748b)" stroke-width="1.35"${dashed}${mStart}${mEnd} />`
    );

    if (r.fromCard) {
      const cx = sx + (ex - sx) * 0.14 + 8;
      const cy = sy + (ey - sy) * 0.14;
      svgParts.push(
        `<text x="${cx}" y="${cy}" font-size="10.5" fill="var(--fg-muted, #64748b)">${escapeXml(r.fromCard)}</text>`
      );
    }
    if (r.toCard) {
      const cx = sx + (ex - sx) * 0.84 - 8;
      const cy = sy + (ey - sy) * 0.84;
      svgParts.push(
        `<text x="${cx}" y="${cy}" font-size="10.5" fill="var(--fg-muted, #64748b)">${escapeXml(r.toCard)}</text>`
      );
    }
    if (r.label) {
      svgParts.push(
        `<text x="${(sx + ex) / 2}" y="${(sy + ey) / 2 - 4}" text-anchor="middle" font-size="10.5" fill="var(--fg-muted, #64748b)">${escapeXml(r.label)}</text>`
      );
    }
  }

  // Class boxes
  for (const c of list) {
    const left = c.x - c.w / 2;
    const top = c.y - c.h / 2;
    const headerH = c.stereotype ? 44 : 30;
    const stroke = "color-mix(in srgb, var(--accent, #2563eb) 42%, var(--border-subtle, #cbd5e1))";

    svgParts.push(
      `<rect x="${left}" y="${top}" width="${c.w}" height="${c.h}" rx="6" fill="var(--bg-canvas, #ffffff)" stroke="${stroke}" stroke-width="1.4" />`,
      `<path d="M ${left} ${top + 6} Q ${left} ${top} ${left + 6} ${top} H ${left + c.w - 6} Q ${left + c.w} ${top} ${left + c.w} ${top + 6} V ${top + headerH} H ${left} Z" fill="var(--bg-sidebar, #f8fafc)" />`,
      `<line x1="${left}" y1="${top + headerH}" x2="${left + c.w}" y2="${top + headerH}" stroke="${stroke}" stroke-width="1.1" />`
    );

    if (c.stereotype) {
      svgParts.push(
        `<text x="${c.x}" y="${top + 15}" text-anchor="middle" font-size="10" font-style="italic" fill="var(--fg-muted, #64748b)">«${escapeXml(c.stereotype)}»</text>`,
        `<text x="${c.x}" y="${top + 33}" text-anchor="middle" font-size="12.5" font-weight="700" fill="var(--fg-primary, #0f172a)">${escapeXml(c.name)}</text>`
      );
    } else {
      svgParts.push(
        `<text x="${c.x}" y="${top + 20}" text-anchor="middle" font-size="12.5" font-weight="700" fill="var(--fg-primary, #0f172a)">${escapeXml(c.name)}</text>`
      );
    }

    let yCursor = top + headerH;
    if (c.fields.length > 0) {
      c.fields.forEach((f, idx) => {
        svgParts.push(
          `<text x="${left + 11}" y="${yCursor + 17 + idx * 17}" font-family="var(--font-mono, monospace)" font-size="11" fill="var(--fg-primary, #1e293b)">${escapeXml(f)}</text>`
        );
      });
      yCursor += c.fields.length * 17 + 10;
    }

    if (c.methods.length > 0) {
      if (c.fields.length > 0) {
        svgParts.push(
          `<line x1="${left}" y1="${yCursor}" x2="${left + c.w}" y2="${yCursor}" stroke="var(--border-subtle, rgba(127,127,140,0.35))" stroke-width="1" />`
        );
      }
      c.methods.forEach((m, idx) => {
        svgParts.push(
          `<text x="${left + 11}" y="${yCursor + 17 + idx * 17}" font-family="var(--font-mono, monospace)" font-size="11" fill="var(--fg-primary, #1e293b)">${escapeXml(m)}</text>`
        );
      });
    }
  }

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${totalW} ${totalH}" width="${totalW}" style="max-width:100%;height:auto;font-family:var(--font-sans,sans-serif);">
    ${svgDefs(uid)}
    ${svgParts.join("\n")}
  </svg>`;
}

// ============================================================================
// 4. Pie Chart Renderer (`pie`)
// ============================================================================

const PIE_PALETTE = [
  "#3b82f6",
  "#10b981",
  "#f59e0b",
  "#8b5cf6",
  "#ec4899",
  "#06b6d4",
  "#f97316",
  "#6366f1",
];

function renderPieSvg(headerLine: string, rawLines: string[]): string {
  let title = headerLine.replace(/^pie(?:\s+showData)?(?:\s+title\s+)?/i, "").trim();
  const slices: Array<{ label: string; value: number }> = [];

  for (const raw of rawLines) {
    const line = raw.trim();
    if (!line || line.startsWith("%%")) continue;
    const tMatch = /^title\s+(.+)$/i.exec(line);
    if (tMatch) {
      title = tMatch[1].trim();
      continue;
    }
    const sMatch = /^"([^"]+)"\s*:\s*([0-9]+(?:\.[0-9]+)?)$/.exec(line);
    if (sMatch) {
      const val = Number(sMatch[2]);
      if (val > 0) slices.push({ label: sMatch[1], value: val });
    }
  }

  const total = slices.reduce((a, s) => a + s.value, 0);
  if (slices.length === 0 || total <= 0) {
    return renderFallbackCard("空白饼图");
  }

  const cx = 110;
  const cy = title ? 128 : 104;
  const r = 74;
  let angle = -Math.PI / 2;
  const paths: string[] = [];

  slices.forEach((s, idx) => {
    const frac = s.value / total;
    const nextAngle = angle + frac * Math.PI * 2;
    const color = PIE_PALETTE[idx % PIE_PALETTE.length];
    if (frac >= 0.9999) {
      paths.push(`<circle cx="${cx}" cy="${cy}" r="${r}" fill="${color}" />`);
    } else {
      const x1 = cx + r * Math.cos(angle);
      const y1 = cy + r * Math.sin(angle);
      const x2 = cx + r * Math.cos(nextAngle);
      const y2 = cy + r * Math.sin(nextAngle);
      const largeArc = frac > 0.5 ? 1 : 0;
      paths.push(
        `<path d="M ${cx} ${cy} L ${x1} ${y1} A ${r} ${r} 0 ${largeArc} 1 ${x2} ${y2} Z" fill="${color}" stroke="var(--bg-canvas, #ffffff)" stroke-width="1.6" />`
      );
    }
    angle = nextAngle;
  });

  // Donut inner hole for crisp modern look
  paths.push(`<circle cx="${cx}" cy="${cy}" r="34" fill="var(--bg-canvas, #ffffff)" />`);

  const legendX = 216;
  const legendStartY = title ? 56 : 34;
  const legendParts = slices.map((s, idx) => {
    const y = legendStartY + idx * 24;
    const pct = ((s.value / total) * 100).toFixed(1);
    const color = PIE_PALETTE[idx % PIE_PALETTE.length];
    return `<rect x="${legendX}" y="${y - 10}" width="12" height="12" rx="3" fill="${color}" />
      <text x="${legendX + 20}" y="${y}" font-size="12" fill="var(--fg-primary, #0f172a)">${escapeXml(s.label)} <tspan fill="var(--fg-muted, #64748b)">(${pct}%)</tspan></text>`;
  });

  const maxLabelW = slices.reduce(
    (a, s) => Math.max(a, measureLinePx(`${s.label} (100.0%)`, 12)),
    100
  );
  const totalW = Math.max(380, legendX + 28 + maxLabelW + 24);
  const totalH = Math.max(cy + r + 24, legendStartY + slices.length * 24 + 18);

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${totalW} ${totalH}" width="${totalW}" style="max-width:100%;height:auto;font-family:var(--font-sans,sans-serif);">
    ${title ? `<text x="${totalW / 2}" y="26" text-anchor="middle" font-size="13.5" font-weight="700" fill="var(--fg-primary, #0f172a)">${escapeXml(title)}</text>` : ""}
    ${paths.join("\n")}
    ${legendParts.join("\n")}
  </svg>`;
}

function renderFallbackCard(message: string): string {
  const w = Math.max(240, measureLinePx(message, 12) + 40);
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} 48" width="${w}" style="max-width:100%;height:auto;font-family:var(--font-sans,sans-serif);">
    <rect x="2" y="2" width="${w - 4}" height="44" rx="6" fill="var(--bg-sidebar, #f8fafc)" stroke="var(--border-subtle, #cbd5e1)" stroke-dasharray="4 3" />
    <text x="${w / 2}" y="28" text-anchor="middle" font-size="12" fill="var(--fg-muted, #64748b)">${escapeXml(message)}</text>
  </svg>`;
}

// ============================================================================
// Public Entry Point + Bounded LRU Cache
// ============================================================================

const SVG_CACHE = new Map<string, MermaidRenderResult>();
const MAX_CACHE_ENTRIES = 128;
let uidSeq = 0;

export function renderMermaidToSvg(source: string): MermaidRenderResult {
  const trimmed = source.trim();
  const cached = SVG_CACHE.get(trimmed);
  if (cached) return cached;

  const uid = `onm${++uidSeq}`;
  const rawLines = trimmed
    .split(/\r?\n/)
    .filter((l, idx) => !(idx === 0 && /^%%\{.*\}%%$/.test(l.trim())));

  let headerIdx = 0;
  while (
    headerIdx < rawLines.length &&
    (!rawLines[headerIdx].trim() || rawLines[headerIdx].trim().startsWith("%%"))
  ) {
    headerIdx++;
  }

  const header = (rawLines[headerIdx] ?? "").trim();
  const body = rawLines.slice(headerIdx + 1);

  let result: MermaidRenderResult;
  try {
    const flowMatch = /^(?:flowchart|graph)(?:\s+(TB|TD|BT|RL|LR))?\b/i.exec(header);
    if (flowMatch) {
      const rawDir = (flowMatch[1] ?? "TD").toUpperCase();
      const dir: FlowDirection =
        rawDir === "LR" ? "LR" : rawDir === "RL" ? "RL" : rawDir === "BT" ? "BT" : "TD";
      result = {
        svg: renderFlowchartSvg(body, dir, false, uid),
        diagramType: "flowchart",
      };
    } else if (/^sequenceDiagram\b/i.test(header)) {
      result = {
        svg: renderSequenceSvg(body, uid),
        diagramType: "sequence",
      };
    } else if (/^classDiagram(?:-v2)?\b/i.test(header)) {
      result = {
        svg: renderClassDiagramSvg(body, uid),
        diagramType: "class",
      };
    } else if (/^stateDiagram(?:-v2)?\b/i.test(header)) {
      result = {
        svg: renderFlowchartSvg(body, "TD", true, uid),
        diagramType: "state",
      };
    } else if (/^pie\b/i.test(header)) {
      result = {
        svg: renderPieSvg(header, body),
        diagramType: "pie",
      };
    } else {
      result = {
        svg: renderFallbackCard(`Mermaid 预览暂未支持的图类型: ${header || "空"}`),
        diagramType: "unknown",
        error: `unsupported header: ${header}`,
      };
    }
  } catch (err) {
    result = {
      svg: renderFallbackCard(`Mermaid 语法解析提示: ${String(err)}`),
      diagramType: "unknown",
      error: String(err),
    };
  }

  if (SVG_CACHE.size >= MAX_CACHE_ENTRIES) {
    const oldest = SVG_CACHE.keys().next().value;
    if (oldest !== undefined) SVG_CACHE.delete(oldest);
  }
  SVG_CACHE.set(trimmed, result);
  return result;
}
