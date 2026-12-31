<script lang="ts">
  import { createMarkdownEditor, type MarkdownEditorHandle } from "@markia/editor";
  import { Pane, PaneGroup, PaneResizer } from "paneforge";
  import { fade, fly } from "svelte/transition";
  import CommandPalette from "./lib/CommandPalette.svelte";
  import ConfirmDialog from "./lib/components/ConfirmDialog.svelte";
  import EditorToolbar from "./lib/components/EditorToolbar.svelte";
  import FindReplaceBar from "./lib/components/FindReplaceBar.svelte";
  import GraphModal from "./lib/components/GraphModal.svelte";
  import ImageActionMenu from "./lib/components/ImageActionMenu.svelte";
  import InspectorPane from "./lib/components/InspectorPane.svelte";
  import NoteRenameDialog from "./lib/components/NoteRenameDialog.svelte";
  import NoteSidebar from "./lib/components/NoteSidebar.svelte";
  import ShortcutHelpModal from "./lib/components/ShortcutHelpModal.svelte";
  import SettingsModal from "./lib/SettingsModal.svelte";
  import { WorkspaceStore } from "./lib/stores/workspace.svelte";

  const ws = new WorkspaceStore();

  let editorHost: HTMLDivElement | undefined = $state();
  let isCompactViewport = $state(false);
  let deleteConfirmOpen = $derived(ws.pendingDeletePath !== null);

  let persistentEditor: MarkdownEditorHandle | null = null;

  // Responsive breakpoint tracker (< 768px activates mobile single-column drawer mode + touch toolbar)
  $effect(() => {
    const mq = window.matchMedia("(max-width: 767px)");
    isCompactViewport = mq.matches;
    const onChange = (e: MediaQueryListEvent) => {
      isCompactViewport = e.matches;
      if (!e.matches) {
        ws.showMobileSidebar = false;
        ws.showMobileInspector = false;
      }
    };
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  });

  // Mobile virtual keyboard height tracker (`visualViewport` -> `--kb-offset`)
  $effect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    const updateKeyboardOffset = () => {
      const kbHeight = Math.max(0, Math.round(window.innerHeight - vv.height - vv.offsetTop));
      document.documentElement.style.setProperty("--kb-offset", `${kbHeight}px`);
    };
    updateKeyboardOffset();
    vv.addEventListener("resize", updateKeyboardOffset);
    vv.addEventListener("scroll", updateKeyboardOffset);
    return () => {
      vv.removeEventListener("resize", updateKeyboardOffset);
      vv.removeEventListener("scroll", updateKeyboardOffset);
      document.documentElement.style.removeProperty("--kb-offset");
    };
  });

  // App lifecycle flush & background auto-sync triggers
  $effect(() => {
    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") {
        void ws.flushAndWait();
      } else if (document.visibilityState === "visible") {
        ws.notifyAppVisibleOrFocused();
      }
    };
    const onWindowFocus = () => {
      ws.notifyAppVisibleOrFocused();
    };
    const onPageExit = () => {
      void ws.flushAndWait();
    };

    document.addEventListener("visibilitychange", onVisibilityChange);
    window.addEventListener("focus", onWindowFocus);
    window.addEventListener("pagehide", onPageExit);
    window.addEventListener("beforeunload", onPageExit);
    return () => {
      document.removeEventListener("visibilitychange", onVisibilityChange);
      window.removeEventListener("focus", onWindowFocus);
      window.removeEventListener("pagehide", onPageExit);
      window.removeEventListener("beforeunload", onPageExit);
    };
  });

  // Global keyboard shortcuts (idempotent with native OS menu accelerators via 55ms dedup in `ws.executeCommand`)
  $effect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      const key = e.key.toLowerCase();

      if (e.key === "F8") {
        e.preventDefault();
        ws.executeCommand("view.focus_mode");
      } else if (e.key === "F9") {
        e.preventDefault();
        ws.executeCommand("view.typewriter_mode");
      } else if (mod && key === "p") {
        // Both Cmd+P and Cmd+Shift+P open the Global Command Palette (freeing Cmd+K for Hyperlink!)
        e.preventDefault();
        ws.executeCommand("view.command_palette");
      } else if (mod && !e.shiftKey && !e.altKey && key === ",") {
        e.preventDefault();
        ws.executeCommand("app.settings");
      } else if (mod && !e.shiftKey && !e.altKey && key === "n") {
        e.preventDefault();
        ws.executeCommand("file.new_note");
      } else if (mod && e.shiftKey && !e.altKey && key === "n") {
        e.preventDefault();
        ws.executeCommand("file.quick_capture");
      } else if (mod && !e.shiftKey && e.altKey && e.code === "KeyN") {
        e.preventDefault();
        ws.executeCommand("file.quick_capture_hud");
      } else if (mod && !e.shiftKey && !e.altKey && key === "g") {
        e.preventDefault();
        ws.executeCommand("view.knowledge_graph");
      } else if (mod && !e.shiftKey && e.altKey && key === "d") {
        e.preventDefault();
        ws.executeCommand("file.daily_note");
      } else if (mod && !e.shiftKey && !e.altKey && key === "o") {
        e.preventDefault();
        ws.executeCommand("file.switch_vault");
      } else if (mod && e.shiftKey && !e.altKey && key === "l") {
        e.preventDefault();
        ws.executeCommand("view.toggle_sidebar");
      } else if (mod && e.shiftKey && !e.altKey && key === "r") {
        e.preventDefault();
        ws.executeCommand("view.toggle_inspector");
      } else if (mod && e.shiftKey && !e.altKey && key === "i") {
        e.preventDefault();
        ws.executeCommand("fmt.insert_local_image");
      } else if (mod && !e.shiftKey && !e.altKey && key === "/") {
        e.preventDefault();
        ws.executeCommand("view.source_mode");
      } else if (mod && !e.shiftKey && !e.altKey && key === "f") {
        e.preventDefault();
        ws.executeCommand("edit.find");
      } else if (mod && !e.shiftKey && e.altKey && key === "f") {
        e.preventDefault();
        ws.executeCommand("edit.find_replace");
      } else if (!mod && e.shiftKey && e.altKey && e.code === "KeyF") {
        e.preventDefault();
        ws.executeCommand("edit.format_markdown");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  // Initialize Vault, external watcher, native menu listener, system tray & close/quit flush handshake
  $effect(() => {
    let cleanup: (() => void) | undefined;
    void ws.initListeners().then((fn) => {
      cleanup = fn;
    });
    return () => {
      cleanup?.();
    };
  });

  // Create CodeMirror 6 instance ONCE and reparent its DOM across responsive/pane switches
  $effect(() => {
    const host = editorHost;
    if (!host) return;

    if (!persistentEditor) {
      persistentEditor = createMarkdownEditor({
        parent: host,
        initialPath: ws.activePath,
        initialDoc: ws.activeInitialDoc,
        debounceMs: 350,
        initialModes: {
          sourceMode: ws.sourceMode,
          focusMode: ws.focusMode,
          typewriterMode: ws.typewriterMode,
        },
        onSave: (path, content) => ws.saveNoteByPath(path, content),
        onWikiLinkClick: (target) => {
          void ws.handleWikiLinkClick(target);
        },
        onLinkClick: (href) => {
          void ws.handleMarkdownLinkClick(href);
        },
        onUploadAttachment: (file, notePath) => ws.uploadAttachment(file, notePath),
        resolveImageSrc: (rawSrc, notePath) => ws.resolveImageSrc(rawSrc, notePath),
        onImageAction: (req) => ws.handleImageActionRequest(req),
        onRequestFind: (withReplace) =>
          ws.executeCommand(withReplace ? "edit.find_replace" : "edit.find"),
        onToggleSourceModeShortcut: () => ws.executeCommand("view.source_mode"),
        onRequestFormatMarkdown: () => ws.executeCommand("edit.format_markdown"),
        autocomplete: {
          getNotes: () => ws.notes.map((n) => ({ path: n.path, title: n.title })),
          getTags: () =>
            ws.vaultTags.map((t) => ({ name: t.name, noteCount: t.note_count })),
          getNoteHeadings: (noteTarget) => ws.getNoteHeadingsForTarget(noteTarget),
        },
      });
      ws.setEditorHandle(persistentEditor);
    } else {
      persistentEditor.reparent(host);
    }
  });

  // Teardown CodeMirror 6 only when App root itself unmounts
  $effect(() => {
    return () => {
      if (persistentEditor) {
        persistentEditor.destroy();
        persistentEditor = null;
        ws.setEditorHandle(null);
      }
    };
  });

  // Debounced sidebar FTS5 search
  $effect(() => {
    const q = ws.searchQuery;
    if (!q.trim()) {
      ws.searchResults = [];
      return;
    }
    let cancelled = false;
    const timer = setTimeout(() => {
      void ws.queryNotes(q).then((res) => {
        if (!cancelled) {
          ws.searchResults = res;
        }
      });
    }, 80);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  });

  function toggleInspector() {
    if (isCompactViewport) {
      ws.showMobileInspector = !ws.showMobileInspector;
    } else {
      ws.toggleInspectorPanel();
    }
  }
</script>

{#snippet editorWorkspace()}
  <main class="flex h-full min-w-0 flex-col">
    <EditorToolbar
      activePath={ws.activePath}
      wordCount={ws.activeMeta ? ws.activeMeta.word_count : null}
      e2eeEnabled={ws.unifiedSyncConfig.e2ee_enabled}
      syncBackendLabel={ws.syncBackendLabel()}
      isSyncing={ws.isSyncing}
      showSidebar={ws.showSidebar}
      showInspector={isCompactViewport ? ws.showMobileInspector : ws.showInspector}
      isCompact={isCompactViewport}
      sourceMode={ws.sourceMode}
      focusMode={ws.focusMode}
      typewriterMode={ws.typewriterMode}
      effectiveScheme={ws.effectiveScheme}
      themePreset={ws.themePreset}
      conflicts={ws.conflicts}
      ontogglemobilesidebar={() => (ws.showMobileSidebar = !ws.showMobileSidebar)}
      ontogglesidebar={() => ws.toggleSidebar()}
      onformatmarkdown={() => ws.executeCommand("edit.format_markdown")}
      onopenfind={() => ws.openFindBar(false)}
      onopengraph={() => (ws.showGraphModal = true)}
      onopenpalette={() => (ws.showPalette = true)}
      ontriggersync={() => void ws.triggerSync()}
      onopensettings={() => (ws.showSettings = true)}
      ontoggleinspector={toggleInspector}
      ontoggletheme={() => ws.toggleLightDark()}
      oncommand={(cmdId) => ws.executeCommand(cmdId)}
      onopenconflict={(path) => void ws.openNote(path)}
      onresolveconflict={(id, strategy) => void ws.resolveConflictWithStrategy(id, strategy)}
    />

    <div class="relative min-h-0 flex-1 overflow-hidden">
      <FindReplaceBar
        open={ws.showFindBar}
        showReplace={ws.showFindReplaceRow}
        matchCurrent={ws.findMatchCurrent}
        matchTotal={ws.findMatchTotal}
        onquerychange={(q, cs) => ws.updateFindQuery(q, cs)}
        onnext={() => ws.stepFind("next")}
        onprev={() => ws.stepFind("prev")}
        onreplacecurrent={(rep) => ws.replaceFindCurrent(rep)}
        onreplaceall={(rep) => ws.replaceFindAll(rep)}
        ontogglereplace={() => (ws.showFindReplaceRow = !ws.showFindReplaceRow)}
        onclose={() => ws.closeFindBar()}
      />

      <div bind:this={editorHost} class="h-full w-full overflow-hidden select-text"></div>
    </div>

    {#if isCompactViewport}
      <!-- Mobile / narrow-viewport touch Markdown quick-insert bar (pinned above virtual keyboard) -->
      <div
        class="no-print border-subtle bg-sidebar safe-bottom flex h-9 shrink-0 items-center gap-1.5 overflow-x-auto border-t px-3 text-xs font-mono"
        style="margin-bottom: var(--kb-offset, 0px);"
      >
        <button
          type="button"
          onclick={() => ws.executeCommand("para.h1")}
          class="hover:bg-hover rounded px-2 py-1"
        >
          H1
        </button>
        <button
          type="button"
          onclick={() => ws.executeCommand("para.h2")}
          class="hover:bg-hover rounded px-2 py-1"
        >
          H2
        </button>
        <button
          type="button"
          onclick={() => ws.executeCommand("fmt.bold")}
          class="hover:bg-hover rounded px-2 py-1 font-bold"
        >
          B
        </button>
        <button
          type="button"
          onclick={() => ws.executeCommand("fmt.wikilink")}
          class="hover:bg-hover rounded px-2 py-1"
        >
          [[]]
        </button>
        <button
          type="button"
          onclick={() => ws.executeCommand("para.task_list")}
          class="hover:bg-hover rounded px-2 py-1"
        >
          [ ]
        </button>
        <button
          type="button"
          onclick={() => ws.executeCommand("fmt.inline_code")}
          class="hover:bg-hover rounded px-2 py-1"
        >
          `code`
        </button>
        <button
          type="button"
          onclick={() => ws.insertEditorSnippet("#")}
          class="hover:bg-hover rounded px-2 py-1"
        >
          #tag
        </button>
      </div>
    {/if}
  </main>
{/snippet}

<div class="safe-top flex h-dvh w-screen flex-col overflow-hidden select-none">
  <div class="min-h-0 flex-1 overflow-hidden">
    {#if isCompactViewport}
      <!-- Single-column responsive layout with slide-over drawers for narrow/mobile viewports -->
      <div class="relative h-full w-full">
        {@render editorWorkspace()}

        {#if ws.showMobileSidebar}
          <button
            type="button"
            aria-label="关闭侧边栏"
            transition:fade={{ duration: 140 }}
            onclick={() => (ws.showMobileSidebar = false)}
            class="fixed inset-0 z-40 bg-black/40"
          ></button>
          <div
            transition:fly={{ x: -260, duration: 180 }}
            class="safe-top safe-bottom fixed inset-y-0 left-0 z-50 w-72 max-w-[82vw] shadow-2xl"
          >
            <NoteSidebar
              notes={ws.notes}
              activePath={ws.activePath}
              searchQuery={ws.searchQuery}
              searchResults={ws.searchResults}
              statusText={ws.statusText}
              onsearchchange={(q) => (ws.searchQuery = q)}
              onopennote={(path) => void ws.openNote(path)}
              oncreatenote={(folder) => void ws.createNewNote("未命名笔记", undefined, folder)}
              onquickcapture={() => void ws.createQuickCaptureNote()}
              onopendaily={() => void ws.openDailyNote()}
              onrenamenote={(oldPath, newPath) => ws.renameNote(oldPath, newPath)}
              onrequestdelete={(path) => ws.requestDeleteNote(path)}
            />
          </div>
        {/if}

        {#if ws.showMobileInspector}
          <button
            type="button"
            aria-label="关闭信息栏"
            transition:fade={{ duration: 140 }}
            onclick={() => (ws.showMobileInspector = false)}
            class="fixed inset-0 z-40 bg-black/40"
          ></button>
          <div
            transition:fly={{ x: 260, duration: 180 }}
            class="safe-top safe-bottom fixed inset-y-0 right-0 z-50 w-72 max-w-[82vw] shadow-2xl"
          >
            <InspectorPane
              activePath={ws.activePath}
              activeMeta={ws.activeMeta}
              aiBusy={ws.aiBusy}
              aiSummary={ws.aiSummary}
              aiError={ws.aiError}
              onscrolltoline={(line) => {
                ws.showMobileInspector = false;
                ws.scrollToLine(line);
              }}
              onkeywordclick={(kw) => {
                ws.showMobileInspector = false;
                ws.showMobileSidebar = true;
                ws.searchQuery = kw;
              }}
              ontriggeraikeywords={() => void ws.triggerAiKeywords()}
              ontriggeraitags={() => void ws.triggerAiAutoTag()}
              ontriggeraisummarize={() => void ws.triggerAiSummarize()}
              onopengraph={() => {
                ws.showMobileInspector = false;
                ws.showGraphModal = true;
              }}
              onopennote={(path) => {
                ws.showMobileInspector = false;
                void ws.openNote(path);
              }}
            />
          </div>
        {/if}
      </div>
    {:else}
      <!-- Desktop 3-column resizable workspace with collapsible left/right panes -->
      <PaneGroup
        direction="horizontal"
        autoSaveId="markia-desktop-layout"
        class="h-full w-full"
      >
        {#if ws.showSidebar}
          <Pane order={1} defaultSize={20} minSize={14} maxSize={34} class="no-print">
            <NoteSidebar
              notes={ws.notes}
              activePath={ws.activePath}
              searchQuery={ws.searchQuery}
              searchResults={ws.searchResults}
              statusText={ws.statusText}
              onsearchchange={(q) => (ws.searchQuery = q)}
              onopennote={(path) => void ws.openNote(path)}
              oncreatenote={(folder) => void ws.createNewNote("未命名笔记", undefined, folder)}
              onquickcapture={() => void ws.createQuickCaptureNote()}
              onopendaily={() => void ws.openDailyNote()}
              onrenamenote={(oldPath, newPath) => ws.renameNote(oldPath, newPath)}
              onrequestdelete={(path) => ws.requestDeleteNote(path)}
            />
          </Pane>

          <PaneResizer
            class="no-print hover:bg-accent/40 active:bg-accent/60 w-1 shrink-0 cursor-col-resize bg-transparent transition-colors"
          />
        {/if}

        <Pane order={2} defaultSize={58} minSize={35}>
          {@render editorWorkspace()}
        </Pane>

        {#if ws.showInspector}
          <PaneResizer
            class="no-print hover:bg-accent/40 active:bg-accent/60 w-1 shrink-0 cursor-col-resize bg-transparent transition-colors"
          />
          <Pane order={3} defaultSize={22} minSize={15} maxSize={36} class="no-print">
            <InspectorPane
              activePath={ws.activePath}
              activeMeta={ws.activeMeta}
              aiBusy={ws.aiBusy}
              aiSummary={ws.aiSummary}
              aiError={ws.aiError}
              onscrolltoline={(line) => ws.scrollToLine(line)}
              onkeywordclick={(kw) => (ws.searchQuery = kw)}
              ontriggeraikeywords={() => void ws.triggerAiKeywords()}
              ontriggeraitags={() => void ws.triggerAiAutoTag()}
              ontriggeraisummarize={() => void ws.triggerAiSummarize()}
              onopengraph={() => (ws.showGraphModal = true)}
              onopennote={(path) => void ws.openNote(path)}
            />
          </Pane>
        {/if}
      </PaneGroup>
    {/if}
  </div>
</div>

<CommandPalette
  bind:open={ws.showPalette}
  onclose={() => (ws.showPalette = false)}
  onselectnote={(path) => void ws.openNote(path)}
  oncreatenote={() => void ws.createNewNote()}
  onopendaily={() => void ws.openDailyNote()}
  ontriggersync={() => void ws.triggerSync()}
  onopensettings={() => (ws.showSettings = true)}
  oncycletheme={() => ws.cycleThemeMode()}
  oncyclethemepreset={() => ws.cycleThemePreset()}
  ontogglesourcemode={() => ws.toggleSourceMode()}
  onformatmarkdown={() => ws.executeCommand("edit.format_markdown")}
  onarchiveexternalimages={() => void ws.archiveCurrentNoteExternalImages()}
  onopengraph={() => (ws.showGraphModal = true)}
  onopenquickhud={() => void ws.toggleQuickCaptureHud()}
  onsearch={(q) => ws.queryNotes(q)}
/>

<SettingsModal
  bind:open={ws.showSettings}
  vaultRoot={ws.vaultRoot}
  imageSettings={ws.imageSettings}
  unifiedSyncConfig={ws.unifiedSyncConfig}
  clipperSettings={ws.clipperSettings}
  keywordSettings={ws.keywordSettings}
  aiConfig={ws.aiConfig}
  embeddingBusy={ws.embeddingBusy}
  embeddingStatus={ws.embeddingStatus}
  onclose={() => (ws.showSettings = false)}
  onpickdirectory={(dir, prompt) => ws.pickDirectoryDialog(dir, prompt)}
  onswitchvault={(root) => ws.switchVault(root)}
  onsaveimages={(imgCfg) => ws.saveImageSettings(imgCfg)}
  onsaveunifiedsync={(cfg) => ws.saveUnifiedSyncConfig(cfg)}
  onsaveclipper={(cfg) => ws.saveClipperSettings(cfg)}
  onsavekeywords={(kw) => ws.saveKeywordSettings(kw)}
  onsaveai={(cfg) => ws.saveAiConfig(cfg)}
  onbuildembeddings={() => ws.triggerBuildEmbeddings()}
  onstartgithubdevice={(cid) => ws.startGitHubDeviceFlow(cid)}
  onpollgithubdevice={(cid, code) => ws.pollGitHubDeviceFlow(cid, code)}
  onopenexternalurl={(url) => ws.openExternalUrl(url)}
/>

<GraphModal
  bind:open={ws.showGraphModal}
  activePath={ws.activePath}
  onfetchgraph={(center, hops) => ws.fetchKnowledgeGraph(center, hops)}
  onselectnote={(node) => ws.handleGraphSelectNode(node)}
  onclose={() => (ws.showGraphModal = false)}
/>

<ImageActionMenu
  request={ws.activeImageRequest}
  activeNotePath={ws.activePath}
  defaultCustomDir={ws.imageSettings.custom_dir}
  onclose={() => (ws.activeImageRequest = null)}
  onpickdirectory={(dir) => ws.pickDirectoryDialog(dir, "选择图片存储目录")}
  onarchivequick={(req) => ws.performQuickArchiveImage(req)}
  oncopyimage={(req, mode, dir) => ws.performCopyImage(req, mode, dir)}
  onmoveimage={(req, mode, dir, all) => ws.performMoveImage(req, mode, dir, all)}
  onrenameimage={(req, name, alt, all) => ws.performRenameImage(req, name, alt, all)}
  onrevealinfinder={(req) => ws.revealImageInFinder(req)}
/>

<NoteRenameDialog
  bind:open={ws.showRenameDialog}
  currentPath={ws.activePath}
  autoFollowAssets={ws.imageSettings.auto_follow_note_rename}
  onconfirm={(nextPath) => ws.renameNote(ws.activePath, nextPath)}
  onclose={() => (ws.showRenameDialog = false)}
/>

<ShortcutHelpModal
  bind:open={ws.showShortcutsHelp}
  onclose={() => (ws.showShortcutsHelp = false)}
/>

<ConfirmDialog
  open={deleteConfirmOpen}
  notePath={ws.pendingDeletePath}
  onconfirm={() => void ws.confirmDeleteNote()}
  oncancel={() => (ws.pendingDeletePath = null)}
/>
