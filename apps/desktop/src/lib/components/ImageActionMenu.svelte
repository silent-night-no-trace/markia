<script lang="ts">
  import type { ImageActionRequest } from "@markia/editor";
  import { Dialog } from "bits-ui";
  import {
    Archive,
    Copy,
    ExternalLink,
    FolderInput,
    FolderOpen,
    Image as ImageIcon,
    Link2,
    Pencil,
    X,
  } from "lucide-svelte";
  import { scale } from "svelte/transition";
  import { fileStemFromPath } from "../note-label";
  import type { ImageSaveMode } from "../types";

  interface Props {
    request: ImageActionRequest | null;
    activeNotePath: string;
    defaultCustomDir: string;
    onclose: () => void;
    onpickdirectory: (initialDir?: string) => Promise<string | null>;
    onarchivequick: (req: ImageActionRequest) => Promise<void>;
    oncopyimage: (
      req: ImageActionRequest,
      mode: ImageSaveMode,
      customDir: string
    ) => Promise<void>;
    onmoveimage: (
      req: ImageActionRequest,
      mode: ImageSaveMode,
      customDir: string,
      updateAllNotes: boolean
    ) => Promise<void>;
    onrenameimage: (
      req: ImageActionRequest,
      newName: string,
      updateAlt: boolean,
      updateAllNotes: boolean
    ) => Promise<void>;
    onrevealinfinder: (req: ImageActionRequest) => Promise<void>;
  }

  let {
    request,
    activeNotePath,
    defaultCustomDir,
    onclose,
    onpickdirectory,
    onarchivequick,
    oncopyimage,
    onmoveimage,
    onrenameimage,
    onrevealinfinder,
  }: Props = $props();

  type ActiveModalMode = "none" | "context_menu" | "copy_to" | "move_to" | "rename";

  let viewMode = $state<ActiveModalMode>("none");
  let targetMode = $state<ImageSaveMode>("sibling_assets");
  let customDirDraft = $state("");
  let renameDraft = $state("");
  let lockedExt = $state("png");
  let updateAltOnRename = $state(true);
  let updateAllNotes = $state(true);
  let busy = $state(false);
  let errorMsg = $state("");
  let renameInputEl: HTMLInputElement | undefined = $state();

  const zoomPresets = [33, 50, 67, 100, 150];

  let noteStem = $derived(activeNotePath ? fileStemFromPath(activeNotePath) : "笔记");
  let imageFileName = $derived.by(() => {
    if (!request) return "";
    const clean = request.src.split("?")[0].split("#")[0];
    return clean.split(/[\\/]/).pop() ?? request.src;
  });

  let menuCoords = $derived.by(() => {
    if (!request) return { left: 0, top: 0 };
    const maxW = typeof window !== "undefined" ? window.innerWidth - 252 : 800;
    const maxH = typeof window !== "undefined" ? window.innerHeight - 300 : 500;
    return {
      left: Math.max(12, Math.min(request.clientX, maxW)),
      top: Math.max(12, Math.min(request.clientY, maxH)),
    };
  });

  $effect(() => {
    if (!request) {
      viewMode = "none";
      errorMsg = "";
      busy = false;
      return;
    }

    errorMsg = "";
    busy = false;
    customDirDraft = defaultCustomDir || "/usr/local/develop/markdown-source-image";
    targetMode = "sibling_assets";
    updateAllNotes = true;
    updateAltOnRename = true;

    const fname = (request.src.split("?")[0].split("#")[0].split(/[\\/]/).pop() ?? "image.png").trim();
    const dotIdx = fname.lastIndexOf(".");
    if (dotIdx > 0 && dotIdx < fname.length - 1) {
      renameDraft = fname.slice(0, dotIdx);
      lockedExt = fname.slice(dotIdx + 1).toLowerCase();
    } else {
      renameDraft = fname;
      lockedExt = "png";
    }

    if (request.action === "context_menu") {
      viewMode = "context_menu";
    } else if (request.action === "copy_to") {
      viewMode = "copy_to";
    } else if (request.action === "move_to") {
      viewMode = "move_to";
    } else if (request.action === "rename") {
      viewMode = "rename";
    } else {
      viewMode = "none";
    }
  });

  $effect(() => {
    if (viewMode === "rename") {
      queueMicrotask(() => {
        renameInputEl?.focus();
        renameInputEl?.select();
      });
    }
  });

  function applyZoomPreset(pct: number) {
    if (!request) return;
    request.applyUpdate({ zoomPercent: pct });
    onclose();
  }

  async function browseTargetDirectory() {
    const picked = await onpickdirectory(customDirDraft);
    if (picked) {
      customDirDraft = picked;
      targetMode = "custom_dir";
    }
  }

  async function submitCopyOrMove() {
    if (!request) return;
    if (targetMode === "custom_dir" && !customDirDraft.trim()) {
      errorMsg = "请选择或填写目标文件夹路径";
      return;
    }
    busy = true;
    errorMsg = "";
    try {
      if (viewMode === "copy_to") {
        await oncopyimage(request, targetMode, customDirDraft.trim());
      } else {
        await onmoveimage(request, targetMode, customDirDraft.trim(), updateAllNotes);
      }
      onclose();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      busy = false;
    }
  }

  async function submitRename() {
    if (!request) return;
    const clean = renameDraft.trim();
    if (!clean) {
      errorMsg = "新图片名称不能为空";
      return;
    }
    busy = true;
    errorMsg = "";
    try {
      const fullName = clean.toLowerCase().endsWith(`.${lockedExt}`)
        ? clean
        : `${clean}.${lockedExt}`;
      await onrenameimage(request, fullName, updateAltOnRename, updateAllNotes);
      onclose();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      busy = false;
    }
  }

  let dialogOpen = $derived(
    viewMode === "copy_to" || viewMode === "move_to" || viewMode === "rename"
  );
