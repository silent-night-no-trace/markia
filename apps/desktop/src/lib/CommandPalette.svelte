<script lang="ts">
  import { Dialog } from "bits-ui";
  import {
    Archive,
    CalendarDays,
    Code2,
    FilePlus2,
    Network,
    Palette,
    RefreshCw,
    Search,
    Settings,
    Sparkles,
    SunMoon,
    Zap,
  } from "lucide-svelte";
  import { fileStemFromPath, hasDistinctHeadingTitle } from "./note-label";

  interface SearchHit {
    path: string;
    title: string;
    excerpt: string;
  }

  interface Props {
    open: boolean;
    onclose: () => void;
    onselectnote: (path: string) => void;
    oncreatenote: () => void;
    onopendaily: () => void;
    ontriggersync: () => void;
    onopensettings: () => void;
    oncycletheme: () => void;
    oncyclethemepreset?: () => void;
    ontogglesourcemode?: () => void;
    onformatmarkdown?: () => void;
    onarchiveexternalimages?: () => void;
    onopengraph?: () => void;
    onopenquickhud?: () => void;
    onsearch: (query: string) => Promise<SearchHit[]>;
  }

  let {
    open = $bindable(false),
    onclose,
    onselectnote,
    oncreatenote,
    onopendaily,
    ontriggersync,
    onopensettings,
    oncycletheme,
    oncyclethemepreset,
    ontogglesourcemode,
    onformatmarkdown,
    onarchiveexternalimages,
    onopengraph,
    onopenquickhud,
    onsearch,
  }: Props = $props();

  let query = $state("");
  let hits = $state.raw<SearchHit[]>([]);
  let selectedIdx = $state(0);
  let inputEl: HTMLInputElement | undefined = $state();

  const quickActions = [
    {
      id: "daily",
      label: "打开今日日记 (Daily Note)",
      icon: CalendarDays,
      run: () => onopendaily(),
    },
    { id: "new", label: "新建空白笔记", icon: FilePlus2, run: () => oncreatenote() },
    {
      id: "quick_hud",
      label: "打开悬浮速记小窗 (⌥⌘N)",
      icon: Zap,
      run: () => onopenquickhud?.(),
    },
    {
      id: "graph",
      label: "打开双链知识图谱 (⌘G)",
      icon: Network,
      run: () => onopengraph?.(),
    },
    {
      id: "format_md",
      label: "修复 Markdown 格式（选中内容 / 全文） (⇧⌥F)",
      icon: Sparkles,
      run: () => onformatmarkdown?.(),
    },
    {
      id: "source",
      label: "切换源代码模式 / 实时预览 (⌘/)",
      icon: Code2,
      run: () => ontogglesourcemode?.(),
    },
    {
      id: "archive_imgs",
      label: "将本篇外部图片一键归档至同级 .assets 目录",
      icon: Archive,
      run: () => onarchiveexternalimages?.(),
    },
    {
      id: "preset",
      label: "切换主题风格预设 (GitHub / Newsprint / Night / Nord...)",
      icon: Palette,
      run: () => oncyclethemepreset?.(),
    },
    { id: "theme", label: "切换明暗外观 (System / Light / Dark)", icon: SunMoon, run: () => oncycletheme() },
    { id: "sync", label: "立即执行云同步 (WebDAV / S3 / GitHub)", icon: RefreshCw, run: () => ontriggersync() },
    { id: "settings", label: "打开多云同步、AI 向量、剪藏与图片设置 (⌘,)", icon: Settings, run: () => onopensettings() },
  ];

  let visibleActions = $derived(
    query.trim()
      ? quickActions.filter((a) => a.label.toLowerCase().includes(query.trim().toLowerCase()))
      : quickActions
  );

  let totalItems = $derived(visibleActions.length + hits.length);

  $effect(() => {
    if (open) {
      query = "";
      hits = [];
      selectedIdx = 0;
      queueMicrotask(() => inputEl?.focus());
    }
  });

  $effect(() => {
    const q = query.trim();
    if (!open || !q) {
      hits = [];
      selectedIdx = 0;
      return;
    }
    let cancelled = false;
    const timer = setTimeout(() => {
      void onsearch(q).then((res) => {
        if (!cancelled) {
          hits = res.slice(0, 15);
          selectedIdx = 0;
        }
      });
    }, 80);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  });

  function executeSelected() {
    if (selectedIdx < visibleActions.length) {
      visibleActions[selectedIdx]?.run();
      open = false;
      onclose();
      return;
    }
    const noteHit = hits[selectedIdx - visibleActions.length];
    if (noteHit) {
      onselectnote(noteHit.path);
      open = false;
      onclose();
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (totalItems > 0) selectedIdx = (selectedIdx + 1) % totalItems;
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (totalItems > 0) selectedIdx = (selectedIdx - 1 + totalItems) % totalItems;
    } else if (e.key === "Enter") {
      e.preventDefault();
      executeSelected();
    }
  }
