# Markia 项目交接与技术架构规范（Handoff Spec）

> **用途说明**：本文档汇总了 Markia（原暂定名 OpenNote）的产品定位、同步架构、最终技术选型与 MVP 边界，供后续协议定义、Schema 设计与编码实现直接作为上下文输入。

---

## 1. 项目概况与硬约束

* **开发模式**：个人独立开发（零/极低后端运维成本、无服务器流量账单、无云端数据合规风险）。
* **目标平台**：
  * **第一阶段（当前主攻）**：桌面端（主力打磨 macOS / Windows，CI 同步产出 Linux AppImage / `.deb`）。
  * **移动端策略**：第一阶段主动砍掉 iOS / Android 以缩短 MVP 交付周期，视桌面端上线反馈后再决定是否重启；Rust 核心层保持与桌面 API 解耦以保留 100% 复用能力。
* **核心非功能约束**：
  * **包体积小**：桌面端目标 8–15 MB。
  * **高性能低占用**：冷启动小于 0.5s，桌面端常驻内存控制在 40–80 MB，支持十万字长文档与万级笔记毫秒级检索。
* **品牌定名**：项目正式定名为 **Markia**（仓库名 `markia`，Bundle ID `dev.markia.desktop`），彻底规避原暂定名 OpenNote 在开源社区与 App Store 的重名冲突。

---

## 2. 产品定位与核心痛点切入

### 解决的五大市场痛点
1. **只记不理与检索失效**：前置分类打断心流，关键词搜索无法找回遗忘标题的碎片知识。
2. **速度、离线与同步的“不可能三角”**：云端工具慢且弱网不可用，本地工具多端同步贵或易冲突。
3. **功能膨胀**：过度堆砌数据库/插件导致配置成本反噬写作本身。
4. **AI 浮于表面且缺乏隐私**：外挂聊天框无法后台自动整理，且存在订阅费高与数据上传隐私顾虑。
5. **数据锁死**：专有格式导出错乱、商业平台涨价或限额引发迁移焦虑。

### 差异化定位（三开放原则）
* **Open Format（开放格式）**：Local-First，底层为标准纯文本 `.md` 文件 + 本地附件目录 + 本地 SQLite 索引。
* **Open Sync（开放同步）**：BYOS（Bring Your Own Storage），不强绑定官方云。
* **Open AI（开放模型）**：支持 BYOK（OpenAI 兼容接口）与本地模型（Ollama），定位为“后台隐形整理员 + 语义检索/关联推荐”。
* **种子用户**：开发者、产品经理、科研/高校学生、独立创作者（重度 Markdown、在意数据主权、嫌 Notion 慢且嫌 Obsidian 折腾成本高）。

---

## 3. 同步方案（BYOS 架构）

### 3.1 统一抽象接口
所有同步后端均在 Rust 层通过统一适配器隔离，上层共用增量比对、重试队列、冲突合并与可选端到端加密（`XChaCha20-Poly1305` + `Argon2id`）：

```typescript
interface SyncProvider {
  getManifest(): Promise<SyncManifest | null>; // 读取远端元数据清单（路径、哈希、版本/时间戳）
  putManifest(manifest: SyncManifest): Promise<void>;
  downloadFile(path: string): Promise<Uint8Array>;
  uploadFile(path: string, data: Uint8Array): Promise<string>; // 返回 ETag / SHA
  deleteFile(path: string): Promise<void>;
}
```

### 3.2 冲突解决策略（MVP 约束）
* **明确否决 CRDT 作为 MVP 方案**：个人笔记 99% 为单人多端切换，引入 CRDT 复杂度过高且破坏纯 Markdown 简洁性。
* **采用方案**：本地保留上次同步成功的基准快照（Base） + **三方合并（Three-Way Merge）**自动合并不同段落修改；同段落冲突绝不静默覆盖，生成 `笔记名 (conflict-设备名-日期).md` 并在 UI 提示人工择留。

