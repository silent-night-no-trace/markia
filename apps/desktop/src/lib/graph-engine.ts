/**
 * Lazy-loaded HTML5 Canvas 2D Force-Directed Knowledge Graph Engine for Markia.
 *
 * Loaded strictly on-demand via dynamic `import("../graph-engine")` when the user opens
 * the Knowledge Graph modal — zero cold-start impact and zero idle CPU once settled.
 */

import type { GraphEdge, GraphNode, KnowledgeGraphData } from "./types";

export interface GraphCanvasOptions {
  canvas: HTMLCanvasElement;
  activePath: string;
  onSelectNode: (node: GraphNode) => void;
  onHoverNode?: (node: GraphNode | null) => void;
}

export interface GraphCanvasController {
  setData: (data: KnowledgeGraphData, activePath: string) => void;
  setSearchFilter: (query: string) => void;
  setHideIsolated: (hide: boolean) => void;
  zoomBy: (factor: number) => void;
  resetView: () => void;
  destroy: () => void;
}

interface SimNode extends GraphNode {
  label: string;
  x: number;
  y: number;
  vx: number;
  vy: number;
  radius: number;
  pinned: boolean;
}

interface SimLink {
  source: SimNode;
  target: SimNode;
  linkType: string;
}

function stemFromPath(p: string): string {
  const f = p.split("/").pop() ?? p;
  return f.replace(/\.md$/i, "");
}

function readThemePalette() {
  const styles = getComputedStyle(document.documentElement);
  const get = (name: string, fallback: string) =>
    styles.getPropertyValue(name).trim() || fallback;
  const isDark = document.documentElement.getAttribute("data-scheme") === "dark";

  return {
    isDark,
    fgPrimary: get("--fg-primary", isDark ? "#e2e8f0" : "#0f172a"),
    fgMuted: get("--fg-muted", isDark ? "#94a3b8" : "#64748b"),
    accent: get("--accent", "#2563eb"),
    bgCanvas: get("--bg-canvas", isDark ? "#18181b" : "#ffffff"),
    borderSubtle: get("--border-subtle", isDark ? "rgba(255,255,255,0.14)" : "rgba(15,23,42,0.14)"),
  };
}