</script>

<Dialog.Root
  bind:open
  onOpenChange={(next) => {
    if (!next) onclose();
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/40 backdrop-blur-[2px]" />
    <Dialog.Content
      onkeydown={handleKeydown}
      class="bg-canvas border-subtle fixed top-24 left-1/2 z-50 w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 overflow-hidden rounded-xl border shadow-2xl outline-none"
    >
      <Dialog.Title class="sr-only">全局命令面板</Dialog.Title>
      <div class="border-subtle flex items-center gap-2.5 border-b px-4 py-3">
        <Search class="h-4 w-4 opacity-60" />
        <input
          bind:this={inputEl}
          type="text"
          bind:value={query}
          placeholder="输入命令、文件名、标题或关键词..."
          class="w-full bg-transparent text-sm outline-none"
        />
        <kbd class="border-subtle text-muted rounded border px-1.5 py-0.5 text-[10px]">
          ESC
        </kbd>
      </div>

      <div class="max-h-80 overflow-y-auto p-2">
        {#if visibleActions.length > 0}
          <div class="text-muted px-2 py-1 text-[11px] font-medium">快捷操作</div>
          {#each visibleActions as act, idx (act.id)}
            <button
              type="button"
              onclick={() => {
                act.run();
                open = false;
                onclose();
              }}
              class={[
                "flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition-colors",
                selectedIdx === idx && "bg-hover",
              ]}
              onmouseenter={() => (selectedIdx = idx)}
            >
              <act.icon class="h-3.5 w-3.5 opacity-75" />
              <span>{act.label}</span>
            </button>
          {/each}
        {/if}

        {#if hits.length > 0}
          <div class="text-muted mt-2 px-2 py-1 text-[11px] font-medium">匹配笔记</div>
          {#each hits as hit, i (hit.path)}
            <button
              type="button"
              onclick={() => {
                onselectnote(hit.path);
                open = false;
                onclose();
              }}
              class={[
                "flex w-full flex-col rounded-lg px-2.5 py-2 text-left text-xs transition-colors",
                selectedIdx === visibleActions.length + i && "bg-hover",
              ]}
              onmouseenter={() => (selectedIdx = visibleActions.length + i)}
            >
              <div class="flex min-w-0 items-center gap-1.5">
                <span class="truncate font-medium">{fileStemFromPath(hit.path)}</span>
                {#if hasDistinctHeadingTitle(hit.path, hit.title)}
                  <span class="text-muted truncate text-[11px]">· {hit.title}</span>
                {/if}
              </div>
              <span class="mt-0.5 truncate font-mono text-[11px] opacity-60">{hit.path}</span>
            </button>
          {/each}
        {/if}

        {#if totalItems === 0}
          <p class="text-muted py-6 text-center text-xs">无匹配命令或笔记</p>
        {/if}
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
