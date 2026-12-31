<script lang="ts">
  import { ChevronDown, ChevronRight, ArrowDown, ArrowUp, X } from "lucide-svelte";

  interface Props {
    open: boolean;
    showReplace: boolean;
    matchCurrent: number;
    matchTotal: number;
    onquerychange: (query: string, caseSensitive: boolean) => void;
    onnext: () => void;
    onprev: () => void;
    onreplacecurrent: (replacement: string) => void;
    onreplaceall: (replacement: string) => void;
    ontogglereplace: () => void;
    onclose: () => void;
  }

  let {
    open,
    showReplace,
    matchCurrent,
    matchTotal,
    onquerychange,
    onnext,
    onprev,
    onreplacecurrent,
    onreplaceall,
    ontogglereplace,
    onclose,
  }: Props = $props();

  let query = $state("");
  let replacement = $state("");
  let caseSensitive = $state(false);
  let findInputEl: HTMLInputElement | undefined = $state();

  $effect(() => {
    if (open) {
      queueMicrotask(() => {
        findInputEl?.focus();
        findInputEl?.select();
        if (query) {
          onquerychange(query, caseSensitive);
        }
      });
    }
  });

  function handleFindInput() {
    onquerychange(query, caseSensitive);
  }

  function toggleCaseSensitive() {
    caseSensitive = !caseSensitive;
    onquerychange(query, caseSensitive);
  }

  function handleFindKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onclose();
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (e.shiftKey) {
        onprev();
      } else {
        onnext();
      }
    }
  }

  function handleReplaceKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onclose();
    } else if (e.key === "Enter") {
      e.preventDefault();
      onreplacecurrent(replacement);
    }
  }
</script>

{#if open}
  <div
    class="no-print bg-sidebar border-subtle absolute top-2 right-4 z-30 flex flex-col gap-1.5 rounded-lg border p-2 text-xs shadow-xl"
  >
    <div class="flex items-center gap-1.5">
      <button
        type="button"
        onclick={ontogglereplace}
        class="hover:bg-hover rounded p-1"
        title={showReplace ? "收起替换" : "展开替换"}
      >
        {#if showReplace}
          <ChevronDown class="h-3.5 w-3.5" />
        {:else}
          <ChevronRight class="h-3.5 w-3.5" />
        {/if}
      </button>

      <input
        bind:this={findInputEl}
        type="text"
        bind:value={query}
        oninput={handleFindInput}
        onkeydown={handleFindKeydown}
        placeholder="页内查找..."
        class="bg-canvas border-subtle w-44 rounded border px-2 py-1 outline-none sm:w-52"
      />

      <button
        type="button"
        onclick={toggleCaseSensitive}
        class={[
          "rounded px-1.5 py-1 font-mono text-[11px] transition-colors",
          caseSensitive ? "bg-accent text-white" : "hover:bg-hover text-muted",
        ]}
        title="区分大小写"
      >
        Aa
      </button>

      <span class="text-muted min-w-[46px] text-center font-mono text-[11px]">
        {query ? `${matchCurrent}/${matchTotal}` : "0/0"}
      </span>

      <button
        type="button"
        onclick={onprev}
        class="hover:bg-hover rounded p-1"
        title="上一处 (Shift+Enter)"
      >
        <ArrowUp class="h-3.5 w-3.5" />
      </button>
      <button
        type="button"
        onclick={onnext}
        class="hover:bg-hover rounded p-1"
        title="下一处 (Enter)"
      >
        <ArrowDown class="h-3.5 w-3.5" />
      </button>
      <button
        type="button"
        onclick={onclose}
        class="hover:bg-hover rounded p-1"
        title="关闭 (Esc)"
      >
        <X class="h-3.5 w-3.5" />
      </button>
    </div>

    {#if showReplace}
      <div class="flex items-center gap-1.5 pl-6">
        <input
          type="text"
          bind:value={replacement}
          onkeydown={handleReplaceKeydown}
          placeholder="替换为..."
          class="bg-canvas border-subtle w-44 rounded border px-2 py-1 outline-none sm:w-52"
        />
        <button
          type="button"
          onclick={() => onreplacecurrent(replacement)}
          class="border-subtle hover:bg-hover rounded border px-2 py-1"
        >
          替换
        </button>
        <button
          type="button"
          onclick={() => onreplaceall(replacement)}
          class="border-subtle hover:bg-hover rounded border px-2 py-1"
        >
          全部
        </button>
      </div>
    {/if}
  </div>
{/if}
