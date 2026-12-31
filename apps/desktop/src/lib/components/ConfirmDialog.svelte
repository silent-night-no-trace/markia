<script lang="ts">
  import { AlertDialog } from "bits-ui";

  interface Props {
    open: boolean;
    notePath: string | null;
    onconfirm: () => void;
    oncancel: () => void;
  }

  let { open = $bindable(false), notePath, onconfirm, oncancel }: Props = $props();
</script>

<AlertDialog.Root
  bind:open
  onOpenChange={(next) => {
    if (!next) oncancel();
  }}
>
  <AlertDialog.Portal>
    <AlertDialog.Overlay class="fixed inset-0 z-50 bg-black/45 backdrop-blur-[2px]" />
    <AlertDialog.Content
      class="bg-canvas border-subtle fixed top-1/2 left-1/2 z-50 w-full max-w-sm -translate-x-1/2 -translate-y-1/2 rounded-xl border p-5 shadow-2xl outline-none"
    >
      <AlertDialog.Title class="text-sm font-semibold">确认删除笔记</AlertDialog.Title>
      <AlertDialog.Description class="text-muted mt-2 text-xs leading-relaxed">
        即将删除本地文件 <span class="text-fg font-mono">{notePath ?? ""}</span>。删除后下次同步将生成远端墓碑记录。
      </AlertDialog.Description>
      <div class="mt-4 flex justify-end gap-2">
        <AlertDialog.Cancel
          onclick={oncancel}
          class="border-subtle hover:bg-hover rounded-md border px-3 py-1.5 text-xs transition-colors"
        >
          取消
        </AlertDialog.Cancel>
        <AlertDialog.Action
          onclick={onconfirm}
          class="rounded-md bg-red-600 px-3 py-1.5 text-xs font-medium text-white transition-opacity hover:opacity-90"
        >
          确认删除
        </AlertDialog.Action>
      </div>
    </AlertDialog.Content>
  </AlertDialog.Portal>
</AlertDialog.Root>
