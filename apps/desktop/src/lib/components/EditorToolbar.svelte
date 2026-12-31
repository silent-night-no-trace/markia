<script lang="ts">
  import {
    AlertTriangle,
    Command,
    Lock,
    Menu,
    Moon,
    Network,
    PanelLeftClose,
    PanelLeftOpen,
    PanelRightClose,
    PanelRightOpen,
    RefreshCw,
    Search,
    Settings,
    Sparkles,
    Sun,
  } from "lucide-svelte";
  import type {
    ConflictResolutionStrategy,
    SyncConflictRecord,
    ThemePreset,
  } from "../types";

  interface Props {
    activePath: string;
    wordCount: number | null;
    e2eeEnabled: boolean;
    syncBackendLabel: string;
    isSyncing: boolean;
    showSidebar: boolean;
    showInspector: boolean;
    isCompact: boolean;
    sourceMode: boolean;
    focusMode: boolean;
    typewriterMode: boolean;
    effectiveScheme: "light" | "dark";
    themePreset: ThemePreset;
    conflicts: SyncConflictRecord[];
    ontogglemobilesidebar: () => void;
    ontogglesidebar: () => void;
    onformatmarkdown: () => void;
    onopenfind: () => void;
    onopengraph: () => void;
    onopenpalette: () => void;
    ontriggersync: () => void;
    onopensettings: () => void;
    ontoggleinspector: () => void;
    ontoggletheme: () => void;
    oncommand: (cmdId: string) => void;
    onopenconflict: (path: string) => void;
    onresolveconflict: (id: number, strategy: ConflictResolutionStrategy) => void;
  }

  let {
    activePath,
    wordCount,
    e2eeEnabled,
    syncBackendLabel,
    isSyncing,
    showSidebar,
    showInspector,
    isCompact,
    sourceMode,
    focusMode,
    typewriterMode,
    effectiveScheme,
    themePreset,
    conflicts,
    ontogglemobilesidebar,
    ontogglesidebar,
    onformatmarkdown,
    onopenfind,
    onopengraph,
    onopenpalette,
    ontriggersync,
    onopensettings,
    ontoggleinspector,
    ontoggletheme,
    oncommand,
    onopenconflict,
    onresolveconflict,
  }: Props = $props();

  const presetNames: Record<ThemePreset, string> = {
    github: "GitHub",
    newsprint: "Newsprint",
    night: "Night",
    pixyll: "Pixyll",
    nord: "Nord",
    solarized: "Solarized",
  };
</script>

<header
  class="no-print border-subtle text-muted flex h-9 shrink-0 items-center justify-between border-b px-3 text-xs sm:px-4"
