<script lang="ts">
  import { Dialog } from "bits-ui";
  import { Maximize2, Network, Search, X, ZoomIn, ZoomOut } from "lucide-svelte";
  import type { GraphCanvasController } from "../graph-engine";
  import type { GraphNode, KnowledgeGraphData } from "../types";

  interface Props {
    open: boolean;
    activePath: string;
    onfetchgraph: (centerPath: string | null, maxHops: number) => Promise<KnowledgeGraphData>;
    onselectnote: (node: GraphNode) => void;
    onclose: () => void;
  }

  let {
    open = $bindable(false),
    activePath,
    onfetchgraph,
    onselectnote,
    onclose,
  }: Props = $props();

  let canvasEl: HTMLCanvasElement | undefined = $state();
  let scope = $state<"local" | "global">("global");
  let maxHops = $state<number>(2);
  let hideIsolated = $state<boolean>(false);
  let filterQuery = $state<string>("");
  let hoveredNode = $state.raw<GraphNode | null>(null);
  let nodeCount = $state<number>(0);
  let edgeCount = $state<number>(0);
  let loading = $state<boolean>(false);

  let controller: GraphCanvasController | null = null;

  async function refreshGraphData() {
    if (!open || !controller) return;
    loading = true;
    try {
      const center = scope === "local" && activePath ? activePath : null;
      const data = await onfetchgraph(center, maxHops);
      nodeCount = data.nodes.length;
      edgeCount = data.edges.length;
      controller.setData(data, activePath);
    } finally {
      loading = false;
    }
  }

  // Lazy-load `graph-engine.ts` strictly when the modal opens!
  $effect(() => {
    const host = canvasEl;
    if (!open || !host) return;

    let cancelled = false;
    void import("../graph-engine").then(({ mountKnowledgeGraphCanvas }) => {
      if (cancelled) return;
      controller = mountKnowledgeGraphCanvas({
        canvas: host,
        activePath,
        onHoverNode: (n) => {
          hoveredNode = n;
        },
        onSelectNode: (node) => {
          open = false;
          onclose();
          onselectnote(node);
        },
      });
      controller.setHideIsolated(hideIsolated);
      controller.setSearchFilter(filterQuery);
      void refreshGraphData();
    });

    return () => {
      cancelled = true;
      if (controller) {
        controller.destroy();
        controller = null;
      }
      hoveredNode = null;
    };
  });

  function switchScope(nextScope: "local" | "global") {
    scope = nextScope;
    void refreshGraphData();
  }

  function switchHops(nextHops: number) {
    maxHops = nextHops;
    void refreshGraphData();
  }

  function toggleIsolated() {
    hideIsolated = !hideIsolated;
    controller?.setHideIsolated(hideIsolated);
  }

  function handleFilterInput(val: string) {
    filterQuery = val;
    controller?.setSearchFilter(val);
  }
</script>

