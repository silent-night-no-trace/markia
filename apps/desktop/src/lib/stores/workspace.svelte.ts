import type {
  EditorFormattingCommandId,
  FindMatchSummary,
  ImageActionRequest,
  MarkdownEditorHandle,
} from "@markia/editor";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AiAutoTagResponse,
  AiConfig,
  AiKeywordsResponse,
  BatchArchiveResponse,
  ConflictResolutionStrategy,
  DocumentMeta,
  EditorWidthMode,
  EmbeddingIndexReport,
  GitHubDeviceCodeResponse,
  GitHubDevicePollOutcome,
  GraphNode,
  ImageAssetSettings,
  ImageOpResponse,
  ImageSaveMode,
  KeywordSettings,
  KnowledgeGraphData,
  NoteSummary,
  SearchResult,
  SyncConflictRecord,
  SyncReport,
  TagSummary,
  ThemeMode,
  ThemePreset,
  UnifiedSyncConfig,
  WebClipperSettings,
  WebDavConfig,
} from "../types";

const DEFAULT_WELCOME =
  "---\ntitle: 欢迎使用 Markia\ntags: [markia, local-first]\nkeywords: [纯文本, 三方合并]\n---\n\n# 欢迎使用 Markia\n\n采用 **Tauri v2 + Rust + Svelte 5 + CodeMirror 6** 构建。\n\n- [x] 本地 `.md` 文件夹直读与增量索引（SQLite WAL 缓存与 Vault 目录彻底隔离）\n- [x] 中文 2-gram 毫秒级全文检索与零配置关键词提取\n- [x] 支持粘贴/拖拽图片直存同级 `./<笔记名>.assets/` 目录（防系统清理、重命名自动跟随、支持 `<img style=\"zoom:50%;\">` 缩放）\n- [ ] 在顶部“主题”菜单切换 6 套经典主题，或按 `Cmd+P` 唤起全局命令面板\n\n试试点击双链：[[同步架构]]，按 `Cmd+/` 切换源代码模式，或按 `Cmd+Shift+N` 快速速记。\n";

const AUTO_SYNC_IDLE_MS = 20_000;
const AUTO_SYNC_FOCUS_COOLDOWN_MS = 60_000;
const AUTO_AI_KEYWORDS_IDLE_MS = 8_000;

const THEME_PRESET_ORDER: ThemePreset[] = [
  "github",
  "newsprint",
  "night",
  "pixyll",
  "nord",
  "solarized",
];

const FORMATTING_COMMAND_IDS = new Set<string>([
  "edit.undo",
  "edit.redo",
  "para.h1",
  "para.h2",
  "para.h3",
  "para.h4",
  "para.h5",
  "para.h6",
  "para.paragraph",
  "para.promote",
  "para.demote",
  "para.table",
  "para.code_block",
  "para.math_block",
  "para.blockquote",
  "para.ordered_list",
  "para.bullet_list",
  "para.task_list",
  "para.task_toggle",
  "para.hr",
  "fmt.bold",
  "fmt.italic",
  "fmt.underline",
  "fmt.inline_code",
  "fmt.strikethrough",
  "fmt.highlight",
  "fmt.hyperlink",
  "fmt.wikilink",
  "fmt.clear",
]);

function readLocalStorageString(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeLocalStorageString(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Ignore storage restrictions
  }
}

function loadStoredThemeMode(): ThemeMode {
  const saved = readLocalStorageString("markia.theme") ?? readLocalStorageString("opennote.theme");
  if (saved === "light" || saved === "dark" || saved === "system") {
    return saved;
  }
  return "system";
}

function loadStoredThemePreset(): ThemePreset {
  const saved =
    readLocalStorageString("markia.themePreset") ?? readLocalStorageString("opennote.themePreset");
  if (saved && (THEME_PRESET_ORDER as string[]).includes(saved)) {
    return saved as ThemePreset;
  }
  return "github";
}

function loadStoredWidthMode(): EditorWidthMode {
  const saved =
    readLocalStorageString("markia.editorWidth") ?? readLocalStorageString("opennote.editorWidth");
  if (saved === "standard" || saved === "wide" || saved === "full") {
    return saved;
  }
  return "standard";
}

function loadStoredFontSize(): number {
  const raw = Number(
    readLocalStorageString("markia.editorFontSize") ??
      readLocalStorageString("opennote.editorFontSize"),
  );
  if (Number.isFinite(raw) && raw >= 12 && raw <= 24) {
    return raw;
  }
  return 15;
}

function loadStoredBool(key: string, fallback: boolean, legacyKey?: string): boolean {
  const raw = readLocalStorageString(key) ?? (legacyKey ? readLocalStorageString(legacyKey) : null);
  if (raw === "true") return true;
  if (raw === "false") return false;
  return fallback;
}

function arrayBufferToBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  const chunkSize = 0x8000;
  let binary = "";
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

export class WorkspaceStore {
  vaultRoot = $state<string>("");
  /** `$state.raw` avoids deep Proxy overhead on 10,000+ note items */
  notes = $state.raw<NoteSummary[]>([]);
  activePath = $state<string>("");
  activeInitialDoc = $state<string>("");
  activeMeta = $state.raw<DocumentMeta | null>(null);

  searchQuery = $state<string>("");
  searchResults = $state.raw<SearchResult[]>([]);
  conflicts = $state.raw<SyncConflictRecord[]>([]);

  aiSummary = $state<string>("");
  aiBusy = $state<boolean>(false);
  aiError = $state<string>("");

  showSidebar = $state<boolean>(loadStoredBool("markia.showSidebar", true, "opennote.showSidebar"));
  showInspector = $state<boolean>(
    loadStoredBool("markia.showInspector", true, "opennote.showInspector"),
  );
  showMobileSidebar = $state<boolean>(false);
  showMobileInspector = $state<boolean>(false);
  showPalette = $state<boolean>(false);
  showSettings = $state<boolean>(false);
  showGraphModal = $state<boolean>(false);
  showShortcutsHelp = $state<boolean>(false);
  showRenameDialog = $state<boolean>(false);
  pendingDeletePath = $state<string | null>(null);

  vaultTags = $state.raw<TagSummary[]>([]);
  embeddingBusy = $state<boolean>(false);
  embeddingStatus = $state<string>("");

  // In-note Find & Replace state
  showFindBar = $state<boolean>(false);
  showFindReplaceRow = $state<boolean>(false);
  findMatchCurrent = $state<number>(0);
  findMatchTotal = $state<number>(0);

  // Active Image Action Request (from floating pill or right-click on rendered image)
  activeImageRequest = $state.raw<ImageActionRequest | null>(null);

  // Writing Modes (`⌘/` Source Mode, `F8` Focus Mode, `F9` Typewriter Mode)
  sourceMode = $state<boolean>(false);
  focusMode = $state<boolean>(false);
  typewriterMode = $state<boolean>(false);

  // Theme & Typography Preferences
  themeMode = $state<ThemeMode>(loadStoredThemeMode());
  themePreset = $state<ThemePreset>(loadStoredThemePreset());
  effectiveScheme = $state<"light" | "dark">("light");
  editorWidthMode = $state<EditorWidthMode>(loadStoredWidthMode());
  editorFontSize = $state<number>(loadStoredFontSize());
  private lastDualSchemePreset: ThemePreset =
    this.themePreset !== "night" ? this.themePreset : "github";

  isSyncing = $state<boolean>(false);
  statusText = $state<string>("初始化中...");
  isTauriRuntime = $state<boolean>(true);

  imageSettings = $state<ImageAssetSettings>({
    save_mode: "sibling_assets",
    custom_dir: "",
    prefer_relative_path: true,
    auto_follow_note_rename: true,
  });