>
  <div class="flex min-w-0 items-center gap-1.5">
    {#if isCompact}
      <button
        type="button"
        onclick={ontogglemobilesidebar}
        class="hover:bg-hover rounded p-1.5 transition-colors"
        title="展开笔记列表"
      >
        <Menu class="h-4 w-4" />
      </button>
    {:else}
      <button
        type="button"
        onclick={ontogglesidebar}
        class="hover:bg-hover rounded p-1.5 transition-colors"
        title={showSidebar ? "隐藏左侧文件树 (⇧⌘L)" : "显示左侧文件树 (⇧⌘L)"}
      >
        {#if showSidebar}
          <PanelLeftClose class="h-3.5 w-3.5" />
        {:else}
          <PanelLeftOpen class="h-3.5 w-3.5" />
        {/if}
      </button>
    {/if}
    <span class="truncate font-mono">{activePath || "未选择笔记"}</span>
    {#if sourceMode}
      <button
        type="button"
        onclick={() => oncommand("view.source_mode")}
        class="bg-accent/15 text-accent hover:bg-accent/25 shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium"
        title="点击退出源代码模式 (⌘/)"
      >
        源码模式
      </button>
    {/if}
    {#if focusMode}
      <button
        type="button"
        onclick={() => oncommand("view.focus_mode")}
        class="bg-accent/15 text-accent hover:bg-accent/25 shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium"
        title="点击退出专注模式 (F8)"
      >
        专注
      </button>
    {/if}
    {#if typewriterMode}
      <button
        type="button"
        onclick={() => oncommand("view.typewriter_mode")}
        class="bg-accent/15 text-accent hover:bg-accent/25 shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium"
        title="点击退出打字机模式 (F9)"
      >
        打字机
      </button>
    {/if}
  </div>

  <div class="flex shrink-0 items-center gap-1">
    {#if wordCount !== null}
      <span class="mr-1.5 hidden sm:inline">{wordCount} 字</span>
    {/if}
    <button
      type="button"
      onmousedown={(e) => e.preventDefault()}
      onclick={onformatmarkdown}
      class="hover:bg-hover flex items-center gap-1 rounded px-1.5 py-1 transition-colors"
      title="修复选中内容或全文为规范 Markdown 格式 (⇧⌥F)"
    >
      <Sparkles class="h-3.5 w-3.5" />
      <span class="hidden lg:inline text-[11px]">格式修复</span>
    </button>
    <button
      type="button"
      onclick={onopenfind}
      class="hover:bg-hover rounded p-1.5 transition-colors"
      title="页内查找与替换 (⌘F)"
    >
      <Search class="h-3.5 w-3.5" />
    </button>
    <button
      type="button"
      onclick={onopengraph}
      class="hover:bg-hover rounded p-1.5 transition-colors"
      title="双链知识图谱 (⌘G)"
    >
      <Network class="h-3.5 w-3.5" />
    </button>
    <button
      type="button"
      onclick={ontoggletheme}
      class="hover:bg-hover rounded p-1.5 transition-colors"
      title={effectiveScheme === "dark"
        ? `切换为白天模式（当前主题：${presetNames[themePreset]}）`
        : `切换为夜间模式（当前主题：${presetNames[themePreset]}）`}
    >
      {#if effectiveScheme === "dark"}
        <Sun class="h-3.5 w-3.5" />
      {:else}
        <Moon class="h-3.5 w-3.5" />
      {/if}
    </button>
    <button
      type="button"
      onclick={onopenpalette}
      class="hover:bg-hover flex items-center gap-1 rounded px-2 py-1 transition-colors"
      title="全局命令与搜索面板 (⌘P)"
    >
      <Command class="h-3.5 w-3.5" />
      <span>P</span>
    </button>
    <button
      type="button"
      onclick={ontriggersync}
      class="hover:bg-hover flex items-center gap-1 rounded p-1.5 transition-colors"
      title={isSyncing
        ? "点击取消当前同步"
        : e2eeEnabled
          ? `立即执行 E2EE 加密 ${syncBackendLabel} 同步`
          : `立即执行 ${syncBackendLabel} 同步`}
    >
      {#if e2eeEnabled}
        <Lock class="h-3 w-3 opacity-80" />
      {/if}
      <RefreshCw class={`h-3.5 w-3.5 ${isSyncing ? "animate-spin" : ""}`} />
    </button>
    <button
      type="button"
      onclick={onopensettings}
      class="hover:bg-hover rounded p-1.5 transition-colors"
      title="图片存储、同步、AI 与检索设置 (⌘,)"
    >
      <Settings class="h-3.5 w-3.5" />
    </button>
    <button
      type="button"
      onclick={ontoggleinspector}
      class="hover:bg-hover rounded p-1.5 transition-colors"
      title={showInspector ? "收起右侧信息栏 (⇧⌘R)" : "展开右侧信息栏 (⇧⌘R)"}
    >
      {#if showInspector}
        <PanelRightClose class="h-3.5 w-3.5" />
      {:else}
        <PanelRightOpen class="h-3.5 w-3.5" />
      {/if}
    </button>
  </div>
</header>

{#if conflicts.length > 0}
  <div
    class="no-print border-subtle flex flex-wrap items-center justify-between gap-2 border-b bg-amber-500/10 px-4 py-2 text-xs text-amber-700 dark:text-amber-300"
  >
    <div class="flex min-w-0 items-center gap-2">
      <AlertTriangle class="h-4 w-4 shrink-0" />
      <span class="truncate">
        冲突保护中（共 {conflicts.length} 处）：
        <strong class="font-mono">{conflicts[0].original_path}</strong>
        与 {conflicts[0].remote_device_name} 修改冲突，解决前已暂停覆盖远端
      </span>
    </div>
    <div class="flex flex-wrap items-center gap-1.5">
      <button
        type="button"
        onclick={() => onopenconflict(conflicts[0].conflict_copy_path)}
        class="rounded border border-amber-500/40 px-2 py-0.5 hover:bg-amber-500/15"
      >
        查看远端副本
      </button>
      <button
        type="button"
        onclick={() => onresolveconflict(conflicts[0].id, "keep_local")}
        class="rounded border border-amber-500/40 px-2 py-0.5 hover:bg-amber-500/15"
        title="保留本地文件并自动清理冲突副本，下次同步推送本地版本"
      >
        保留本地
      </button>
      <button
        type="button"
        onclick={() => onresolveconflict(conflicts[0].id, "accept_remote")}
        class="rounded border border-amber-500/40 px-2 py-0.5 hover:bg-amber-500/15"
        title="采用远端副本内容覆盖原文件并清理冲突副本"
      >
        采用远端
      </button>
      <button
        type="button"
        onclick={() => onresolveconflict(conflicts[0].id, "keep_both")}
        class="rounded px-2 py-0.5 opacity-80 hover:opacity-100"
        title="保留两份文件并解除同步暂停"
      >
        保留两者
      </button>
    </div>
  </div>
{/if}