<Dialog.Root
  bind:open
  onOpenChange={(next) => {
    if (!next) onclose();
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/50 backdrop-blur-[2px]" />
    <Dialog.Content
      class="bg-canvas border-subtle fixed top-1/2 left-1/2 z-50 flex h-[82vh] w-[calc(100%-2.5rem)] max-w-5xl -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-xl border shadow-2xl outline-none"
    >
      <!-- Top Control Bar -->
      <div class="border-subtle flex flex-wrap items-center justify-between gap-2 border-b px-4 py-2.5 text-xs">
        <div class="flex items-center gap-2">
          <Network class="text-accent h-4 w-4" />
          <Dialog.Title class="text-sm font-semibold">双链知识图谱</Dialog.Title>
          <span class="text-muted text-[11px]">
            {loading ? "加载中..." : `${nodeCount} 节点 · ${edgeCount} 链接`}
          </span>

          <div class="border-subtle ml-2 flex items-center rounded-lg border p-0.5">
            <button
              type="button"
              onclick={() => switchScope("global")}
              class={`rounded-md px-2.5 py-1 transition-colors ${scope === "global" ? "bg-accent text-white" : "hover:bg-hover"}`}
            >
              全库图谱
            </button>
            <button
              type="button"
              disabled={!activePath}
              onclick={() => switchScope("local")}
              class={`rounded-md px-2.5 py-1 transition-colors disabled:opacity-40 ${scope === "local" ? "bg-accent text-white" : "hover:bg-hover"}`}
            >
              当前局部
            </button>
          </div>

          {#if scope === "local"}
            <div class="border-subtle flex items-center rounded-lg border p-0.5">
              <button
                type="button"
                onclick={() => switchHops(1)}
                class={`rounded px-2 py-0.5 ${maxHops === 1 ? "bg-hover font-medium" : "opacity-75"}`}
              >
                1 跳
              </button>
              <button
                type="button"
                onclick={() => switchHops(2)}
                class={`rounded px-2 py-0.5 ${maxHops === 2 ? "bg-hover font-medium" : "opacity-75"}`}
              >
                2 跳
              </button>
            </div>
          {/if}
        </div>

        <div class="flex items-center gap-2">
          <div class="border-subtle flex items-center gap-1.5 rounded-md border px-2 py-1">
            <Search class="text-muted h-3.5 w-3.5" />
            <input
              type="text"
              value={filterQuery}
              oninput={(e) => handleFilterInput((e.currentTarget as HTMLInputElement).value)}
              placeholder="筛选标题或 #标签..."
              class="w-36 bg-transparent text-xs outline-none"
            />
          </div>

          {#if scope === "global"}
            <label class="flex cursor-pointer items-center gap-1.5 select-none">
              <input type="checkbox" checked={hideIsolated} onchange={toggleIsolated} />
              <span>隐藏孤立笔记</span>
            </label>
          {/if}

          <Dialog.Close onclick={onclose} class="hover:bg-hover rounded p-1">
            <X class="h-4 w-4" />
          </Dialog.Close>
        </div>
      </div>

      <!-- Canvas Stage -->
      <div class="relative min-h-0 flex-1 overflow-hidden">
        <canvas bind:this={canvasEl} class="block h-full w-full touch-none"></canvas>

        <!-- Floating Zoom HUD -->
        <div class="border-subtle bg-canvas/85 absolute right-3 bottom-3 flex items-center gap-1 rounded-lg border p-1 shadow backdrop-blur-md">
          <button
            type="button"
            onclick={() => controller?.zoomBy(1.22)}
            class="hover:bg-hover rounded p-1.5"
            title="放大"
          >
            <ZoomIn class="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onclick={() => controller?.zoomBy(0.82)}
            class="hover:bg-hover rounded p-1.5"
            title="缩小"
          >
            <ZoomOut class="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onclick={() => controller?.resetView()}
            class="hover:bg-hover rounded p-1.5"
            title="重置居中视图"
          >
            <Maximize2 class="h-3.5 w-3.5" />
          </button>
        </div>

        <!-- Hovered Node Detail Pill -->
        {#if hoveredNode}
          <div class="border-subtle bg-canvas/90 pointer-events-none absolute bottom-3 left-3 max-w-sm rounded-lg border px-3 py-2 text-xs shadow-lg backdrop-blur-md">
            <div class="font-semibold">
              {hoveredNode.title}
              {#if hoveredNode.is_phantom}
                <span class="text-muted ml-1 font-normal">（未创建双链，点击即新建）</span>
              {/if}
            </div>
            <div class="text-muted mt-0.5 truncate font-mono text-[11px]">{hoveredNode.path}</div>
            {#if hoveredNode.tags.length > 0}
              <div class="mt-1 flex flex-wrap gap-1">
                {#each hoveredNode.tags as t (t)}
                  <span class="bg-accent/12 text-accent rounded px-1.5 py-0.5 text-[10px]">#{t}</span>
                {/each}
              </div>
            {/if}
          </div>
        {/if}
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
