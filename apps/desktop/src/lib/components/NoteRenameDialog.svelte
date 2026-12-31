<script lang="ts">
  import { Dialog } from "bits-ui";
  import { X } from "lucide-svelte";

  interface Props {
    open: boolean;
    currentPath: string;
    autoFollowAssets: boolean;
    onconfirm: (newPath: string) => Promise<boolean>;
    onclose: () => void;
  }

  let {
    open = $bindable(false),
    currentPath,
    autoFollowAssets,
    onconfirm,
    onclose,
  }: Props = $props();

  let draft = $state("");
  let errorMsg = $state("");
  let busy = $state(false);
  let inputEl: HTMLInputElement | undefined = $state();

  $effect(() => {
    if (open) {
      draft = currentPath.replace(/\.md$/i, "");
      errorMsg = "";
      queueMicrotask(() => {
        inputEl?.focus();
        inputEl?.select();
      });
    }
  });

  async function submit() {
    const clean = draft.trim();
    if (!clean) {
      errorMsg = "文件名不能为空";
      return;
    }
    busy = true;
    errorMsg = "";
    const ok = await onconfirm(clean);
    busy = false;
    if (ok) {
      open = false;
      onclose();
    } else {
      errorMsg = "重命名失败，请检查目标路径是否已存在同名笔记";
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
    <Dialog.Overlay class="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px]" />
    <Dialog.Content
      class="bg-canvas border-subtle fixed top-1/2 left-1/2 z-50 w-[calc(100%-2rem)] max-w-md -translate-x-1/2 -translate-y-1/2 rounded-xl border p-5 shadow-2xl outline-none"
    >
      <div class="mb-3 flex items-center justify-between">
        <Dialog.Title class="text-sm font-semibold">重命名 / 移动当前笔记</Dialog.Title>
        <Dialog.Close onclick={onclose} class="hover:bg-hover rounded p-1">
          <X class="h-4 w-4" />
        </Dialog.Close>
      </div>

      <div class="space-y-3 text-xs">
        <div>
          <label for="rename-note-input" class="text-muted mb-1 block">
            新文件名或相对路径（如 `backend/SpringSecurity`）：
          </label>
          <div class="flex items-center gap-1.5">
            <input
              id="rename-note-input"
              bind:this={inputEl}
              type="text"
              bind:value={draft}
              onkeydown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void submit();
                }
              }}
              class="border-subtle flex-1 rounded-md border bg-transparent px-2.5 py-1.5 font-mono outline-none"
            />
            <span class="text-muted font-mono">.md</span>
          </div>
        </div>

        {#if autoFollowAssets}
          <p class="text-muted text-[11px]">
            若存在同级 <code class="font-mono">.assets</code> 图片目录，将自动一并重命名并更新笔记内相对图片链接。
          </p>
        {/if}

        {#if errorMsg}
          <p class="text-red-500">{errorMsg}</p>
        {/if}

        <div class="flex justify-end gap-2 pt-2">
          <button
            type="button"
            onclick={() => {
              open = false;
              onclose();
            }}
            class="border-subtle hover:bg-hover rounded-md border px-3 py-1.5"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy}
            onclick={() => void submit()}
            class="bg-accent rounded-md px-3 py-1.5 font-medium text-white disabled:opacity-50"
          >
            {busy ? "处理中..." : "确认重命名"}
          </button>
        </div>
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