</script>

<!-- 1. Floating macOS-style Glassmorphic Image Popover Menu -->
{#if request && viewMode === "context_menu"}
  <button
    type="button"
    aria-label="关闭图片菜单"
    onclick={onclose}
    oncontextmenu={(e) => {
      e.preventDefault();
      onclose();
    }}
    class="fixed inset-0 z-40 cursor-default bg-transparent"
  ></button>

  <div
    transition:scale={{ duration: 120, start: 0.96 }}
    style={`left:${menuCoords.left}px; top:${menuCoords.top}px;`}
    class="bg-canvas/95 border-subtle fixed z-50 w-58 rounded-xl border p-1.5 text-xs shadow-[0_14px_38px_-8px_rgba(0,0,0,0.28)] backdrop-blur-xl select-none"
  >
    <!-- Compact Filename & Current Zoom Header -->
    <div class="flex items-center justify-between gap-2 px-2 py-1.5">
      <div class="flex min-w-0 items-center gap-1.5">
        <ImageIcon class="text-muted h-3.5 w-3.5 shrink-0" />
        <span class="truncate text-[11px] font-medium" title={request.src}>{imageFileName}</span>
      </div>
      <span class="bg-sidebar text-muted shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-medium">
        {request.zoomPercent ?? 100}%
      </span>
    </div>

    <!-- Sleek Segmented Zoom Track (`<img style="zoom:50%;">` / `![alt](src)`) -->
    <div class="px-1.5 pb-1.5">
      <div class="bg-sidebar/90 grid grid-cols-5 gap-0.5 rounded-lg p-0.5">
        {#each zoomPresets as pct (pct)}
          <button
            type="button"
            onclick={() => applyZoomPreset(pct)}
            class={[
              "rounded-md py-1 text-center text-[11px] transition-all",
              (request.zoomPercent ?? 100) === pct
                ? "bg-canvas text-fg font-semibold shadow-xs"
                : "text-muted hover:text-fg",
            ]}
          >
            {pct}%
          </button>
        {/each}
      </div>
    </div>

    <div class="bg-subtle/70 mx-1.5 my-1 h-px"></div>

    <div class="space-y-0.5">
      <button
        type="button"
        onclick={() => {
          const req = request;
          onclose();
          if (req) void onarchivequick(req);
        }}
        class="hover:bg-hover flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors"
      >
        <span class="flex items-center gap-2">
          <Archive class="text-accent h-3.5 w-3.5 shrink-0" />
          <span>归档至同级目录</span>
        </span>
        <span class="text-muted text-[10px]">.assets</span>
      </button>

      <button
        type="button"
        onclick={() => (viewMode = "copy_to")}
        class="hover:bg-hover flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors"
      >
        <Copy class="text-muted h-3.5 w-3.5 shrink-0" />
        <span>复制到指定位置...</span>
      </button>

      <button
        type="button"
        onclick={() => (viewMode = "move_to")}
        class="hover:bg-hover flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors"
      >
        <FolderInput class="text-muted h-3.5 w-3.5 shrink-0" />
        <span>移动到指定位置...</span>
      </button>

      <button
        type="button"
        onclick={() => (viewMode = "rename")}
        class="hover:bg-hover flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors"
      >
        <Pencil class="text-muted h-3.5 w-3.5 shrink-0" />
        <span>重命名图片...</span>
      </button>
    </div>

    <div class="bg-subtle/70 mx-1.5 my-1 h-px"></div>

    <div class="space-y-0.5">
      <button
        type="button"
        onclick={() => {
          const req = request;
          onclose();
          if (req) void onrevealinfinder(req);
        }}
        class="hover:bg-hover flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors"
      >
        <ExternalLink class="text-muted h-3.5 w-3.5 shrink-0" />
        <span>在 Finder 中显示</span>
      </button>

      <button
        type="button"
        onclick={() => {
          void navigator.clipboard?.writeText(request.src);
          onclose();
        }}
        class="hover:bg-hover flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors"
      >
        <Link2 class="text-muted h-3.5 w-3.5 shrink-0" />
        <span>复制图片路径</span>
      </button>
    </div>
  </div>
{/if}

<!-- 2. Copy / Move / Rename Image Dialog -->
<Dialog.Root
  open={dialogOpen}
  onOpenChange={(next) => {
    if (!next) onclose();
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px]" />
    <Dialog.Content
      class="bg-canvas border-subtle fixed top-1/2 left-1/2 z-50 w-[calc(100%-2rem)] max-w-md -translate-x-1/2 -translate-y-1/2 rounded-xl border p-5 shadow-2xl outline-none"
    >
      <div class="mb-3 flex items-center justify-between">
        <Dialog.Title class="text-sm font-semibold">
          {#if viewMode === "copy_to"}
            复制图片到指定位置
          {:else if viewMode === "move_to"}
            移动图片到指定位置
          {:else}
            重命名图片文件
          {/if}
        </Dialog.Title>
        <Dialog.Close onclick={onclose} class="hover:bg-hover rounded p-1">
          <X class="h-4 w-4" />
        </Dialog.Close>
      </div>

      {#if viewMode === "copy_to" || viewMode === "move_to"}
        <div class="space-y-3 text-xs">
          <div class="text-muted truncate font-mono text-[11px]">
            原路径：{request?.src ?? ""}
          </div>

          <div class="space-y-2">
            <label class="border-subtle hover:bg-hover/50 flex cursor-pointer items-start gap-2 rounded-lg border p-2.5">
              <input
                type="radio"
                name="img-target-mode"
                value="sibling_assets"
                bind:group={targetMode}
                class="mt-0.5"
              />
              <div>
                <div class="font-medium">
                  当前笔记同级目录 <code class="font-mono">./{noteStem}.assets/</code>（推荐）
                </div>
                <div class="text-muted mt-0.5 text-[11px]">
                  存于你自己的笔记文件夹内，使用相对路径，防系统清理且支持多端加密同步
                </div>
              </div>
            </label>

            <label class="border-subtle hover:bg-hover/50 flex cursor-pointer items-start gap-2 rounded-lg border p-2.5">
              <input
                type="radio"
                name="img-target-mode"
                value="vault_assets"
                bind:group={targetMode}
                class="mt-0.5"
              />
              <div>
                <div class="font-medium">笔记库统一 <code class="font-mono">assets/</code> 目录</div>
                <div class="text-muted mt-0.5 text-[11px]">
                  归档至当前笔记库根目录 `assets/YYYYMM/`，自动使用相对路径
                </div>
              </div>
            </label>

            <div class="border-subtle rounded-lg border p-2.5">
              <label class="flex cursor-pointer items-center gap-2">
                <input
                  type="radio"
                  name="img-target-mode"
                  value="custom_dir"
                  bind:group={targetMode}
                />
                <span class="font-medium">指定任意目录路径</span>
              </label>
              <div class="mt-2 flex items-center gap-1.5">
                <input
                  type="text"
                  bind:value={customDirDraft}
                  onfocus={() => (targetMode = "custom_dir")}
                  placeholder="/usr/local/develop/markdown-source-image"
                  class="border-subtle flex-1 rounded border bg-transparent px-2 py-1.5 font-mono text-[11px] outline-none"
                />
                <button
                  type="button"
                  onclick={() => void browseTargetDirectory()}
                  class="border-subtle hover:bg-hover flex shrink-0 items-center gap-1 rounded border px-2 py-1.5"
                >
                  <FolderOpen class="h-3.5 w-3.5" />
                  <span>浏览...</span>
                </button>
              </div>
            </div>
          </div>

          {#if viewMode === "move_to"}
            <label class="flex cursor-pointer items-center gap-2 pt-1">
              <input type="checkbox" bind:checked={updateAllNotes} />
              <span>同步更新当前笔记库中所有引用该图片的笔记</span>
            </label>
          {/if}

          {#if errorMsg}
            <p class="text-red-500">{errorMsg}</p>
          {/if}

          <div class="flex justify-end gap-2 pt-2">
            <button
              type="button"
              onclick={onclose}
              class="border-subtle hover:bg-hover rounded-md border px-3 py-1.5"
            >
              取消
            </button>
            <button
              type="button"
              disabled={busy}
              onclick={() => void submitCopyOrMove()}
              class="bg-accent rounded-md px-3 py-1.5 font-medium text-white disabled:opacity-50"
            >
              {busy ? "处理中..." : viewMode === "copy_to" ? "确认复制并更新链接" : "确认移动并更新链接"}
            </button>
          </div>
        </div>
      {:else if viewMode === "rename"}
        <div class="space-y-3 text-xs">
          <div class="text-muted truncate font-mono text-[11px]">
            原文件：{imageFileName}
          </div>

          <div>
            <label for="img-rename-input" class="text-muted mb-1 block">新图片文件名：</label>
            <div class="flex items-center gap-1.5">
              <input
                id="img-rename-input"
                bind:this={renameInputEl}
                type="text"
                bind:value={renameDraft}
                onkeydown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void submitRename();
                  }
                }}
                class="border-subtle flex-1 rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
              />
              <span class="bg-sidebar border-subtle rounded border px-2 py-1.5 font-mono text-muted">
                .{lockedExt}
              </span>
            </div>
          </div>

          <label class="flex cursor-pointer items-center gap-2">
            <input type="checkbox" bind:checked={updateAltOnRename} />
            <span>同步将图片 `alt` 说明文本更新为新名称</span>
          </label>

          <label class="flex cursor-pointer items-center gap-2">
            <input type="checkbox" bind:checked={updateAllNotes} />
            <span>同步更新当前笔记库中所有引用该图片的笔记</span>
          </label>

          {#if errorMsg}
            <p class="text-red-500">{errorMsg}</p>
          {/if}

          <div class="flex justify-end gap-2 pt-2">
            <button
              type="button"
              onclick={onclose}
              class="border-subtle hover:bg-hover rounded-md border px-3 py-1.5"
            >
              取消
            </button>
            <button
              type="button"
              disabled={busy}
              onclick={() => void submitRename()}
              class="bg-accent rounded-md px-3 py-1.5 font-medium text-white disabled:opacity-50"
            >
              {busy ? "重命名中..." : "确认重命名"}
            </button>
          </div>
        </div>
      {/if}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
