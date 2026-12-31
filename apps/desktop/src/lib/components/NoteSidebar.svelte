<script lang="ts">
  import { createVirtualizer, type VirtualItem } from "@tanstack/svelte-virtual";
  import {
    ArrowDownAZ,
    CalendarDays,
    Check,
    ChevronDown,
    ChevronRight,
    Clock,
    FileText,
    Folder,
    Pencil,
    Plus,
    Search,
    Trash2,
    X,
    Zap,
  } from "lucide-svelte";
  import { untrack } from "svelte";
  import {
    fileStemFromPath,
    hasDistinctHeadingTitle,
    noteHoverTooltip,
    type SidebarSortMode,
  } from "../note-label";
  import type { NoteSummary, SearchResult, SidebarTreeRow } from "../types";

  interface FolderTreeNode {
    name: string;
    folderPath: string;
    depth: number;
    subfolders: Map<string, FolderTreeNode>;
    notes: NoteSummary[];
    totalNotes: number;
  }

  interface Props {
    notes: NoteSummary[];
    activePath: string;
    searchQuery: string;
    searchResults: SearchResult[];
    statusText: string;
    onsearchchange: (q: string) => void;
    onopennote: (path: string) => void;
    oncreatenote: (folderPrefix?: string) => void;
    onquickcapture: () => void;
    onopendaily: () => void;
    onrenamenote: (oldPath: string, newPath: string) => Promise<boolean>;
    onrequestdelete: (path: string) => void;
  }

  let {
    notes,
    activePath,
    searchQuery,
    searchResults,
    statusText,
    onsearchchange,
    onopennote,
    oncreatenote,
    onquickcapture,
    onopendaily,
    onrenamenote,
    onrequestdelete,
  }: Props = $props();

  const SORT_STORAGE_KEY = "markia.sidebarSort";

  function loadInitialSortMode(): SidebarSortMode {
    try {
      const saved =
        localStorage.getItem(SORT_STORAGE_KEY) || localStorage.getItem("opennote.sidebarSort");
      if (saved === "name-asc" || saved === "updated-desc") {
        return saved;
      }
    } catch {
      // Ignore storage restrictions
    }
    return "name-asc";
  }

  let scrollEl: HTMLDivElement | undefined = $state();
  let virtualItems = $state.raw<VirtualItem[]>([]);
  let virtualTotalSize = $state<number>(0);
  let collapsedFolders = $state<Record<string, boolean>>({});
  let sortMode = $state<SidebarSortMode>(loadInitialSortMode());

  let renamingPath = $state<string | null>(null);
  let renamingDraft = $state<string>("");
  let renameInputEl: HTMLInputElement | undefined = $state();

  let isSearching = $derived(searchQuery.trim().length > 0);
  let sortLabel = $derived(sortMode === "name-asc" ? "A-Z" : "最新");
  let sortTooltip = $derived(
    sortMode === "name-asc"
      ? "当前：按文件名 A–Z 排序（点击切换为最近修改）"
      : "当前：按最近修改时间排序（点击切换为文件名 A–Z）"
  );

  function compareNaturalName(a: string, b: string): number {
    return a.localeCompare(b, "zh-CN", { numeric: true, sensitivity: "base" });
  }

  function toggleSortMode() {
    const next: SidebarSortMode = sortMode === "name-asc" ? "updated-desc" : "name-asc";
    sortMode = next;
    try {
      localStorage.setItem(SORT_STORAGE_KEY, next);
    } catch {
      // Ignore storage restrictions
    }
    if (scrollEl) {
      scrollEl.scrollTop = 0;
    }
  }

  // Build flattened virtualized folder tree rows in O(N log N) whenever `notes`, `collapsedFolders`, or `sortMode` change
  let treeRows = $derived.by<SidebarTreeRow[]>(() => {
    const activeSort = sortMode;
    const root: FolderTreeNode = {
      name: "",
      folderPath: "",
      depth: -1,
      subfolders: new Map(),
      notes: [],
      totalNotes: 0,
    };

    for (const note of notes) {
      const parts = note.path.split("/");
      if (parts.length <= 1) {
        root.notes.push(note);
        root.totalNotes += 1;
        continue;
      }

      let cursor = root;
      cursor.totalNotes += 1;
      let prefix = "";
      for (let i = 0; i < parts.length - 1; i++) {
        const seg = parts[i];
        prefix = prefix ? `${prefix}/${seg}` : seg;
        let child = cursor.subfolders.get(seg);
        if (!child) {
          child = {
            name: seg,
            folderPath: prefix,
            depth: i,
            subfolders: new Map(),
            notes: [],
            totalNotes: 0,
          };
          cursor.subfolders.set(seg, child);
        }
        child.totalNotes += 1;
        cursor = child;
      }
      cursor.notes.push(note);
    }

    const out: SidebarTreeRow[] = [];

    function visit(node: FolderTreeNode) {
      const sortedFolders = Array.from(node.subfolders.values()).sort((a, b) =>
        compareNaturalName(a.name, b.name)
      );

      for (const folder of sortedFolders) {
        const expanded = !collapsedFolders[folder.folderPath];
        out.push({
          kind: "folder",
          key: `dir:${folder.folderPath}`,
          folderPath: folder.folderPath,
          name: folder.name,
          depth: folder.depth,
          expanded,
          noteCount: folder.totalNotes,
        });
        if (expanded) {
          visit(folder);
        }
      }

      const sortedNotes =
        activeSort === "name-asc"
          ? node.notes
              .slice()
              .sort((a, b) =>
                compareNaturalName(fileStemFromPath(a.path), fileStemFromPath(b.path))
              )
          : node.notes.slice().sort((a, b) => b.updated_at_ms - a.updated_at_ms);

      const noteDepth = node.depth + 1;
      for (const note of sortedNotes) {
        out.push({
          kind: "note",
          key: `note:${note.path}`,
          note,
          depth: noteDepth,
        });
      }
    }

    visit(root);
    return out;
  });

  let activeItemCount = $derived(isSearching ? searchResults.length : treeRows.length);
  let rowHeight = $derived(isSearching ? 58 : 32);

  let virtualizerRef: {
    setOptions: (opts: {
      count: number;
      getScrollElement: () => HTMLDivElement | null;
      estimateSize: () => number;
      overscan: number;
    }) => void;
  } | null = null;

  // Mount virtualizer ONCE per scroll container — updates via `setOptions` without resetting scroll!
  $effect(() => {
    const el = scrollEl;
    if (!el) return;

    const initialCount = untrack(() => activeItemCount);
    const initialSize = untrack(() => rowHeight);

    const store = createVirtualizer<HTMLDivElement, HTMLDivElement>({
      count: initialCount,
      getScrollElement: () => el,
      estimateSize: () => initialSize,
      overscan: 12,
    });

    const unsub = store.subscribe((v) => {
      virtualizerRef = v;
      virtualItems = v.getVirtualItems();
      virtualTotalSize = v.getTotalSize();
    });

    return () => {
      virtualizerRef = null;
      unsub();
    };
  });

  // Update count & row size reactively without tearing down the virtualizer instance
  $effect(() => {
    const el = scrollEl;
    const count = activeItemCount;
    const size = rowHeight;
    if (!el || !virtualizerRef) return;
    virtualizerRef.setOptions({
      count,
      getScrollElement: () => el,
      estimateSize: () => size,
      overscan: 12,
    });
  });

  // Reset scroll offset to top when switching into search mode or changing query
  $effect(() => {
    const q = searchQuery;
    if (q.trim().length > 0 && scrollEl) {
      scrollEl.scrollTop = 0;
    }
  });

  $effect(() => {
    if (renamingPath && renameInputEl) {
      renameInputEl.focus();
      renameInputEl.select();
    }
  });

  function toggleFolder(folderPath: string) {
    collapsedFolders = {
      ...collapsedFolders,
      [folderPath]: !collapsedFolders[folderPath],
    };
  }

  function startRename(path: string) {
    renamingPath = path;
    renamingDraft = path;
  }

  function cancelRename() {
    renamingPath = null;
    renamingDraft = "";
  }

  async function submitRename() {
    if (!renamingPath) return;
    const oldPath = renamingPath;
    const nextPath = renamingDraft.trim();
    if (!nextPath || nextPath === oldPath) {
      cancelRename();
      return;
    }
    const ok = await onrenamenote(oldPath, nextPath);
    if (ok) {
      cancelRename();
    }
  }

  function rowAt(index: number): SidebarTreeRow | undefined {
    return treeRows[index];
  }