### 3.3 存储后端优先级与避坑决策
| 后端 | 优先级 | 关键实现策略与约束 |
|---|---|---|
| **本地文件夹** | P0 | 桌面端直读任意目录，天然兼容系统级同步盘（iCloud/OneDrive/网盘同步客户端）。 |
| **WebDAV** | P0 | 协议极简，首批落地用于验证核心同步状态机；通吃坚果云、NAS、Nextcloud 及 AList/OpenList。 |
| **GitHub 私有仓库** | P1 | **禁止**打包原生 `git` 或使用 `isomorphic-git`；直接走 **GitHub Git Data REST/GraphQL API + OAuth Device Flow**，对比 Tree/Blob SHA 增量提交；大附件建议支持分流至 S3/图床。后续可顺带兼容 Gitea/GitLab。 |
| **S3 兼容存储** | P1 | 通吃 Cloudflare R2（10GB 免费）、阿里云 OSS、腾讯云 COS、MinIO；不限速、无内容审查。采用轻量 `reqsign` / `aws-sigv4` + `reqwest`，**禁用**重型 `aws-sdk-s3`。 |
| **Google Drive** | P2 | 出海必备；**严格仅申请 `auth/drive.file` 权限**（严禁申请全盘 `auth/drive` 以规避昂贵的年度 CASA 安全审计）。 |
| **国内消费级网盘直连** | **明确否决** | **不直连**百度网盘 / 阿里云盘 / 移动云盘私有 OpenAPI（维护三套私有协议成本极高、高频小文件易撞 QPS 风控、第三方权益包限速与内容审查风险）。有需求者通过桌面同步盘或 WebDAV（AList）间接接入。 |

---

## 4. 最终技术选型与架构约束（已拍板）

### 4.1 选型结论与淘汰项
* **桌面端容器框架**：**Tauri v2（Rust 内核 + 系统 WebView）**。
  * *淘汰项*：Electron（包体积大、吃内存）；纯 Rust GUI（GPUI / Slint / Iced 等缺少成熟富文本 Markdown 排版与中文 IME 生态，独立开发不可控）；Flutter / KMP（同上）。
  * *演进退路*：业务、存储、同步、索引全在纯 Rust Crates，不依赖桌面专属 API；编辑器独立封装为 Web 包，未来重启移动端时核心资产 100% 复用。
* **前端 UI 技术栈（方案 A）**：**Svelte 5（强制 Runes）+ Vite + Tailwind CSS v4 + `shadcn-svelte`（`bits-ui`）**。
  * *配套组件*：`paneforge`（多栏分屏拖拽）、`@tanstack/svelte-virtual`（万级文件树/搜索结果虚拟滚动）、`lucide-svelte`（图标）；动效优先 CSS Transition 与 Svelte 原生 `transition:` / `animate:`。
  * *AI 协作约束*：仓库根目录配置 `AGENTS.md`，强制使用 Svelte 5 Runes（`$state` / `$derived` / `$effect` / `$props`），禁止混写 Svelte 4 语法。
  * *淘汰项*：Preact（`preact/compat` 与现代无头组件库存在兼容暗坑）；SolidJS（桌面端生态与 AI 代码容错率偏低）。
* **编辑器内核**：**CodeMirror 6（Live Preview 实时预览模式）**。
  * *淘汰项*：ProseMirror / TipTap（AST 序列化易导致 Markdown 漂移、放大三方合并冲突、长文档默认全量 DOM）。
  * *性能铁律*：编辑状态留在 `EditorView` 内部，不随每次按键写入 Svelte 全局状态；KaTeX / Mermaid / 双链 Canvas 图谱按需动态 `import()` 懒加载。
* **Markdown 解析与本地存储检索（Rust）**：
  * **Markdown 解析**：`pulldown-cmark`（流式零拷贝解析标题大纲、双链 `[[...]]`、标签 `#tag` 与语义分块）+ 轻量 YAML Frontmatter 解析。
  * **SQLite 与文件监听**：`rusqlite` 存元数据、双链图谱、同步基线与全文索引；`notify` + `notify-debouncer-mini`（300–500 ms 防抖 + 自写入哈希忽略队列防止索引死循环）。
  * **中文全文检索**：**SQLite `FTS5 (unicode61)` + Rust 侧轻量中英混合 2-gram 预分词**（避开 `trigram` 无法搜 1–2 字中文以及 `jieba-rs` 词典占用 4–5 MB 体积的陷阱，同时不引入 `tantivy`）。
  * **本地向量检索**：抽象统一 `VectorStore` Trait；V1/V2 直接在 SQLite 存储 `int8`/`f16` 量化向量 BLOB + Rust SIMD 内存扫描，避免早期引入 `sqlite-vec` C 扩展编译负担，超大规模库时再平滑切换。
