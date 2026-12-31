# AGENTS.md — Markia 开发规范与 AI 协作规则

本项目为 **Markia**（桌面优先、Local-First、纯 Markdown 笔记应用），采用 **Tauri v2 + Rust + Svelte 5 + Tailwind CSS v4 + shadcn-svelte + CodeMirror 6**。所有代码生成与修改必须严格遵守以下约束。

## 1. Svelte 5 强制规范（严禁混写 Svelte 4 语法）

- **必须使用 Svelte 5 Runes**：
  - 响应式状态用 `$state(...)` / `$state.raw(...)`
  - 派生状态用 `$derived(...)` / `$derived.by(...)`
  - 副作用用 `$effect(...)`（仅用于 DOM 同步、订阅、挂载第三方库，禁止滥用做数据派生）
  - 组件属性用 `let { foo, bar = 'default' }: Props = $props();`，双向绑定显式声明 `$bindable()`
- **严禁使用以下 Svelte 4 废弃写法**：
  - 禁止 `export let prop`（改用 `$props()`）
  - 禁止 `$:` 响应式语句（改用 `$derived` 或 `$effect`）
  - 禁止 `createEventDispatcher`（改用回调函数 Props，如 `onselect?: (id: string) => void`）
  - 禁止 `on:click` / `on:keydown` 指令（改用标准 DOM 属性 `onclick` / `onkeydown`）
  - 禁止 `<slot>` / `$$slots`（改用 Snippets `{#snippet ...}` 与 `{@render children?.()}`）
- **组件与动效**：
  - 优先使用 `shadcn-svelte`（基于 `bits-ui`）、`paneforge`（分屏）与 `lucide-svelte`（图标）。
  - 动效优先使用 CSS Transition 与 Svelte 原生 `transition:` / `animate:`，**禁止**引入重型动画库。
  - 样式统一使用 Tailwind CSS v4 与语义化 CSS 变量，保证明暗主题切换一致。

## 2. 编辑器与前端性能铁律

- **CodeMirror 6 状态隔离**：编辑中的文档内容与光标状态留在 `EditorView` 内部，**禁止**每次按键把全文写入 Svelte 全局状态或直接触发 Rust 写盘；通过 300–500 ms 防抖或失焦/保存事件经 Tauri Command 落盘与增量索引。
- **万级列表虚拟化**：文件树、搜索结果等长列表必须使用 `@tanstack/svelte-virtual`。
- **重型能力懒加载**：KaTeX、Mermaid、双链图谱（Canvas 2D）必须动态 `import()` 按需加载，不得拖慢冷启动（目标 `< 0.5s`）。

## 3. Rust 后端与架构约束

- **第一阶段专注桌面端（macOS / Windows / Linux）**，但 `crates/markia-core` 与 `crates/markia-sync` 必须保持纯 Rust、不依赖桌面专属 API（系统托盘/原生菜单等留在 `src-tauri`），为后期按需扩展移动端保留 100% 复用能力。
- **包体积红线（桌面端 8–15 MB）**：
  - HTTP 统一用 `reqwest`（开启 `rustls-tls` + `webpki-roots`，**禁用** `native-tls` / OpenSSL）。
  - 禁止引入重型 SDK（如 `aws-sdk-s3`）或大词典依赖（如 `jieba-rs`、`tantivy`）。
  - 中文全文检索使用 SQLite `FTS5 (unicode61)` + Rust 轻量 2-gram 预分词。
- **数据安全与开放格式**：底层始终为标准纯文本 `.md` 文件；同步冲突采用三方合并（`diffy`），同段落冲突严禁静默覆盖，必须生成冲突副本并提示用户。