export function mountKnowledgeGraphCanvas(options: GraphCanvasOptions): GraphCanvasController {
  const { canvas } = options;
  const ctx = canvas.getContext("2d")!;

  let allNodes: SimNode[] = [];
  let allLinks: SimLink[] = [];
  let visibleNodes: SimNode[] = [];
  let visibleLinks: SimLink[] = [];
  let neighborMap = new Map<string, Set<string>>();

  let currentActivePath = options.activePath;
  let searchQuery = "";
  let hideIsolated = false;

  let width = 800;
  let height = 560;
  let dpr = window.devicePixelRatio || 1;

  let panX = 0;
  let panY = 0;
  let scale = 1;

  let alpha = 1;
  let rafId: number | null = null;
  let destroyed = false;

  let hoveredNode: SimNode | null = null;
  let draggedNode: SimNode | null = null;
  let isPanning = false;
  let pointerDownX = 0;
  let pointerDownY = 0;
  let lastPointerX = 0;
  let lastPointerY = 0;
  let pointerMoved = false;

  function resize() {
    const rect = canvas.getBoundingClientRect();
    width = Math.max(200, rect.width);
    height = Math.max(200, rect.height);
    dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    if (panX === 0 && panY === 0) {
      panX = width / 2;
      panY = height / 2;
    }
    requestDraw();
  }

  function rebuildVisibleSubset() {
    visibleNodes = hideIsolated
      ? allNodes.filter((n) => n.degree > 0 || n.path === currentActivePath)
      : allNodes.slice();
    const visSet = new Set(visibleNodes.map((n) => n.id));
    visibleLinks = allLinks.filter((l) => visSet.has(l.source.id) && visSet.has(l.target.id));

    neighborMap = new Map();
    for (const n of visibleNodes) neighborMap.set(n.id, new Set([n.id]));
    for (const l of visibleLinks) {
      neighborMap.get(l.source.id)?.add(l.target.id);
      neighborMap.get(l.target.id)?.add(l.source.id);
    }
    reheat(0.85);
  }

  function reheat(targetAlpha = 0.6) {
    alpha = Math.max(alpha, targetAlpha);
    startLoop();
  }

  function startLoop() {
    if (rafId !== null || destroyed) return;
    rafId = requestAnimationFrame(tick);
  }

  function requestDraw() {
    if (rafId !== null || destroyed) return;
    rafId = requestAnimationFrame(() => {
      rafId = null;
      draw();
    });
  }

  function stepPhysics() {
    const nCount = visibleNodes.length;
    if (nCount === 0) return;

    const repulsion = nCount > 140 ? 950 : 1350;
    const springLen = 88;
    const springK = 0.045;
    const centerGravity = 0.014;

    // Pairwise Coulomb repulsion
    for (let i = 0; i < nCount; i++) {
      const a = visibleNodes[i];
      for (let j = i + 1; j < nCount; j++) {
        const b = visibleNodes[j];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let distSq = dx * dx + dy * dy;
        if (distSq < 4) {
          dx = (Math.random() - 0.5) * 2;
          dy = (Math.random() - 0.5) * 2;
          distSq = 4;
        }
        if (distSq > 160_000) continue;
        const dist = Math.sqrt(distSq);
        const force = (repulsion * alpha) / distSq;
        const fx = (dx / dist) * force;
        const fy = (dy / dist) * force;
        if (!a.pinned) {
          a.vx -= fx;
          a.vy -= fy;
        }
        if (!b.pinned) {
          b.vx += fx;
          b.vy += fy;
        }
      }
    }

    // Spring attraction along edges
    for (const link of visibleLinks) {
      const a = link.source;
      const b = link.target;
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const dist = Math.max(1, Math.sqrt(dx * dx + dy * dy));
      const displacement = dist - springLen;
      const force = displacement * springK * alpha;
      const fx = (dx / dist) * force;
      const fy = (dy / dist) * force;
      if (!a.pinned) {
        a.vx += fx;
        a.vy += fy;
      }
      if (!b.pinned) {
        b.vx -= fx;
        b.vy -= fy;
      }
    }

    // Gentle radial pull toward origin + velocity integration
    for (const n of visibleNodes) {
      if (n.pinned) continue;
      n.vx -= n.x * centerGravity * alpha;
      n.vy -= n.y * centerGravity * alpha;
      n.vx *= 0.78;
      n.vy *= 0.78;
      n.x += n.vx;
      n.y += n.vy;
    }

    alpha *= 0.965;
  }

  function draw() {
    const palette = readThemePalette();
    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);

    ctx.translate(panX, panY);
    ctx.scale(scale, scale);

    const q = searchQuery.trim().toLowerCase();
    const hoverNeighbors = hoveredNode ? neighborMap.get(hoveredNode.id) : null;

    // 1. Edges + directional arrowheads
    for (const l of visibleLinks) {
      const isHighlighted =
        hoveredNode !== null &&
        (l.source.id === hoveredNode.id || l.target.id === hoveredNode.id);
      const isDimmed = hoveredNode !== null && !isHighlighted;

      ctx.beginPath();
      ctx.moveTo(l.source.x, l.source.y);
      ctx.lineTo(l.target.x, l.target.y);
      ctx.lineWidth = isHighlighted ? 1.8 / Math.sqrt(scale) : 1.05 / Math.sqrt(scale);
      ctx.strokeStyle = isHighlighted
        ? palette.accent
        : isDimmed
          ? palette.isDark
            ? "rgba(148, 163, 184, 0.08)"
            : "rgba(100, 116, 139, 0.09)"
          : palette.isDark
            ? "rgba(148, 163, 184, 0.28)"
            : "rgba(100, 116, 139, 0.26)";
      ctx.stroke();

      // Subtle arrowhead near target boundary
      const dx = l.target.x - l.source.x;
      const dy = l.target.y - l.source.y;
      const dist = Math.sqrt(dx * dx + dy * dy);
      if (dist > l.target.radius + l.source.radius + 10) {
        const ux = dx / dist;
        const uy = dy / dist;
        const tipX = l.target.x - ux * (l.target.radius + 2);
        const tipY = l.target.y - uy * (l.target.radius + 2);
        const arrowLen = isHighlighted ? 6.5 : 4.8;
        const arrowHalfW = isHighlighted ? 3.2 : 2.3;

        ctx.beginPath();
        ctx.moveTo(tipX, tipY);
        ctx.lineTo(
          tipX - ux * arrowLen - uy * arrowHalfW,
          tipY - uy * arrowLen + ux * arrowHalfW
        );
        ctx.lineTo(
          tipX - ux * arrowLen + uy * arrowHalfW,
          tipY - uy * arrowLen - ux * arrowHalfW
        );
        ctx.closePath();
        ctx.fillStyle = ctx.strokeStyle;
        ctx.fill();
      }
    }

    // 2. Nodes + labels
    const showAllLabels = scale >= 0.72 || visibleNodes.length <= 45;
    ctx.font = `500 ${Math.max(10, Math.round(11.5 / Math.pow(scale, 0.25)))}px -apple-system, BlinkMacSystemFont, "PingFang SC", sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "top";

    for (const n of visibleNodes) {
      const isActive = n.path === currentActivePath;
      const isHovered = hoveredNode?.id === n.id;
      const inSpotlight = !hoverNeighbors || hoverNeighbors.has(n.id);
      const matchesSearch =
        q.length > 0 &&
        (n.label.toLowerCase().includes(q) ||
          n.title.toLowerCase().includes(q) ||
          n.tags.some((t) => t.toLowerCase().includes(q)));

      const alphaFactor =
        (!inSpotlight ? 0.18 : 1) * (q.length > 0 && !matchesSearch ? 0.22 : 1);

      ctx.save();
      ctx.globalAlpha = alphaFactor;

      if (isActive || isHovered || matchesSearch) {
        ctx.beginPath();
        ctx.arc(n.x, n.y, n.radius + 4.5, 0, Math.PI * 2);
        ctx.fillStyle = palette.isDark
          ? "rgba(59, 130, 246, 0.24)"
          : "rgba(37, 99, 235, 0.18)";
        ctx.fill();
      }

      ctx.beginPath();
      ctx.arc(n.x, n.y, n.radius, 0, Math.PI * 2);
      if (n.is_phantom) {
        ctx.fillStyle = palette.bgCanvas;
        ctx.setLineDash([3, 2.5]);
        ctx.lineWidth = 1.4;
        ctx.strokeStyle = palette.fgMuted;
        ctx.fill();
        ctx.stroke();
        ctx.setLineDash([]);
      } else {
        ctx.fillStyle = isActive || isHovered || matchesSearch
          ? palette.accent
          : n.degree > 0
            ? palette.isDark
              ? "#60a5fa"
              : "#3b82f6"
            : palette.fgMuted;
        ctx.fill();
      }

      if (showAllLabels || isActive || isHovered || matchesSearch || n.degree >= 2) {
        ctx.fillStyle = isActive || isHovered ? palette.fgPrimary : palette.fgMuted;
        ctx.fillText(n.label, n.x, n.y + n.radius + 4);
      }

      ctx.restore();
    }

    ctx.restore();
  }

  function tick() {
    rafId = null;
    if (destroyed) return;
    if (alpha >= 0.004 || draggedNode !== null) {
      stepPhysics();
      draw();
      startLoop();
    } else {
      draw();
    }
  }

  function screenToWorld(clientX: number, clientY: number): { wx: number; wy: number } {
    const rect = canvas.getBoundingClientRect();
    const sx = clientX - rect.left;
    const sy = clientY - rect.top;
    return {
      wx: (sx - panX) / scale,
      wy: (sy - panY) / scale,
    };
  }

  function hitTestNode(wx: number, wy: number): SimNode | null {
    const pad = 5 / scale;
    for (let i = visibleNodes.length - 1; i >= 0; i--) {
      const n = visibleNodes[i];
      const dx = wx - n.x;
      const dy = wy - n.y;
      const r = n.radius + pad;
      if (dx * dx + dy * dy <= r * r) {
        return n;
      }
    }
    return null;
  }

  const onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0) return;
    canvas.setPointerCapture(e.pointerId);
    pointerDownX = e.clientX;
    pointerDownY = e.clientY;
    lastPointerX = e.clientX;
    lastPointerY = e.clientY;
    pointerMoved = false;

    const { wx, wy } = screenToWorld(e.clientX, e.clientY);
    const hit = hitTestNode(wx, wy);
    if (hit) {
      draggedNode = hit;
      hit.pinned = true;
      reheat(0.35);
    } else {
      isPanning = true;
    }
  };

  const onPointerMove = (e: PointerEvent) => {
    const moveDist = Math.hypot(e.clientX - pointerDownX, e.clientY - pointerDownY);
    if (moveDist > 4) pointerMoved = true;

    if (draggedNode) {
      const { wx, wy } = screenToWorld(e.clientX, e.clientY);
      draggedNode.x = wx;
      draggedNode.y = wy;
      draggedNode.vx = 0;
      draggedNode.vy = 0;
      reheat(0.28);
      return;
    }

    if (isPanning) {
      panX += e.clientX - lastPointerX;
      panY += e.clientY - lastPointerY;
      lastPointerX = e.clientX;
      lastPointerY = e.clientY;
      requestDraw();
      return;
    }

    const { wx, wy } = screenToWorld(e.clientX, e.clientY);
    const hit = hitTestNode(wx, wy);
    if (hit !== hoveredNode) {
      hoveredNode = hit;
      canvas.style.cursor = hit ? "pointer" : "grab";
      options.onHoverNode?.(hit);
      requestDraw();
    }
  };

  const onPointerUp = (e: PointerEvent) => {
    if (canvas.hasPointerCapture(e.pointerId)) {
      canvas.releasePointerCapture(e.pointerId);
    }
    if (draggedNode) {
      const clicked = draggedNode;
      clicked.pinned = false;
      draggedNode = null;
      if (!pointerMoved) {
        options.onSelectNode(clicked);
      }
      return;
    }
    isPanning = false;
  };

  const onWheel = (e: WheelEvent) => {
    e.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const sx = e.clientX - rect.left;
    const sy = e.clientY - rect.top;
    const factor = e.deltaY < 0 ? 1.12 : 0.89;
    const nextScale = Math.max(0.22, Math.min(3.8, scale * factor));
    panX = sx - ((sx - panX) / scale) * nextScale;
    panY = sy - ((sy - panY) / scale) * nextScale;
    scale = nextScale;
    requestDraw();
  };

  const resizeObserver = new ResizeObserver(() => resize());
  resizeObserver.observe(canvas);
  canvas.addEventListener("pointerdown", onPointerDown);
  canvas.addEventListener("pointermove", onPointerMove);
  canvas.addEventListener("pointerup", onPointerUp);
  canvas.addEventListener("wheel", onWheel, { passive: false });
  resize();

  return {
    setData(data: KnowledgeGraphData, nextActivePath: string) {
      currentActivePath = nextActivePath;
      const existingPos = new Map(allNodes.map((n) => [n.id, { x: n.x, y: n.y }]));

      const count = Math.max(1, data.nodes.length);
      const spread = Math.min(260, Math.sqrt(count) * 32);

      allNodes = data.nodes.map((n, i) => {
        const prev = existingPos.get(n.id);
        const angle = i * 2.399963229728653; // Golden angle spiral initialization
        const r = n.path === currentActivePath ? 0 : Math.sqrt((i + 1) / count) * spread;
        return {
          ...n,
          label: stemFromPath(n.path),
          x: prev ? prev.x : Math.cos(angle) * r,
          y: prev ? prev.y : Math.sin(angle) * r,
          vx: 0,
          vy: 0,
          radius:
            n.path === currentActivePath
              ? 8.5
              : Math.min(11, 4.5 + Math.sqrt(n.degree) * 1.6),
          pinned: false,
        };
      });

      const byId = new Map(allNodes.map((n) => [n.id, n]));
      allLinks = [];
      for (const e of data.edges) {
        const s = byId.get(e.source);
        const t = byId.get(e.target);
        if (s && t) {
          allLinks.push({ source: s, target: t, linkType: e.link_type });
        }
      }

      rebuildVisibleSubset();
    },
    setSearchFilter(q: string) {
      searchQuery = q;
      requestDraw();
    },
    setHideIsolated(hide: boolean) {
      hideIsolated = hide;
      rebuildVisibleSubset();
    },
    zoomBy(factor: number) {
      const cx = width / 2;
      const cy = height / 2;
      const nextScale = Math.max(0.22, Math.min(3.8, scale * factor));
      panX = cx - ((cx - panX) / scale) * nextScale;
      panY = cy - ((cy - panY) / scale) * nextScale;
      scale = nextScale;
      requestDraw();
    },
    resetView() {
      scale = 1;
      panX = width / 2;
      panY = height / 2;
      reheat(0.45);
    },
    destroy() {
      destroyed = true;
      if (rafId !== null) cancelAnimationFrame(rafId);
      resizeObserver.disconnect();
      canvas.removeEventListener("pointerdown", onPointerDown);
      canvas.removeEventListener("pointermove", onPointerMove);
      canvas.removeEventListener("pointerup", onPointerUp);
      canvas.removeEventListener("wheel", onWheel);
    },
  };
}