* **同步与加密（Rust）**：
  * `tokio` + `reqwest`（锁定 `rustls-tls` + `webpki-roots`，禁用 `native-tls`/OpenSSL）
  * 轻量自封装 WebDAV 与 S3（`reqsign` / `aws-sigv4`），不引入 `aws-sdk-s3`
  * E2EE：`chacha20poly1305`（XChaCha20-Poly1305）+ `argon2`（Argon2id）
  * 三方合并：`diffy`（内置 3-way merge 算法）
* **包体积编译兜底**：Cargo Release 开启 `opt-level = "z"`、`lto = true`、`codegen-units = 1`、`strip = true`。

### 4.2 桌面端三端交付策略
* **macOS + Windows（P0 主力打磨）**：重点保证原生质感（快捷键 `Cmd`/`Ctrl` 映射、标题栏/毛玻璃、路径分隔符与系统托盘/全局速记），通过 GitHub Actions `tauri-action` 自动构建双端包。
* **Linux（P1 顺带产出）**：CI 同步产出 AppImage 与 `.deb`，保障核心功能可用，不为 WebKitGTK 边缘视觉差异过度投入。

### 4.3 推荐 Monorepo 目录结构
```text
markia/
├── AGENTS.md               # AI 协作与 Svelte 5 Runes / Rust 体积硬约束
├── crates/
│   ├── markia-core/        # 纯 Rust：pulldown-cmark 解析、双链图谱、SQLite+FTS5 2-gram 检索、diffy 三方合并
│   ├── markia-sync/        # 纯 Rust：SyncProvider 抽象（WebDAV / GitHub API / S3 / GDrive）+ XChaCha20 E2EE
│   └── markia-ai/          # 纯 Rust：BYOK 模型路由（OpenAI 兼容 / Ollama）与本地量化向量检索
├── packages/
│   └── editor/             # 独立封装的 CodeMirror 6 Live Preview 编辑器模块
├── apps/
│   └── desktop/            # Tauri v2 桌面端主工程（macOS / Windows / Linux）
│       ├── src/            # Svelte 5 + Tailwind CSS v4 + shadcn-svelte 前端 UI
│       └── src-tauri/      # Tauri 壳、Command 桥接、桌面原生能力（菜单/托盘/全局快捷键）
└── docs/                   # 同步协议规范、Manifest Schema、数据库设计文档
```

---

## 5. 版本迭代路线（MVP 边界）

* **V1.0（桌面端 MVP 核心闭环）**：macOS / Windows / Linux 桌面端发布；本地 `.md` 文件夹直读 + CodeMirror 6 实时预览编辑 + Daily Note / 全局速记 + 双链与中文毫秒级全文检索 + **WebDAV 同步** + 基础 BYOK 摘要/检索。*（暂缓：移动端、多维表格、画布、实时协作、插件商店）*
* **V2.0（同步扩展与 AI 深化）**：**GitHub API / S3(R2) 同步** + 浏览器剪藏插件 + 双链关系图谱（Canvas 2D）+ AI 后台自动打标、语义向量检索与历史关联推荐。
* **V3.0（开放生态、出海与按需移动端）**：**Google Drive (`drive.file`)** + MCP 协议接入（作为外部 AI 的本地知识库）+ 静态页面发布 + 插件/主题 API；视用户反馈启动 Tauri Mobile（iOS / Android）扩展。

---

## 6. 下一步待推进事项

1. **核心协议与 Schema 设计**：编写 `docs/sync-manifest.md`（同步清单规范）、SQLite 表结构（文档/双链/标签/FTS5/向量/同步基线）及三方合并状态机。
2. **工程脚手架搭建**：初始化上述 Monorepo、配置 Svelte 5 + Tailwind v4 + `shadcn-svelte` + CodeMirror 6，跑通 Tauri v2 桌面构建与 `markia-core` 单元测试。