  syncConfig = $state<WebDavConfig>({
    enabled: false,
    base_url: "",
    username: "",
    password: "",
    device_name: "Markia-Desktop",
    e2ee_enabled: false,
    e2ee_passphrase: "",
  });

  unifiedSyncConfig = $state<UnifiedSyncConfig>({
    backend: "webdav",
    enabled: false,
    device_name: "Markia-Desktop",
    e2ee_enabled: false,
    e2ee_passphrase: "",
    webdav_base_url: "",
    webdav_username: "",
    webdav_password: "",
    s3_endpoint: "",
    s3_region: "auto",
    s3_bucket: "",
    s3_prefix: "",
    s3_access_key_id: "",
    s3_secret_access_key: "",
    s3_force_path_style: true,
    github_api_base_url: "https://api.github.com",
    github_owner: "",
    github_repo: "",
    github_branch: "main",
    github_prefix: "",
    github_token: "",
    github_oauth_client_id: "",
  });

  clipperSettings = $state<WebClipperSettings>({
    enabled: false,
    port: 27123,
    target_folder: "clips",
    auth_token: "",
  });

  keywordSettings = $state<KeywordSettings>({
    local_keyword_extract: true,
    ai_auto_keyword_extract: false,
    write_keywords_to_frontmatter: false,
  });

  aiConfig = $state<AiConfig>({
    enabled: false,
    base_url: "",
    api_key: "",
    model: "gpt-4o-mini",
    embedding_model: "",
    auto_background_organize: false,
  });

  private fallbackStore: Record<string, string> = {
    "welcome.md": DEFAULT_WELCOME,
  };
  private editorHandle: MarkdownEditorHandle | null = null;
  private openRequestSeq = 0;
  private inFlightSaves = new Set<Promise<void>>();

  private autoSyncTimer: ReturnType<typeof setTimeout> | null = null;
  private autoSyncFailures = 0;
  private lastSyncCompletedAt = 0;

  private autoAiTimer: ReturnType<typeof setTimeout> | null = null;
  private lastAutoAiSignatureByPath = new Map<string, string>();

  // 45ms deduplication guard preventing macOS native menu accelerators + WebView keymaps from double-firing
  private lastCmdId = "";
  private lastCmdTs = 0;

  setEditorHandle(handle: MarkdownEditorHandle | null) {
    this.editorHandle = handle;
    if (handle) {
      handle.setModes({
        sourceMode: this.sourceMode,
        focusMode: this.focusMode,
        typewriterMode: this.typewriterMode,
      });
      if (this.activePath) {
        void handle.openDocument(this.activePath, this.activeInitialDoc);
      }
    }
  }

  async flushAndWait(): Promise<void> {
    if (this.editorHandle) {
      await this.editorHandle.flush();
    }
    if (this.inFlightSaves.size > 0) {
      await Promise.allSettled([...this.inFlightSaves]);
    }
  }

  insertEditorSnippet(prefix: string, suffix = "") {
    this.editorHandle?.insertSnippet(prefix, suffix);
  }

  scrollToLine(lineNumber: number) {
    this.editorHandle?.scrollToLine(lineNumber);
  }

  syncNativeMenuState() {
    if (!this.isTauriRuntime) return;
    void invoke("sync_native_menu_state", {
      payload: {
        themeMode: this.themeMode,
        themePreset: this.themePreset,
        sourceMode: this.sourceMode,
        focusMode: this.focusMode,
        typewriterMode: this.typewriterMode,
        showSidebar: this.showSidebar,
        showInspector: this.showInspector,
        editorWidthMode: this.editorWidthMode,
      },
    }).catch(() => {
      // Ignore outside Tauri runtime
    });
  }

  setThemeMode(next: ThemeMode) {
    this.themeMode = next;
    writeLocalStorageString("markia.theme", next);
    // `Night` is a pure-dark theme; if user explicitly asks for Light mode, restore last dual-scheme preset
    if (next === "light" && this.themePreset === "night") {
      this.themePreset = this.lastDualSchemePreset;
      writeLocalStorageString("markia.themePreset", this.themePreset);
    }
    this.applyThemeToDocument();
  }

  setThemePreset(preset: ThemePreset) {
    this.themePreset = preset;
    writeLocalStorageString("markia.themePreset", preset);
    if (preset !== "night") {
      this.lastDualSchemePreset = preset;
    } else if (this.themeMode === "light") {
      this.themeMode = "dark";
      writeLocalStorageString("markia.theme", "dark");
    }
    this.applyThemeToDocument();
  }

  /**
   * Instant 1-click Day <-> Night toggle for the editor toolbar button
   * (no intermediate "Follow System" step; "Follow System" lives in the top OS `主题` menu).
   */
  toggleLightDark() {
    const next: ThemeMode = this.effectiveScheme === "dark" ? "light" : "dark";
    this.setThemeMode(next);
  }

  cycleThemeMode() {
    const order: ThemeMode[] = ["system", "light", "dark"];
    const idx = order.indexOf(this.themeMode);
    this.setThemeMode(order[(idx + 1) % order.length]);
  }

  cycleThemePreset() {
    const idx = THEME_PRESET_ORDER.indexOf(this.themePreset);
    this.setThemePreset(THEME_PRESET_ORDER[(idx + 1) % THEME_PRESET_ORDER.length]);
  }

  setEditorWidthMode(mode: EditorWidthMode) {
    this.editorWidthMode = mode;
    writeLocalStorageString("markia.editorWidth", mode);
    this.applyThemeToDocument();
  }

  adjustFontSize(delta: number | "reset") {
    if (delta === "reset") {
      this.editorFontSize = 15;
    } else {
      this.editorFontSize = Math.max(12, Math.min(24, this.editorFontSize + delta));
    }
    writeLocalStorageString("markia.editorFontSize", String(this.editorFontSize));
    this.applyThemeToDocument();
  }

  applyThemeToDocument() {
    if (typeof document === "undefined") return;
    const root = document.documentElement;
    const prefersDark =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-color-scheme: dark)").matches;

    const effectiveScheme =
      this.themePreset === "night"
        ? "dark"
        : this.themeMode === "system"
          ? prefersDark
            ? "dark"
            : "light"
          : this.themeMode;

    this.effectiveScheme = effectiveScheme;
    root.setAttribute("data-theme-preset", this.themePreset);
    root.setAttribute("data-scheme", effectiveScheme);
    if (this.themeMode === "system" && this.themePreset !== "night") {
      root.removeAttribute("data-theme");
    } else {
      root.setAttribute("data-theme", effectiveScheme);
    }