</script>

<aside class="bg-sidebar border-subtle flex h-full w-full flex-col border-r">
  <div class="flex items-center justify-between px-3 py-3">
    <span class="text-sm font-semibold tracking-tight">Markia</span>
    <div class="flex items-center gap-0.5">
      <button
        type="button"
        onclick={onquickcapture}
        class="hover:bg-hover rounded-md p-1.5 transition-colors"
        title="快速速记 (Cmd+Shift+N)"
      >
        <Zap class="h-4 w-4" />
      </button>
      <button
        type="button"
        onclick={onopendaily}
        class="hover:bg-hover rounded-md p-1.5 transition-colors"
        title="今日日记"
      >
        <CalendarDays class="h-4 w-4" />
      </button>
      <button
        type="button"
        onclick={() => oncreatenote()}
        class="hover:bg-hover rounded-md p-1.5 transition-colors"
        title="新建笔记"
      >
        <Plus class="h-4 w-4" />
      </button>
    </div>
  </div>

  <div class="flex items-center gap-1.5 px-3 pb-2">
    <div
      class="border-subtle bg-canvas flex min-w-0 flex-1 items-center gap-2 rounded-md border px-2.5 py-1.5 text-xs"
    >
      <Search class="h-3.5 w-3.5 shrink-0 opacity-60" />
      <input
        type="text"
        value={searchQuery}
        oninput={(e) => onsearchchange(e.currentTarget.value)}
        placeholder="搜索文件名、标题、关键词..."
        class="w-full bg-transparent outline-none"
      />
      {#if isSearching}
        <button
          type="button"
          onclick={() => onsearchchange("")}
          class="text-muted hover:text-fg rounded p-0.5"
          title="清空搜索"
        >
          <X class="h-3 w-3" />
        </button>
      {/if}
    </div>
    <button
      type="button"
      onclick={toggleSortMode}
      class="border-subtle bg-canvas text-muted hover:text-fg hover:bg-hover flex shrink-0 items-center gap-1 rounded-md border px-2 py-1.5 text-[11px] transition-colors"
      title={sortTooltip}
    >
      {#if sortMode === "name-asc"}
        <ArrowDownAZ class="h-3.5 w-3.5" />
      {:else}
        <Clock class="h-3.5 w-3.5" />
      {/if}
      <span>{sortLabel}</span>
    </button>
  </div>

  {#if renamingPath}
    <div class="border-subtle bg-canvas mx-3 mb-2 rounded-md border p-2 text-xs">
      <div class="text-muted mb-1 truncate text-[11px]">重命名 / 移动路径</div>
      <div class="flex items-center gap-1">
        <input
          bind:this={renameInputEl}
          type="text"
          bind:value={renamingDraft}
          onkeydown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              void submitRename();
            } else if (e.key === "Escape") {
              e.preventDefault();
              cancelRename();
            }
          }}
          placeholder="例如 notes/sync.md"
          class="border-subtle min-w-0 flex-1 rounded border bg-transparent px-2 py-1 font-mono text-xs outline-none"
        />
        <button
          type="button"
          onclick={() => void submitRename()}
          class="bg-accent rounded p-1 text-white"
          title="确认重命名"
        >
          <Check class="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          onclick={cancelRename}
          class="hover:bg-hover rounded p-1"
          title="取消"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  {/if}

  <div bind:this={scrollEl} class="flex-1 overflow-y-auto px-2 py-1">
    {#if isSearching}
      {#if searchResults.length === 0}
        <p class="text-muted px-2 py-4 text-xs">无匹配结果</p>
      {:else}
        <div class="relative w-full" style="height: {virtualTotalSize}px;">
          {#each virtualItems as vItem (searchResults[vItem.index]?.path ?? vItem.index)}
            {#if searchResults[vItem.index]}
              <button
                type="button"
                onclick={() => onopennote(searchResults[vItem.index].path)}
                class={[
                  "hover:bg-hover absolute top-0 left-0 flex w-full flex-col justify-center rounded-md px-2.5 py-1.5 text-left text-xs transition-colors",
                  activePath === searchResults[vItem.index].path && "bg-hover",
                ]}
                style="height: {vItem.size}px; transform: translateY({vItem.start}px);"
                title={noteHoverTooltip(
                  searchResults[vItem.index].path,
                  searchResults[vItem.index].title
                )}
              >
                <div class="flex w-full min-w-0 items-center gap-1.5">
                  <span class="max-w-[72%] shrink-0 truncate font-medium">
                    {fileStemFromPath(searchResults[vItem.index].path)}
                  </span>
                  {#if hasDistinctHeadingTitle(searchResults[vItem.index].path, searchResults[vItem.index].title)}
                    <span class="text-muted min-w-0 flex-1 truncate text-[11px]">
                      · {searchResults[vItem.index].title}
                    </span>
                  {/if}
                </div>
                <span class="mt-0.5 line-clamp-1 opacity-70">
                  {searchResults[vItem.index].excerpt || searchResults[vItem.index].path}
                </span>
              </button>
            {/if}
          {/each}
        </div>
      {/if}
    {:else if treeRows.length === 0}
      <p class="text-muted px-2 py-4 text-xs">暂无笔记</p>
    {:else}
      <div class="relative w-full" style="height: {virtualTotalSize}px;">
        {#each virtualItems as vItem (rowAt(vItem.index)?.key ?? vItem.index)}
          {#if rowAt(vItem.index)?.kind === "folder"}
            <div
              class="group hover:bg-hover absolute top-0 left-0 flex w-full items-center rounded-md transition-colors"
              style="height: {vItem.size}px; transform: translateY({vItem.start}px); padding-left: {(rowAt(vItem.index)?.depth ?? 0) * 12 + 4}px;"
            >
              <button
                type="button"
                onclick={() => {
                  const row = rowAt(vItem.index);
                  if (row && row.kind === "folder") toggleFolder(row.folderPath);
                }}
                class="text-muted hover:text-fg flex min-w-0 flex-1 items-center gap-1.5 px-1.5 py-1 text-left text-xs font-medium"
              >
                {#if rowAt(vItem.index)?.kind === "folder" && (rowAt(vItem.index) as Extract<SidebarTreeRow, { kind: "folder" }>).expanded}
                  <ChevronDown class="h-3.5 w-3.5 shrink-0 opacity-70" />
                {:else}
                  <ChevronRight class="h-3.5 w-3.5 shrink-0 opacity-70" />
                {/if}
                <Folder class="h-3.5 w-3.5 shrink-0 opacity-70" />
                <span class="truncate">
                  {(rowAt(vItem.index) as Extract<SidebarTreeRow, { kind: "folder" }>).name}
                </span>
                <span class="ml-auto pr-1 text-[10px] opacity-55">
                  {(rowAt(vItem.index) as Extract<SidebarTreeRow, { kind: "folder" }>).noteCount}
                </span>
              </button>
              <button
                type="button"
                onclick={() => {
                  const row = rowAt(vItem.index);
                  if (row && row.kind === "folder") {
                    if (!row.expanded) toggleFolder(row.folderPath);
                    oncreatenote(row.folderPath);
                  }
                }}
                class="mr-1 rounded p-1 opacity-0 transition-opacity group-hover:opacity-65 hover:!opacity-100"
                title="在此目录新建笔记"
              >
                <Plus class="h-3 w-3" />
              </button>
            </div>
          {:else if rowAt(vItem.index)?.kind === "note"}
            <div
              class={[
                "group hover:bg-hover absolute top-0 left-0 flex w-full items-center rounded-md transition-colors",
                activePath === (rowAt(vItem.index) as Extract<SidebarTreeRow, { kind: "note" }>).note.path &&
                  "bg-hover",
              ]}
              style="height: {vItem.size}px; transform: translateY({vItem.start}px); padding-left: {(rowAt(vItem.index)?.depth ?? 0) * 12 + 6}px;"
            >
              <button
                type="button"
                onclick={() => {
                  const row = rowAt(vItem.index);
                  if (row && row.kind === "note") onopennote(row.note.path);
                }}
                class="flex min-w-0 flex-1 items-center gap-2 px-2 py-1 text-left text-sm"
                title={noteHoverTooltip(
                  (rowAt(vItem.index) as Extract<SidebarTreeRow, { kind: "note" }>).note.path,
                  (rowAt(vItem.index) as Extract<SidebarTreeRow, { kind: "note" }>).note.title
                )}
              >
                <FileText class="h-3.5 w-3.5 shrink-0 opacity-60" />
                <span class="truncate">
                  {fileStemFromPath(
                    (rowAt(vItem.index) as Extract<SidebarTreeRow, { kind: "note" }>).note.path
                  )}
                </span>
              </button>
              <button
                type="button"
                onclick={() => {
                  const row = rowAt(vItem.index);
                  if (row && row.kind === "note") startRename(row.note.path);
                }}
                class="rounded p-1 opacity-0 transition-opacity group-hover:opacity-65 hover:!opacity-100"
                title="重命名 / 移动笔记"
              >
                <Pencil class="h-3 w-3" />
              </button>
              <button
                type="button"
                onclick={() => {
                  const row = rowAt(vItem.index);
                  if (row && row.kind === "note") onrequestdelete(row.note.path);
                }}
                class="mr-1 rounded p-1 opacity-0 transition-opacity group-hover:opacity-65 hover:!opacity-100"
                title="删除笔记"
              >
                <Trash2 class="h-3.5 w-3.5" />
              </button>
            </div>
          {/if}
        {/each}
      </div>
    {/if}
  </div>

  <div
    class="border-subtle text-muted flex items-center justify-between border-t px-3 py-2 text-[11px]"
  >
    <span>{notes.length} 篇</span>
    <span class="truncate pl-2" title={statusText}>{statusText}</span>
  </div>
</aside>
