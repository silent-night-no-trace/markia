<script lang="ts">
  import { Compass, Hash, Link2, ListTree, Network, Sparkles, Tag } from "lucide-svelte";
  import { fileStemFromPath, hasDistinctHeadingTitle } from "../note-label";
  import type { DocumentMeta } from "../types";

  interface Props {
    activePath: string;
    activeMeta: DocumentMeta | null;
    aiBusy: boolean;
    aiSummary: string;
    aiError: string;
    onscrolltoline: (line: number) => void;
    onkeywordclick: (keyword: string) => void;
    ontriggeraikeywords: () => void;
    ontriggeraitags: () => void;
    ontriggeraisummarize: () => void;
    onopengraph: () => void;
    onopennote: (path: string) => void;
  }

  let {
    activePath,
    activeMeta,
    aiBusy,
    aiSummary,
    aiError,
    onscrolltoline,
    onkeywordclick,
    ontriggeraikeywords,
    ontriggeraitags,
    ontriggeraisummarize,
    onopengraph,
    onopennote,
  }: Props = $props();
</script>

<aside
  class="bg-sidebar border-subtle flex h-full w-full flex-col gap-5 overflow-y-auto border-l p-4 text-xs"
>
  <!-- Clickable Outline -->
  <section>
    <div class="text-muted mb-2 flex items-center gap-1.5 font-semibold">
      <ListTree class="h-3.5 w-3.5" />
      <span>大纲</span>
    </div>
    {#if activeMeta && activeMeta.headings.length > 0}
      <ul class="space-y-0.5">
        {#each activeMeta.headings as h (`${h.line_number}:${h.byte_offset}`)}
          <li>
            <button
              type="button"
              onclick={() => onscrolltoline(h.line_number)}
              class="hover:bg-hover w-full truncate rounded py-1 text-left opacity-85 transition-colors hover:opacity-100"
              style="padding-left: {(h.level - 1) * 10 + 6}px;"
            >
              {h.text}
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="text-muted">暂无标题</p>
    {/if}
  </section>

  <!-- Tags & AI Auto-Tagger -->
  <section>
    <div class="mb-2 flex items-center justify-between">
      <div class="text-muted flex items-center gap-1.5 font-semibold">
        <Tag class="h-3.5 w-3.5" />
        <span>标签</span>
      </div>
      <button
        type="button"
        disabled={aiBusy || !activePath}
        onclick={ontriggeraitags}
        class="text-accent hover:bg-hover rounded px-1.5 py-0.5 text-[11px] transition-colors disabled:opacity-40"
        title="调用 BYOK/Ollama 自动推荐并收敛分类标签"
      >
        AI 打标
      </button>
    </div>
    {#if activeMeta && activeMeta.tags && activeMeta.tags.length > 0}
      <div class="flex flex-wrap gap-1.5">
        {#each activeMeta.tags as tag (tag)}
          <button
            type="button"
            onclick={() => onkeywordclick(tag)}
            class="bg-accent/10 text-accent hover:bg-accent/20 rounded-md px-2 py-0.5 text-[11px] transition-colors"
          >
            #{tag}
          </button>
        {/each}
      </div>
    {:else}
      <p class="text-muted">在正文输入 #标签 或点击 AI 打标</p>
    {/if}
  </section>

  <!-- Keywords -->
  <section>
    <div class="mb-2 flex items-center justify-between">
      <div class="text-muted flex items-center gap-1.5 font-semibold">
        <Hash class="h-3.5 w-3.5" />
        <span>关键词</span>
      </div>
      <button
        type="button"
        disabled={aiBusy || !activePath}
        onclick={ontriggeraikeywords}
        class="text-accent hover:bg-hover rounded px-1.5 py-0.5 text-[11px] transition-colors disabled:opacity-40"
        title="调用 BYOK/Ollama 补齐语义关键词"
      >
        AI 增强
      </button>
    </div>
    {#if activeMeta && activeMeta.keywords.length > 0}
      <div class="flex flex-wrap gap-1.5">
        {#each activeMeta.keywords as kw (`${kw.source}:${kw.normalized}`)}
          <button
            type="button"
            onclick={() => onkeywordclick(kw.keyword)}
            class="border-subtle hover:bg-hover rounded-md border px-2 py-0.5 text-[11px] transition-colors"
            title={`来源: ${kw.source}`}
          >
            {kw.keyword}
          </button>
        {/each}
      </div>
    {:else}
      <p class="text-muted">输入内容后自动提取</p>
    {/if}
  </section>

  <!-- AI Summary -->
  <section>
    <div class="mb-2 flex items-center justify-between">
      <div class="text-muted flex items-center gap-1.5 font-semibold">
        <Sparkles class="h-3.5 w-3.5" />
        <span>AI 摘要</span>
      </div>
      <button
        type="button"
        disabled={aiBusy || !activePath}
        onclick={ontriggeraisummarize}
        class="text-accent hover:bg-hover rounded px-1.5 py-0.5 text-[11px] transition-colors disabled:opacity-40"
      >
        {aiBusy ? "生成中..." : "生成摘要"}
      </button>
    </div>
    {#if aiError}
      <p class="text-[11px] text-red-500">{aiError}</p>
    {:else if aiSummary}
      <div
        class="border-subtle bg-canvas rounded-md border p-2.5 leading-relaxed whitespace-pre-wrap select-text"
      >
        {aiSummary}
      </div>
    {:else}
      <p class="text-muted">支持 BYOK / 本地 Ollama 一键提炼要点</p>
    {/if}
  </section>

  <!-- Backlinks & Knowledge Graph -->
  <section>
    <div class="mb-2 flex items-center justify-between">
      <div class="text-muted flex items-center gap-1.5 font-semibold">
        <Link2 class="h-3.5 w-3.5" />
        <span>反向链接</span>
      </div>
      <button
        type="button"
        onclick={onopengraph}
        class="text-accent hover:bg-hover flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] transition-colors"
        title="打开双链知识图谱 (⌘G)"
      >
        <Network class="h-3 w-3" />
        <span>查看图谱</span>
      </button>
    </div>
    {#if activeMeta && activeMeta.backlinks.length > 0}
      <ul class="space-y-1.5">
        {#each activeMeta.backlinks as bl (bl.source_path)}
          <li>
            <button
              type="button"
              onclick={() => onopennote(bl.source_path)}
              class="border-subtle hover:bg-hover w-full rounded-md border p-2 text-left transition-colors"
            >
              <div class="flex min-w-0 items-center gap-1.5">
                <span class="truncate font-medium">{fileStemFromPath(bl.source_path)}</span>
                {#if hasDistinctHeadingTitle(bl.source_path, bl.source_title)}
                  <span class="text-muted truncate text-[11px]">· {bl.source_title}</span>
                {/if}
              </div>
              {#if bl.context_snippet}
                <div class="mt-0.5 line-clamp-2 opacity-70">{bl.context_snippet}</div>
              {/if}
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="text-muted">暂无其他笔记链接到此文档</p>
    {/if}
  </section>

  <!-- Quantized Vector Semantic Related Historical Notes -->
  <section>
    <div class="text-muted mb-2 flex items-center gap-1.5 font-semibold">
      <Compass class="h-3.5 w-3.5" />
      <span>相关历史笔记</span>
    </div>
    {#if activeMeta && activeMeta.related_notes && activeMeta.related_notes.length > 0}
      <ul class="space-y-1.5">
        {#each activeMeta.related_notes as rel (rel.path)}
          <li>
            <button
              type="button"
              onclick={() => onopennote(rel.path)}
              class="border-subtle hover:bg-hover w-full rounded-md border p-2 text-left transition-colors"
            >
              <div class="flex min-w-0 items-center gap-1.5">
                <span class="truncate font-medium">{fileStemFromPath(rel.path)}</span>
                {#if hasDistinctHeadingTitle(rel.path, rel.title)}
                  <span class="text-muted truncate text-[11px]">· {rel.title}</span>
                {/if}
              </div>
              <div class="text-muted mt-0.5 truncate text-[10.5px]">{rel.reason}</div>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="text-muted">基于本地 int8 量化向量自动发现语义关联笔记</p>
    {/if}
  </section>
</aside>