    const widthCss =
      this.editorWidthMode === "wide"
        ? "980px"
        : this.editorWidthMode === "full"
          ? "100%"
          : "740px";
    root.style.setProperty("--editor-max-width", widthCss);
    root.style.setProperty("--editor-font-size", `${this.editorFontSize}px`);
    this.syncNativeMenuState();
  }

  toggleSourceMode() {
    this.sourceMode = !this.sourceMode;
    this.editorHandle?.setModes({ sourceMode: this.sourceMode });
    this.statusText = this.sourceMode ? "已切换至源代码模式" : "已返回实时预览模式";
    this.syncNativeMenuState();
  }

  toggleFocusMode() {
    this.focusMode = !this.focusMode;
    this.editorHandle?.setModes({ focusMode: this.focusMode });
    this.syncNativeMenuState();
  }

  toggleTypewriterMode() {
    this.typewriterMode = !this.typewriterMode;
    this.editorHandle?.setModes({ typewriterMode: this.typewriterMode });
    this.syncNativeMenuState();
  }

  toggleSidebar() {
    this.showSidebar = !this.showSidebar;
    writeLocalStorageString("markia.showSidebar", String(this.showSidebar));
    this.syncNativeMenuState();
  }

  toggleInspectorPanel() {
    this.showInspector = !this.showInspector;
    writeLocalStorageString("markia.showInspector", String(this.showInspector));
    this.syncNativeMenuState();
  }

  /**
   * Repair Markdown syntax & convert pasted HTML into clean standard GFM Markdown
   * for either the current editor selection or the entire active note (100% `⌘Z` undoable).
   */
  formatActiveNoteMarkdown(forceFullDocument = false) {
    if (!this.editorHandle) return;
    const res = this.editorHandle.formatMarkdown(forceFullDocument);
    if (res.changed) {
      this.statusText =
        res.scope === "selection"
          ? "已修复选中内容的 Markdown 格式（可 ⌘Z 撤销）"
          : "已修复全文 Markdown 格式（可 ⌘Z 撤销）";
    } else {
      this.statusText =
        res.scope === "selection"
          ? "选中内容已是规范 Markdown 格式"
          : "全文已是规范 Markdown 格式";
    }
  }

  // Find & Replace controllers
  openFindBar(withReplace = false) {
    this.showFindBar = true;
    this.showFindReplaceRow = withReplace;
  }

  closeFindBar() {
    this.showFindBar = false;
    this.findMatchCurrent = 0;
    this.findMatchTotal = 0;
    this.editorHandle?.clearFind();
    this.editorHandle?.focus();
  }

  updateFindQuery(query: string, caseSensitive: boolean) {
    const res: FindMatchSummary = this.editorHandle?.setFindQuery(query, caseSensitive) ?? {
      current: 0,
      total: 0,
    };
    this.findMatchCurrent = res.current;
    this.findMatchTotal = res.total;
  }

  stepFind(direction: "next" | "prev") {
    if (!this.editorHandle) return;
    const res =
      direction === "next" ? this.editorHandle.findNext() : this.editorHandle.findPrev();
    this.findMatchCurrent = res.current;
    this.findMatchTotal = res.total;
  }

  replaceFindCurrent(replacement: string) {
    if (!this.editorHandle) return;
    const res = this.editorHandle.replaceCurrent(replacement);
    this.findMatchCurrent = res.current;
    this.findMatchTotal = res.total;
  }

  replaceFindAll(replacement: string) {
    if (!this.editorHandle) return;
    const count = this.editorHandle.replaceAll(replacement);
    this.findMatchCurrent = 0;
    this.findMatchTotal = 0;
    this.statusText = `已替换 ${count} 处匹配`;
  }

  /**
   * Unified command dispatcher handling clicks & accelerators from BOTH
   * the native OS menu bar (`native-menu-command`) and `AppMenuBar.svelte`.
   */
  executeCommand(cmdId: string) {
    const now = Date.now();
    if (cmdId === this.lastCmdId && now - this.lastCmdTs < 55) {
      return;
    }
    this.lastCmdId = cmdId;
    this.lastCmdTs = now;

    if (FORMATTING_COMMAND_IDS.has(cmdId)) {
      this.editorHandle?.runFormattingCommand(cmdId as EditorFormattingCommandId);
      return;
    }

    if (cmdId.startsWith("theme.preset.")) {
      const preset = cmdId.slice("theme.preset.".length) as ThemePreset;
      if ((THEME_PRESET_ORDER as string[]).includes(preset)) {
        this.setThemePreset(preset);
      }
      this.syncNativeMenuState();
      return;
    }

    switch (cmdId) {
      case "app.settings":
      case "file.switch_vault":
        this.showSettings = true;
        break;
      case "file.new_note":
        void this.createNewNote();
        break;
      case "file.quick_capture":
        void this.createQuickCaptureNote();
        break;
      case "file.quick_capture_hud":
        void this.toggleQuickCaptureHud();
        break;
      case "file.daily_note":
        void this.openDailyNote();
        break;
      case "file.save":
        void this.flushAndWait().then(() => {
          this.statusText = "已保存";
        });
        break;
      case "file.rename_note":
        if (this.activePath) {
          this.showRenameDialog = true;
        }
        break;
      case "file.delete_note":
        if (this.activePath) {
          this.requestDeleteNote(this.activePath);
        }
        break;
      case "file.sync_now":
        void this.triggerSync();
        break;
      case "file.print":
        window.print();
        break;
      case "edit.find":
        this.openFindBar(false);
        break;
      case "edit.find_replace":
        this.openFindBar(true);
        break;
      case "edit.format_markdown":
        this.formatActiveNoteMarkdown(false);
        break;
      case "edit.format_markdown_doc":
        this.formatActiveNoteMarkdown(true);
        break;
      case "edit.archive_external_images":
        void this.archiveCurrentNoteExternalImages();
        break;
      case "fmt.insert_local_image":
        void this.pickAndInsertLocalImage();
        break;
      case "view.command_palette":
        this.showPalette = !this.showPalette;
        break;
      case "view.knowledge_graph":
        this.showGraphModal = !this.showGraphModal;
        break;
      case "view.source_mode":
        this.toggleSourceMode();
        break;
      case "view.focus_mode":
        this.toggleFocusMode();
        break;
      case "view.typewriter_mode":
        this.toggleTypewriterMode();
        break;
      case "view.toggle_sidebar":
        this.toggleSidebar();
        break;
      case "view.toggle_inspector":
        this.toggleInspectorPanel();
        break;
      case "view.width.standard":
        this.setEditorWidthMode("standard");
        break;
      case "view.width.wide":
        this.setEditorWidthMode("wide");
        break;
      case "view.width.full":
        this.setEditorWidthMode("full");
        break;
      case "view.zoom_in":
        this.adjustFontSize(1);
        break;
      case "view.zoom_out":
        this.adjustFontSize(-1);
        break;
      case "view.zoom_reset":
        this.adjustFontSize("reset");
        break;
      case "theme.mode.system":
        this.setThemeMode("system");
        break;
      case "theme.mode.light":
        this.setThemeMode("light");
        break;
      case "theme.mode.dark":
        this.setThemeMode("dark");
        break;
      case "help.shortcuts":
        this.showShortcutsHelp = true;
        break;
      case "help.welcome":
        void this.openOrCreateWelcomeGuide();
        break;
    }
    this.syncNativeMenuState();
  }

  private async openOrCreateWelcomeGuide() {
    if (this.notes.some((n) => n.path === "welcome.md")) {
      await this.openNote("welcome.md");
    } else {
      await this.saveNoteByPath("welcome.md", DEFAULT_WELCOME);
      await this.openNote("welcome.md");
    }
  }

  private clearBackgroundTimers() {
    if (this.autoSyncTimer) {
      clearTimeout(this.autoSyncTimer);
      this.autoSyncTimer = null;
    }
    if (this.autoAiTimer) {
      clearTimeout(this.autoAiTimer);
      this.autoAiTimer = null;
    }
  }

  isSyncReady(): boolean {
    const c = this.unifiedSyncConfig;
    if (!c.enabled) return false;
    if (c.backend === "s3") {
      return Boolean(c.s3_endpoint.trim() && c.s3_bucket.trim() && c.s3_access_key_id.trim());
    }
    if (c.backend === "github") {
      return Boolean(c.github_owner.trim() && c.github_repo.trim() && c.github_token.trim());
    }
    return Boolean(c.webdav_base_url.trim());
  }

  syncBackendLabel(): string {
    if (this.unifiedSyncConfig.backend === "s3") return "S3 / R2";
    if (this.unifiedSyncConfig.backend === "github") return "GitHub";
    return "WebDAV";
  }

  private scheduleIdleAutoSync(delayMs = AUTO_SYNC_IDLE_MS) {
    if (!this.isTauriRuntime || !this.isSyncReady()) {
      return;
    }
    if (this.autoSyncTimer) {
      clearTimeout(this.autoSyncTimer);
    }
    this.autoSyncTimer = setTimeout(() => {
      this.autoSyncTimer = null;
      void this.triggerSync({ background: true });
    }, delayMs);
  }

  notifyAppVisibleOrFocused() {
    if (!this.isTauriRuntime || this.isSyncing) return;
    if (!this.isSyncReady()) return;
    if (Date.now() - this.lastSyncCompletedAt < AUTO_SYNC_FOCUS_COOLDOWN_MS) return;
    void this.triggerSync({ background: true });
  }

  private scheduleBackgroundAiKeywords(path: string, summary: NoteSummary) {
    const autoKw = this.keywordSettings.ai_auto_keyword_extract;
    const autoOrg = this.aiConfig.auto_background_organize;
    if (
      !this.isTauriRuntime ||
      (!autoKw && !autoOrg) ||
      !this.aiConfig.enabled ||
      summary.word_count < 100
    ) {
      return;
    }
    const sig = `${summary.word_count}:${summary.excerpt}`;
    if (this.lastAutoAiSignatureByPath.get(path) === sig) {
      return;
    }
    if (this.autoAiTimer) {
      clearTimeout(this.autoAiTimer);
    }
    const expectedRoot = this.vaultRoot;
    this.autoAiTimer = setTimeout(() => {
      this.autoAiTimer = null;
      if (this.vaultRoot !== expectedRoot) return;
      this.lastAutoAiSignatureByPath.set(path, sig);
      void this.triggerAiKeywords({ background: true, targetPath: path });
      if (autoOrg) {
        void this.triggerAiAutoTag({ background: true, targetPath: path });
      }
    }, AUTO_AI_KEYWORDS_IDLE_MS);
  }

  async initListeners(): Promise<() => void> {
    this.applyThemeToDocument();

    let cleanupColorMedia: (() => void) | undefined;
    if (typeof window !== "undefined" && window.matchMedia) {
      const mq = window.matchMedia("(prefers-color-scheme: dark)");
      const onSchemeChange = () => this.applyThemeToDocument();
      mq.addEventListener("change", onSchemeChange);
      cleanupColorMedia = () => mq.removeEventListener("change", onSchemeChange);
    }

    await this.refreshNoteList(true);
    await this.loadSettingsAndConflicts();

    let unlistenVault: (() => void) | undefined;
    let unlistenTray: (() => void) | undefined;
    let unlistenMenu: (() => void) | undefined;
    let unlistenClip: (() => void) | undefined;
    let unlistenQuit: (() => void) | undefined;
    let unlistenClose: (() => void) | undefined;

    try {
      unlistenVault = await listen<string[]>("vault-changed", async (event) => {
        await this.refreshNoteList(!this.activePath);
        await this.loadSettingsAndConflicts();
        const changed = event.payload ?? [];
        if (this.activePath && (changed.length === 0 || changed.includes(this.activePath))) {
          await this.reloadActiveFromExternalIfClean();
        }
      });
      unlistenClip = await listen<string>("web-clip-received", (event) => {
        if (event.payload) {
          this.statusText = `已接收网页剪藏: ${event.payload}`;
        }
      });
    } catch {
      // Web preview mode
    }

    try {
      unlistenTray = await listen<string>("tray-action", async (event) => {
        if (event.payload === "quick_capture") {
          await this.createQuickCaptureNote();
        } else if (event.payload === "daily_note") {
          await this.openDailyNote();
        }
      });
    } catch {
      // Web preview mode
    }

    try {
      unlistenMenu = await listen<string>("native-menu-command", (event) => {
        if (event.payload) {
          this.executeCommand(event.payload);
        }
      });
    } catch {
      // Web preview mode
    }

    try {
      unlistenQuit = await listen("app-will-quit", async () => {
        await this.flushAndWait();
        await invoke("ack_quit");
      });
      unlistenClose = await listen("app-will-close", async () => {
        await this.flushAndWait();
        await invoke("ack_close");
      });
    } catch {
      // Web preview mode
    }

    return () => {
      this.clearBackgroundTimers();
      cleanupColorMedia?.();
      unlistenVault?.();
      unlistenClip?.();
      unlistenTray?.();
      unlistenMenu?.();
      unlistenQuit?.();
      unlistenClose?.();
    };
  }

  async loadSettingsAndConflicts() {
    if (!this.isTauriRuntime) return;
    try {
      const [root, imgCfg, sync, unified, clipper, tags, kw, ai, conf] = await Promise.all([
        invoke<string>("get_vault_root"),
        invoke<ImageAssetSettings>("get_image_settings"),
        invoke<WebDavConfig>("get_sync_config"),
        invoke<UnifiedSyncConfig>("get_unified_sync_config"),
        invoke<WebClipperSettings>("get_clipper_settings"),
        invoke<TagSummary[]>("list_vault_tags"),
        invoke<KeywordSettings>("get_keyword_settings"),
        invoke<AiConfig>("get_ai_config"),
        invoke<SyncConflictRecord[]>("list_conflicts"),
      ]);
      this.vaultRoot = root;
      this.imageSettings = imgCfg;
      this.syncConfig = sync;
      this.unifiedSyncConfig = unified;
      this.clipperSettings = clipper;
      this.vaultTags = tags;
      this.keywordSettings = kw;
      this.aiConfig = ai;
      this.conflicts = conf;
    } catch {
      // Ignore outside Tauri
    }
  }

  async refreshNoteList(selectFirstIfEmpty = false) {
    try {
      const list = await invoke<NoteSummary[]>("list_notes");
      this.notes = list;
      this.isTauriRuntime = true;
      if (selectFirstIfEmpty && !this.activePath && list.length > 0) {
        await this.openNote(list[0].path);
      }
      this.statusText = "本地 Vault 已就绪";
    } catch {
      this.isTauriRuntime = false;
      this.notes = Object.entries(this.fallbackStore).map(([path, content]) => ({
        id: path,
        path,
        title: content.match(/^#\s+(.+)$/m)?.[1]?.trim() ?? path.replace(/\.md$/, ""),
        excerpt: content.slice(0, 120),
        word_count: content.length,
        updated_at_ms: Date.now(),
      }));
      if (selectFirstIfEmpty && !this.activePath && this.notes.length > 0) {
        await this.openNote(this.notes[0].path);
      }
      this.statusText = "Web 预览模式";
    }
  }

  private upsertLocalNoteSummary(updated: NoteSummary) {
    const idx = this.notes.findIndex((n) => n.path === updated.path);
    if (idx === -1) {
      this.notes = [updated, ...this.notes];
    } else if (idx === 0) {
      const copy = this.notes.slice();
      copy[0] = updated;
      this.notes = copy;
    } else {
      const rest = this.notes.filter((n) => n.path !== updated.path);
      this.notes = [updated, ...rest];
    }
  }

  async refreshMeta(path: string) {
    if (!path || !this.isTauriRuntime) {
      this.activeMeta = null;
      return;
    }
    try {
      const meta = await invoke<DocumentMeta | null>("get_note_meta", { path });
      if (this.activePath === path) {
        this.activeMeta = meta;
      }
    } catch {
      if (this.activePath === path) {
        this.activeMeta = null;
      }
    }
  }

  private async reloadActiveFromExternalIfClean() {
    const path = this.activePath;
    if (!path || !this.isTauriRuntime) return;
    if (this.editorHandle?.isDirty() || this.inFlightSaves.size > 0) {
      return;
    }
    try {
      const diskContent = await invoke<string>("read_note", { path });
      if (this.activePath !== path) return;
      this.activeInitialDoc = diskContent;
      this.editorHandle?.applyExternalUpdate(path, diskContent);
      await this.refreshMeta(path);
    } catch {
      // File may have been deleted externally
    }
  }

  async openNote(path: string) {
    await this.flushAndWait();

    const reqId = ++this.openRequestSeq;
    this.activePath = path;
    this.aiSummary = "";
    this.aiError = "";
    this.activeImageRequest = null;
    this.showMobileSidebar = false;

    let nextDoc = "";
    if (this.isTauriRuntime) {
      try {
        nextDoc = await invoke<string>("read_note", { path });
      } catch {
        nextDoc = "";
      }
    } else {
      nextDoc = this.fallbackStore[path] ?? "";
    }

    if (reqId !== this.openRequestSeq) return;
    this.activeInitialDoc = nextDoc;
    await this.editorHandle?.openDocument(path, nextDoc);
    void this.refreshMeta(path);
  }

  saveNoteByPath(targetPath: string, content: string): Promise<void> {
    if (!targetPath) return Promise.resolve();
    const boundVaultRoot = this.vaultRoot;
    if (targetPath === this.activePath) {
      this.activeInitialDoc = content;
    }

    const task = (async () => {
      if (this.isTauriRuntime) {
        try {
          const summary = await invoke<NoteSummary>("save_note", {
            path: targetPath,
            content,
            expectedRoot: boundVaultRoot || null,
          });
          if (boundVaultRoot && this.vaultRoot && boundVaultRoot !== this.vaultRoot) {
            return;
          }
          this.upsertLocalNoteSummary(summary);
          this.statusText = "已保存并索引";
          if (targetPath === this.activePath) {
            await this.refreshMeta(targetPath);
          }
          void invoke<TagSummary[]>("list_vault_tags")
            .then((t) => {
              this.vaultTags = t;
            })
            .catch(() => {});
          if (this.searchQuery.trim()) {
            this.searchResults = await this.queryNotes(this.searchQuery);
          }
          this.scheduleIdleAutoSync();
          this.scheduleBackgroundAiKeywords(targetPath, summary);
        } catch {
          this.statusText = "保存失败";
        }
      } else {
        this.fallbackStore[targetPath] = content;
        const summary: NoteSummary = {
          id: targetPath,
          path: targetPath,
          title: content.match(/^#\s+(.+)$/m)?.[1]?.trim() ?? targetPath.replace(/\.md$/, ""),
          excerpt: content.slice(0, 120),
          word_count: content.length,
          updated_at_ms: Date.now(),
        };
        this.upsertLocalNoteSummary(summary);
      }
    })();

    this.inFlightSaves.add(task);
    void task.finally(() => {
      this.inFlightSaves.delete(task);
    });
    return task;
  }

  async renameNote(oldPath: string, rawNewPath: string): Promise<boolean> {
    const cleaned = rawNewPath.trim().replace(/^\/+/, "");
    if (!oldPath || !cleaned) return false;
    const normalizedTarget = cleaned.toLowerCase().endsWith(".md") ? cleaned : `${cleaned}.md`;
    if (normalizedTarget === oldPath) return true;

    await this.flushAndWait();

    if (this.isTauriRuntime) {
      try {
        const summary = await invoke<NoteSummary>("rename_note", {
          oldPath,
          newPath: normalizedTarget,
        });
        this.notes = [
          summary,
          ...this.notes.filter((n) => n.path !== oldPath && n.path !== summary.path),
        ];
        if (this.activePath === oldPath) {
          // Re-read from disk so any automatic `<note>.assets/` link rewrites appear in EditorView!
          const updatedDiskDoc = await invoke<string>("read_note", { path: summary.path });
          this.activePath = summary.path;
          this.activeInitialDoc = updatedDiskDoc;
          await this.editorHandle?.openDocument(summary.path, updatedDiskDoc);
          await this.refreshMeta(summary.path);
        }
        if (this.searchQuery.trim()) {
          this.searchResults = await this.queryNotes(this.searchQuery);
        }
        this.statusText = `已重命名为 ${summary.path}`;
        this.scheduleIdleAutoSync();
        return true;
      } catch (err) {
        this.statusText = `重命名失败: ${String(err)}`;
        return false;
      }
    } else {
      const existing = this.fallbackStore[oldPath] ?? "";
      this.fallbackStore[normalizedTarget] = existing;
      delete this.fallbackStore[oldPath];
      await this.refreshNoteList(false);
      if (this.activePath === oldPath) {
        await this.openNote(normalizedTarget);
      }
      return true;
    }
  }

  async uploadAttachment(file: File, activeNotePath?: string): Promise<string | null> {
    if (!this.isTauriRuntime) {
      this.statusText = "Web 预览模式暂不支持落盘二进制附件";
      return null;
    }
    try {
      this.statusText = `正在保存图片 ${file.name || "附件"}...`;
      const buffer = await file.arrayBuffer();
      const dataBase64 = arrayBufferToBase64(buffer);
      const relPath = await invoke<string>("save_attachment", {
        filename: file.name || "paste.png",
        dataBase64,
        notePath: activeNotePath ?? this.activePath,
      });
      this.statusText = `已保存至 ${relPath}`;
      this.scheduleIdleAutoSync();
      return relPath;
    } catch (err) {
      this.statusText = `附件保存失败: ${String(err)}`;
      return null;
    }
  }

  // Image Lifecycle Actions (Archive / Copy / Move / Rename / Reveal / Pick)
  handleImageActionRequest(req: ImageActionRequest) {
    if (req.action === "archive_vault") {
      void this.performQuickArchiveImage(req);
      return;
    }
    if (req.action === "reveal_in_folder") {
      void this.revealImageInFinder(req);
      return;
    }
    this.activeImageRequest = req;
  }

  async pickDirectoryDialog(initialDir?: string, prompt?: string): Promise<string | null> {
    if (!this.isTauriRuntime) return null;
    try {
      return await invoke<string | null>("pick_directory_dialog", {
        initialDir: initialDir || null,
        prompt: prompt || null,
      });
    } catch {
      return null;
    }
  }

  async pickAndInsertLocalImage() {
    if (!this.isTauriRuntime || !this.activePath) return;
    try {
      const selectedPath = await invoke<string | null>("pick_image_file_dialog");
      if (!selectedPath) return;
      // Copy into the user's configured default image folder (e.g. `./<note>.assets/`) automatically!
      const resp = await invoke<ImageOpResponse>("copy_image_asset", {
        src: selectedPath,
        notePath: this.activePath,
        targetMode: this.imageSettings.save_mode,
        customDir: this.imageSettings.custom_dir || null,
      });
      this.editorHandle?.insertImageLink(resp.new_src);
      this.statusText = `已插入图片 ${resp.new_src}`;
      this.scheduleIdleAutoSync();
    } catch (err) {
      this.statusText = `插入图片失败: ${String(err)}`;
    }
  }

  async performQuickArchiveImage(req: ImageActionRequest) {
    if (!this.isTauriRuntime || !this.activePath) return;
    try {
      this.statusText = "正在归档图片至同级 .assets 目录...";
      const resp = await invoke<ImageOpResponse>("copy_image_asset", {
        src: req.src,
        notePath: this.activePath,
        targetMode: "sibling_assets",
        customDir: null,
      });
      req.applyUpdate({ src: resp.new_src });
      this.statusText = `已归档至 ${resp.new_src}`;
      this.scheduleIdleAutoSync();
    } catch (err) {
      this.statusText = `归档图片失败: ${String(err)}`;
    }
  }

  async performCopyImage(
    req: ImageActionRequest,
    mode: ImageSaveMode,
    customDir: string
  ): Promise<void> {
    if (!this.isTauriRuntime) throw new Error("请在桌面端执行文件复制");
    const resp = await invoke<ImageOpResponse>("copy_image_asset", {
      src: req.src,
      notePath: this.activePath,
      targetMode: mode,
      customDir: customDir || null,
    });
    req.applyUpdate({ src: resp.new_src });
    this.statusText = `已复制图片至 ${resp.new_src}`;
    this.scheduleIdleAutoSync();
  }

  async performMoveImage(
    req: ImageActionRequest,
    mode: ImageSaveMode,
    customDir: string,
    updateAllNotes: boolean
  ): Promise<void> {
    if (!this.isTauriRuntime) throw new Error("请在桌面端执行文件移动");
    await this.flushAndWait();
    const resp = await invoke<ImageOpResponse>("move_image_asset", {
      src: req.src,
      notePath: this.activePath,
      targetMode: mode,
      customDir: customDir || null,
      updateAllNotes,
    });
    req.applyUpdate({ src: resp.new_src });
    const extra =
      resp.updated_notes_count > 0 ? `（同步更新其他 ${resp.updated_notes_count} 篇笔记）` : "";
    this.statusText = `已移动图片至 ${resp.new_src}${extra}`;
    this.scheduleIdleAutoSync();
  }

  async performRenameImage(
    req: ImageActionRequest,
    newName: string,
    updateAlt: boolean,
    updateAllNotes: boolean
  ): Promise<void> {
    if (!this.isTauriRuntime) throw new Error("请在桌面端执行文件重命名");
    await this.flushAndWait();
    const resp = await invoke<ImageOpResponse>("rename_image_asset", {
      src: req.src,
      notePath: this.activePath,
      newName,
      updateAllNotes,
    });
    req.applyUpdate({
      src: resp.new_src,
      alt: updateAlt && resp.new_alt ? resp.new_alt : undefined,
    });
    const extra =
      resp.updated_notes_count > 0 ? `（同步更新其他 ${resp.updated_notes_count} 篇笔记）` : "";
    this.statusText = `图片已重命名为 ${resp.new_src}${extra}`;
    this.scheduleIdleAutoSync();
  }

  async revealImageInFinder(req: ImageActionRequest) {
    if (!this.isTauriRuntime) return;
    try {
      await invoke("reveal_image_in_folder", {
        src: req.src,
        notePath: this.activePath,
      });
    } catch (err) {
      this.statusText = `打开所在目录失败: ${String(err)}`;
    }
  }

  async archiveCurrentNoteExternalImages() {
    if (!this.isTauriRuntime || !this.activePath) return;
    await this.flushAndWait();
    const targetPath = this.activePath;
    try {
      this.statusText = "正在扫描并归档本篇外部图片...";
      const resp = await invoke<BatchArchiveResponse>("archive_note_external_images", {
        notePath: targetPath,
      });
      if (resp.updated_markdown && this.activePath === targetPath) {
        this.activeInitialDoc = resp.updated_markdown;
        this.editorHandle?.applyExternalUpdate(targetPath, resp.updated_markdown);
      }
      if (resp.summary) {
        this.upsertLocalNoteSummary(resp.summary);
        this.scheduleIdleAutoSync();
      }
      const skipNote = resp.skipped_missing > 0 ? `（跳过 ${resp.skipped_missing} 张缺失图片）` : "";
      this.statusText =
        resp.archived_count > 0
          ? `已归档 ${resp.archived_count} 张外部图片至 .assets${skipNote}`
          : `本篇未发现需要迁移的外部图片${skipNote}`;
    } catch (err) {
      this.statusText = `批量归档失败: ${String(err)}`;
    }
  }

  resolveImageSrc(rawSrc: string, notePath: string): string | null {
    const clean = rawSrc.trim();
    if (!clean) return null;
    if (
      clean.startsWith("https://") ||
      clean.startsWith("http://") ||
      clean.startsWith("data:image/") ||
      clean.startsWith("blob:")
    ) {
      return clean;
    }
    const hasTauriInternals =
      typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
    if (!hasTauriInternals) {
      return clean;
    }
    const base = convertFileSrc("resolve", "markia-media");
    const sep = base.includes("?") ? "&" : "?";
    return `${base}${sep}src=${encodeURIComponent(clean)}&note=${encodeURIComponent(notePath)}`;
  }

  requestDeleteNote(path: string) {
    this.pendingDeletePath = path;
  }

  async confirmDeleteNote() {
    const path = this.pendingDeletePath;
    this.pendingDeletePath = null;
    if (!path) return;

    if (this.activePath === path) {
      this.editorHandle?.discardPending();
      this.activePath = "";
      this.activeInitialDoc = "";
      this.activeMeta = null;
      await this.editorHandle?.openDocument("", "");
    }

    if (this.inFlightSaves.size > 0) {
      await Promise.allSettled([...this.inFlightSaves]);
    }

    if (this.isTauriRuntime) {
      await invoke("delete_note", { path });
      await this.loadSettingsAndConflicts();
    } else {
      delete this.fallbackStore[path];
    }

    this.notes = this.notes.filter((n) => n.path !== path);
    if (!this.activePath && this.notes.length > 0) {
      await this.openNote(this.notes[0].path);
    }
    if (this.searchQuery.trim()) {
      this.searchResults = await this.queryNotes(this.searchQuery);
    }
    this.scheduleIdleAutoSync();
  }

  async createNewNote(initialTitle = "未命名笔记", customPath?: string, folderPrefix?: string) {
    await this.flushAndWait();
    const slug =
      initialTitle === "未命名笔记"
        ? `untitled-${Date.now().toString(36)}`
        : initialTitle.replace(/[\\/:*?"<>|]/g, "-");
    const cleanFolder = folderPrefix?.replace(/^\/+|\/+$/g, "");
    const path = customPath ?? (cleanFolder ? `${cleanFolder}/${slug}.md` : `${slug}.md`);
    const content = `# ${initialTitle}\n\n`;
    await this.saveNoteByPath(path, content);
    await this.openNote(path);
  }

  async createQuickCaptureNote() {
    const now = new Date();
    const pad = (n: number) => String(n).padStart(2, "0");
    const stamp = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}`;
    const path = `inbox/quick-${stamp}.md`;
    const title = `速记 ${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())} ${pad(now.getHours())}:${pad(now.getMinutes())}`;
    if (this.notes.some((n) => n.path === path)) {
      await this.openNote(path);
    } else {
      await this.createNewNote(title, path);
    }
    this.statusText = "已创建快速速记";
  }

  async openDailyNote() {
    const now = new Date();
    const pad = (n: number) => String(n).padStart(2, "0");
    const today = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
    const dailyPath = `daily/${today}.md`;
    if (this.notes.some((n) => n.path === dailyPath)) {
      await this.openNote(dailyPath);
    } else {
      await this.createNewNote(`${today} 日记`, dailyPath);
    }
  }

  async handleWikiLinkClick(target: string) {
    const lower = target.trim().toLowerCase();
    if (!lower) return;
    const matched = this.notes.find((n) => {
      const p = n.path.toLowerCase();
      return (
        n.title.toLowerCase() === lower ||
        p === lower ||
        p === `${lower}.md` ||
        p.endsWith(`/${lower}.md`)
      );
    });
    if (matched) {
      await this.openNote(matched.path);
    } else {
      await this.createNewNote(target.trim());
    }
  }

  private scrollToHeadingFragment(fragment: string) {
    const clean = decodeURIComponent(fragment.replace(/^#/, "")).trim().toLowerCase();
    if (!clean || !this.activeMeta?.headings?.length) return;
    const slugify = (s: string) =>
      s
        .trim()
        .toLowerCase()
        .replace(/[^\p{L}\p{N}\s-]/gu, "")
        .replace(/\s+/g, "-");
    const hit = this.activeMeta.headings.find(
      (h) =>
        h.text.trim().toLowerCase() === clean ||
        h.slug.toLowerCase() === clean ||
        slugify(h.text) === clean
    );
    if (hit) {
      this.scrollToLine(hit.line_number);
    }
  }

  async handleMarkdownLinkClick(rawHref: string) {
    const href = rawHref.trim();
    if (!href) return;

    if (href.startsWith("#")) {
      this.scrollToHeadingFragment(href);
      return;
    }

    const normalizedUrl = /^www\./i.test(href) ? `https://${href}` : href;
    if (/^(?:https?:|mailto:)/i.test(normalizedUrl)) {
      if (this.isTauriRuntime) {
        try {
          await invoke("open_external_url", { url: normalizedUrl });
        } catch (err) {
          this.statusText = `打开外部链接失败: ${String(err)}`;
        }
      } else {
        window.open(normalizedUrl, "_blank", "noopener,noreferrer");
      }
      return;
    }

    // Relative in-vault `.md` note link (e.g. `./SpringSecurity.md#过滤器`)
    const [pathPart, hashPart] = href.split("#");
    let decodedPath = pathPart;
    try {
      decodedPath = decodeURIComponent(pathPart);
    } catch {
      // Keep raw if malformed percent sequence
    }
    const baseDir = this.activePath.includes("/")
      ? this.activePath.slice(0, this.activePath.lastIndexOf("/"))
      : "";
    const segs = (baseDir ? `${baseDir}/${decodedPath}` : decodedPath)
      .replace(/\\/g, "/")
      .split("/");
    const resolvedSegs: string[] = [];
    for (const seg of segs) {
      if (!seg || seg === ".") continue;
      if (seg === "..") resolvedSegs.pop();
      else resolvedSegs.push(seg);
    }
    const candidate = resolvedSegs.join("/").toLowerCase();
    if (!candidate) return;

    const matched = this.notes.find((n) => {
      const p = n.path.toLowerCase();
      return p === candidate || p === `${candidate}.md` || p.endsWith(`/${candidate}`);
    });
    if (matched) {
      await this.openNote(matched.path);
      if (hashPart) {
        this.scrollToHeadingFragment(hashPart);
      }
    }
  }

  async queryNotes(query: string): Promise<SearchResult[]> {
    const trimmed = query.trim();
    if (!trimmed) return [];
    if (this.isTauriRuntime) {
      try {
        return await invoke<SearchResult[]>("search_notes", {
          query: trimmed,
          limit: 60,
        });
      } catch {
        // Fallback below
      }
    }
    const lower = trimmed.toLowerCase();
    return this.notes
      .filter(
        (n) =>
          n.title.toLowerCase().includes(lower) || n.excerpt.toLowerCase().includes(lower)
      )
      .map((n) => ({
        id: n.id,
        path: n.path,
        title: n.title,
        excerpt: n.excerpt,
        rank_score: 0,
      }));
  }

  async triggerSync(options?: { background?: boolean }) {
    const isBackground = options?.background ?? false;
    if (!this.isTauriRuntime) {
      if (!isBackground) {
        this.statusText = "请在桌面端运行同步";
      }
      return;
    }
    if (this.isSyncing) {
      if (!isBackground) {
        await invoke("cancel_sync");
        this.statusText = "正在取消同步...";
      }
      return;
    }
    if (!this.isSyncReady()) {
      if (!isBackground) {
        this.showSettings = true;
      }
      return;
    }

    if (this.autoSyncTimer) {
      clearTimeout(this.autoSyncTimer);
      this.autoSyncTimer = null;
    }

    await this.flushAndWait();

    const backendLabel = this.syncBackendLabel();
    this.isSyncing = true;
    this.statusText = this.unifiedSyncConfig.e2ee_enabled
      ? `正在 E2EE ${backendLabel} 同步...`
      : `正在 ${backendLabel} 同步...`;
    try {
      const report = await invoke<SyncReport>("run_sync");
      this.autoSyncFailures = 0;
      this.lastSyncCompletedAt = Date.now();
      const prefix = report.encrypted ? "E2EE " : "";
      this.statusText = `${prefix}同步完成 (↑${report.pushed} ↓${report.pulled} ⇄${report.merged} ⚠${report.conflicts})`;
      await this.refreshNoteList(false);
      await this.loadSettingsAndConflicts();
      if (this.activePath) {
        await this.reloadActiveFromExternalIfClean();
      }
    } catch (err) {
      this.statusText = `同步未完成: ${String(err)}`;
      if (isBackground) {
        this.autoSyncFailures = Math.min(this.autoSyncFailures + 1, 4);
        const backoffMs = Math.min(30_000 * Math.pow(2, this.autoSyncFailures - 1), 300_000);
        this.scheduleIdleAutoSync(backoffMs);
      }
    } finally {
      this.isSyncing = false;
    }
  }

  async triggerAiSummarize() {
    if (!this.activePath || !this.isTauriRuntime) return;
    if (!this.aiConfig.enabled) {
      this.showSettings = true;
      return;
    }
    await this.flushAndWait();
    const targetPath = this.activePath;
    this.aiBusy = true;
    this.aiError = "";
    try {
      const summary = await invoke<string>("ai_summarize_note", { path: targetPath });
      if (this.activePath === targetPath) {
        this.aiSummary = summary;
      }
    } catch (err) {
      if (this.activePath === targetPath) {
        this.aiError = String(err);
      }
    } finally {
      this.aiBusy = false;
    }
  }

  async triggerAiKeywords(options?: { background?: boolean; targetPath?: string }) {
    const isBackground = options?.background ?? false;
    const path = options?.targetPath ?? this.activePath;
    if (!path || !this.isTauriRuntime) return;
    if (!this.aiConfig.enabled) {
      if (!isBackground) {
        this.showSettings = true;
      }
      return;
    }

    await this.flushAndWait();
    if (!isBackground) {
      this.aiBusy = true;
      this.aiError = "";
    }
    try {
      const resp = await invoke<AiKeywordsResponse>("ai_extract_keywords", { path });
      if (resp.summary) {
        this.upsertLocalNoteSummary(resp.summary);
      }
      if (resp.updated_markdown && this.activePath === path) {
        this.activeInitialDoc = resp.updated_markdown;
        this.editorHandle?.applyExternalUpdate(path, resp.updated_markdown);
      }
      if (this.activePath === path) {
        await this.refreshMeta(path);
      }
      if (resp.summary) {
        this.scheduleIdleAutoSync();
      }
    } catch (err) {
      if (!isBackground && this.activePath === path) {
        this.aiError = String(err);
      }
    } finally {
      if (!isBackground) {
        this.aiBusy = false;
      }
    }
  }

  async switchVault(rootPath: string) {
    if (!this.isTauriRuntime) return;
    this.clearBackgroundTimers();
    await this.flushAndWait();
    this.editorHandle?.discardPending();
    await invoke("open_vault", { rootPath });
    this.activePath = "";
    this.activeInitialDoc = "";
    this.activeMeta = null;
    this.searchQuery = "";
    this.searchResults = [];
    await this.refreshNoteList(true);
    await this.loadSettingsAndConflicts();
  }

  async saveImageSettings(settings: ImageAssetSettings) {
    this.imageSettings = settings;
    if (this.isTauriRuntime) {
      await invoke("save_image_settings", { settings });
    }
  }

  async saveSyncConfig(cfg: WebDavConfig) {
    this.syncConfig = cfg;
    if (this.isTauriRuntime) {
      await invoke("save_sync_config", { config: cfg });
      this.unifiedSyncConfig = await invoke<UnifiedSyncConfig>("get_unified_sync_config");
    }
  }

  async saveUnifiedSyncConfig(cfg: UnifiedSyncConfig) {
    this.unifiedSyncConfig = cfg;
    this.syncConfig = {
      enabled: cfg.enabled,
      base_url: cfg.webdav_base_url,
      username: cfg.webdav_username,
      password: cfg.webdav_password,
      device_name: cfg.device_name,
      e2ee_enabled: cfg.e2ee_enabled,
      e2ee_passphrase: cfg.e2ee_passphrase,
    };
    if (this.isTauriRuntime) {
      await invoke("save_unified_sync_config", { config: cfg });
    }
  }

  async saveClipperSettings(settings: WebClipperSettings) {
    if (this.isTauriRuntime) {
      const effective = await invoke<WebClipperSettings>("save_clipper_settings", { settings });
      this.clipperSettings = effective;
    } else {
      this.clipperSettings = settings;
    }
  }

  async startGitHubDeviceFlow(
    clientId: string,
    webOrigin?: string
  ): Promise<GitHubDeviceCodeResponse> {
    return await invoke<GitHubDeviceCodeResponse>("github_device_flow_start", {
      clientId,
      webOrigin: webOrigin || null,
    });
  }

  async pollGitHubDeviceFlow(
    clientId: string,
    deviceCode: string,
    webOrigin?: string
  ): Promise<GitHubDevicePollOutcome> {
    return await invoke<GitHubDevicePollOutcome>("github_device_flow_poll", {
      clientId,
      deviceCode,
      webOrigin: webOrigin || null,
    });
  }

  async openExternalUrl(url: string) {
    if (this.isTauriRuntime) {
      await invoke("open_external_url", { url });
    } else {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  }

  async toggleQuickCaptureHud() {
    if (!this.isTauriRuntime) {
      await this.createQuickCaptureNote();
      return;
    }
    try {
      await invoke("toggle_quick_capture_hud");
    } catch (err) {
      this.statusText = `打开悬浮速记失败: ${String(err)}`;
    }
  }

  async fetchKnowledgeGraph(
    centerPath: string | null,
    maxHops = 2
  ): Promise<KnowledgeGraphData> {
    if (!this.isTauriRuntime) {
      return { nodes: [], edges: [] };
    }
    return await invoke<KnowledgeGraphData>("get_knowledge_graph", {
      centerPath,
      maxHops,
    });
  }

  handleGraphSelectNode(node: GraphNode) {
    if (node.is_phantom) {
      void this.createNewNote(node.title);
    } else {
      void this.openNote(node.path);
    }
  }

  async getNoteHeadingsForTarget(noteTarget: string): Promise<string[]> {
    const lower = noteTarget.trim().toLowerCase();
    if (!lower) return [];
    const matched = this.notes.find((n) => {
      const p = n.path.toLowerCase();
      return (
        n.title.toLowerCase() === lower ||
        p === lower ||
        p === `${lower}.md` ||
        p.endsWith(`/${lower}.md`)
      );
    });
    if (!matched || !this.isTauriRuntime) return [];
    if (matched.path === this.activePath && this.activeMeta) {
      return this.activeMeta.headings.map((h) => h.text);
    }
    try {
      const meta = await invoke<DocumentMeta | null>("get_note_meta", { path: matched.path });
      return meta?.headings.map((h) => h.text) ?? [];
    } catch {
      return [];
    }
  }

  async triggerAiAutoTag(options?: { background?: boolean; targetPath?: string }) {
    const isBackground = options?.background ?? false;
    const path = options?.targetPath ?? this.activePath;
    if (!path || !this.isTauriRuntime) return;
    if (!this.aiConfig.enabled) {
      if (!isBackground) {
        this.showSettings = true;
      }
      return;
    }

    await this.flushAndWait();
    if (!isBackground) {
      this.aiBusy = true;
      this.aiError = "";
    }
    try {
      const resp = await invoke<AiAutoTagResponse>("ai_auto_tag_note", { path });
      if (resp.summary) {
        this.upsertLocalNoteSummary(resp.summary);
      }
      if (resp.updated_markdown && this.activePath === path) {
        this.activeInitialDoc = resp.updated_markdown;
        this.editorHandle?.applyExternalUpdate(path, resp.updated_markdown);
      }
      if (this.activePath === path) {
        await this.refreshMeta(path);
      }
      this.vaultTags = await invoke<TagSummary[]>("list_vault_tags");
      if (!isBackground) {
        this.statusText = `已更新 AI 标签 (${resp.tags.join(", ")})`;
      }
    } catch (err) {
      if (!isBackground && this.activePath === path) {
        this.aiError = String(err);
      }
    } finally {
      if (!isBackground) {
        this.aiBusy = false;
      }
    }
  }

  async triggerBuildEmbeddings(): Promise<string> {
    if (!this.isTauriRuntime) return "请在桌面端构建向量索引";
    this.embeddingBusy = true;
    this.embeddingStatus = "正在增量生成 int8 量化向量...";
    let totalEmbedded = 0;
    try {
      for (let round = 0; round < 20; round++) {
        const rep = await invoke<EmbeddingIndexReport>("ai_index_embeddings", {
          batchLimit: 32,
        });
        totalEmbedded += rep.embedded_chunks;
        if (rep.remaining_chunks === 0 || rep.embedded_chunks === 0) {
          const msg =
            totalEmbedded > 0
              ? `已完成 ${totalEmbedded} 个语义分块的 int8 向量索引 (${rep.model_id})`
              : `全库分块已是最新向量索引 (${rep.model_id})`;
          this.embeddingStatus = msg;
          this.statusText = msg;
          if (this.activePath) {
            await this.refreshMeta(this.activePath);
          }
          return msg;
        }
        this.embeddingStatus = `已索引 ${totalEmbedded} 块，剩余 ${rep.remaining_chunks} 块...`;
      }
      const msg = `本次已增量索引 ${totalEmbedded} 个分块`;
      this.embeddingStatus = msg;
      return msg;
    } catch (err) {
      const msg = `向量索引失败: ${String(err)}`;
      this.embeddingStatus = msg;
      return msg;
    } finally {
      this.embeddingBusy = false;
    }
  }

  async saveKeywordSettings(settings: KeywordSettings) {
    this.keywordSettings = settings;
    if (this.isTauriRuntime) {
      await invoke("save_keyword_settings", { settings });
    }
  }

  async saveAiConfig(cfg: AiConfig) {
    this.aiConfig = cfg;
    if (this.isTauriRuntime) {
      await invoke("save_ai_config", { config: cfg });
    }
  }

  async resolveConflictWithStrategy(id: number, strategy: ConflictResolutionStrategy) {
    if (!this.isTauriRuntime) return;
    await this.flushAndWait();
    await invoke("resolve_conflict_with_strategy", { id, strategy });
    this.conflicts = await invoke<SyncConflictRecord[]>("list_conflicts");
    await this.refreshNoteList(false);
    if (this.activePath) {
      await this.reloadActiveFromExternalIfClean();
    }
    this.scheduleIdleAutoSync(2_000);
  }
}
