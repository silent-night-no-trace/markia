<script lang="ts">
  import { Dialog } from "bits-ui";
  import { X } from "lucide-svelte";

  interface Props {
    open: boolean;
    onclose: () => void;
  }

  let { open = $bindable(false), onclose }: Props = $props();

  const isMac =
    typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform);
  const mod = isMac ? "⌘" : "Ctrl+";
  const opt = isMac ? "⌥" : "Alt+";
  const shift = isMac ? "⇧" : "Shift+";

  const sections = [
    {
      title: "段落结构",
      items: [
        ["一级 ~ 六级标题", `${mod}1 ~ ${mod}6`],
        ["正文段落", `${mod}0`],
        ["提升 / 降低标题级别", `${mod}= / ${mod}-`],
        ["插入 GFM 表格", `${opt}${mod}T`],
        ["代码块 (```lang)", `${opt}${mod}C`],
        ["数学公式块 ($$)", `${opt}${mod}M`],
        ["引用块 (>)", `${opt}${mod}Q`],
        ["有序 / 无序 / 任务列表", `${opt}${mod}O / U / X`],
      ],
    },
    {
      title: "行内格式与链接",
      items: [
        ["加粗 (**文本**)", `${mod}B`],
        ["斜体 (*文本*)", `${mod}I`],
        ["下划线 (<u>文本</u>)", `${mod}U`],
        ["行内代码 (`code`)", `${shift}${mod}\``],
        ["删除线 (~~文本~~)", `${shift}${mod}X`],
        ["高亮 (==文本==)", `${shift}${mod}H`],
        ["插入超链接 ([文本](url))", `${mod}K`],
        ["双链引用 ([[笔记]])", `${opt}${mod}L`],
        ["插入本地图片", `${shift}${mod}I`],
        ["修复选中 / 全文 Markdown 格式", `${shift}${opt}F`],
        ["清除行内样式", `${mod}\\`],
      ],
    },
    {
      title: "视图、查找与文件",
      items: [
        ["全局命令与混合检索", `${mod}P / ${shift}${mod}P`],
        ["双链知识图谱 (局部 / 全库)", `${mod}G`],
        ["悬浮速记小窗", `${opt}${mod}N`],
        ["源代码模式 ↔ 实时预览", `${mod}/`],
        ["专注模式 / 打字机模式", "F8 / F9"],
        ["页内查找 / 查找与替换", `${mod}F / ${opt}${mod}F`],
        ["新建笔记 / 快速速记", `${mod}N / ${shift}${mod}N`],
        ["打开今日日记", `${opt}${mod}D`],
        ["显示/隐藏左树 / 右栏", `${shift}${mod}L / R`],
      ],
    },
    {
      title: "高阶语法与图片增强",
      items: [
        ["双链与标签自动补全", "输入 [[笔记#标题 或 #标签"],
        ["Mermaid 图表与数学公式", "```mermaid 与 $...$ / $$...$$ 懒加载预览"],
        ["图片缩放与资产操作", "鼠标悬停图片右上角 / 右键图片"],
        ["粘贴截图防清理归档", "默认直存同级 ./<笔记名>.assets/"],
      ],
    },
  ];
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
      class="bg-canvas border-subtle fixed top-1/2 left-1/2 z-50 max-h-[85vh] w-[calc(100%-2rem)] max-w-2xl -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-xl border p-5 shadow-2xl outline-none"
    >
      <div class="mb-4 flex items-center justify-between">
        <Dialog.Title class="text-sm font-semibold">Markdown 语法与快捷键速查</Dialog.Title>
        <Dialog.Close onclick={onclose} class="hover:bg-hover rounded p-1">
          <X class="h-4 w-4" />
        </Dialog.Close>
      </div>

      <div class="grid gap-4 text-xs sm:grid-cols-2">
        {#each sections as sec (sec.title)}
          <div class="border-subtle rounded-lg border p-3">
            <h4 class="mb-2 font-semibold">{sec.title}</h4>
            <div class="space-y-1.5">
              {#each sec.items as [label, key] (label)}
                <div class="flex items-center justify-between gap-2">
                  <span class="text-muted">{label}</span>
                  <kbd class="bg-sidebar border-subtle rounded border px-1.5 py-0.5 font-mono text-[11px]">
                    {key}
                  </kbd>
                </div>
              {/each}
            </div>
          </div>
        {/each}
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
