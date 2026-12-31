<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { Calendar, Hash, Inbox, Send, X } from "lucide-svelte";

  let content = $state("");
  let tagInput = $state("");
  let mode = $state<"inbox" | "daily">("inbox");
  let saving = $state(false);
  let feedback = $state("");
  let textareaEl: HTMLTextAreaElement | undefined = $state();

  $effect(() => {
    textareaEl?.focus();
    let unlisten: (() => void) | undefined;
    void listen("quick-capture-focus", () => {
      feedback = "";
      textareaEl?.focus();
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  });

  async function hideHud() {
    try {
      await invoke("hide_quick_capture_hud");
    } catch {
      window.close();
    }
  }

  async function submitCapture() {
    const trimmed = content.trim();
    if (!trimmed || saving) return;
    saving = true;
    feedback = "";
    const tags = tagInput
      .split(/[\s,，]+/)
      .map((s) => s.trim().replace(/^#/, ""))
      .filter(Boolean);

    try {
      await invoke("submit_quick_capture", {
        content: trimmed,
        mode,
        tags,
      });
      content = "";
      tagInput = "";
      feedback = "已落盘 ✓";
      await hideHud();
    } catch (err) {
      feedback = `保存失败: ${String(err)}`;
    } finally {
      saving = false;
    }
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      void hideHud();
    } else if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      void submitCapture();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<main
  onkeydown={handleKeyDown}
  class="bg-canvas text-fg flex h-dvh w-screen flex-col justify-between p-3.5 text-xs select-none"
>
  <div class="flex items-center justify-between gap-2 pb-2">
    <div class="border-subtle flex items-center rounded-lg border p-0.5">
      <button
        type="button"
        onclick={() => (mode = "inbox")}
        class={`flex items-center gap-1 rounded-md px-2.5 py-1 transition-colors ${mode === "inbox" ? "bg-accent text-white" : "hover:bg-hover"}`}
      >
        <Inbox class="h-3.5 w-3.5" />
        <span>新建速记 (inbox/)</span>
      </button>
      <button
        type="button"
        onclick={() => (mode = "daily")}
        class={`flex items-center gap-1 rounded-md px-2.5 py-1 transition-colors ${mode === "daily" ? "bg-accent text-white" : "hover:bg-hover"}`}
      >
        <Calendar class="h-3.5 w-3.5" />
        <span>追加今日日记</span>
      </button>
    </div>

    <button
      type="button"
      onclick={() => void hideHud()}
      class="hover:bg-hover text-muted rounded p-1"
      title="隐藏小窗 (Esc)"
    >
      <X class="h-4 w-4" />
    </button>
  </div>

  <textarea
    bind:this={textareaEl}
    bind:value={content}
    placeholder="随时捕捉灵感、代码片段或待办（支持标准 Markdown，按 ⌘+Enter 立即落盘）..."
    class="border-subtle flex-1 resize-none rounded-lg border bg-transparent p-2.5 font-sans text-[13.5px] leading-relaxed outline-none select-text"
  ></textarea>

  <div class="mt-2.5 flex items-center justify-between gap-2">
    <div class="border-subtle flex min-w-0 flex-1 items-center gap-1.5 rounded-md border px-2 py-1">
      <Hash class="text-muted h-3.5 w-3.5 shrink-0" />
      <input
        type="text"
        bind:value={tagInput}
        placeholder="可选标签（空格分隔，如 灵感 待办）"
        class="w-full bg-transparent text-xs outline-none"
      />
    </div>

    {#if feedback}
      <span class="text-muted shrink-0 text-[11px]">{feedback}</span>
    {/if}

    <button
      type="button"
      disabled={saving || !content.trim()}
      onclick={() => void submitCapture()}
      class="bg-accent flex shrink-0 items-center gap-1.5 rounded-md px-3 py-1.5 font-medium text-white transition-opacity disabled:opacity-45"
    >
      <Send class="h-3.5 w-3.5" />
      <span>{saving ? "保存中..." : "保存 (⌘↵)"}</span>
    </button>
  </div>
</main>
