<div align="center">

# Markia

**极轻、本地优先的纯 Markdown 桌面笔记与个人知识库**  
*Lightweight, local-first pure Markdown notes & personal knowledge workspace.*

[English](./README.md) · **简体中文**

[![Build & Release](https://github.com/silent-night-no-trace/markia/actions/workflows/release.yml/badge.svg)](https://github.com/silent-night-no-trace/markia/actions/workflows/release.yml)
[![Latest Release](https://img.shields.io/github/v/release/silent-night-no-trace/markia?label=Release)](https://github.com/silent-night-no-trace/markia/releases)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Rust](https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=black)](https://www.rust-lang.org)
[![Svelte 5](https://img.shields.io/badge/Svelte-5%20Runes-FF3E00?logo=svelte&logoColor=white)](https://svelte.dev)
[![Installer Size](https://img.shields.io/badge/安装包体积-3.3~4.5%20MiB-2ea44f)](#性能与架构指标)
[![License](https://img.shields.io/badge/License-MIT%20%2B%20Non--Commercial-blue)](./LICENSE)

</div>

---

## 为什么做 Markia？

现代 Markdown 笔记工具常常在「**臃肿重型**（百兆级 Electron）」与「**功能单薄**（缺乏检索/同步/图谱）」之间两难。  
**Markia** 基于 **Tauri v2 + Rust + Svelte 5 + Tailwind CSS v4 + CodeMirror 6** 构建，力求同时做到：

* **数据永远属于你（Local-First）**：直接打开本地任意纯文本 `.md` 文件夹，不侵入、不改写目录结构；SQLite WAL 索引缓存与加密凭据完全隔离在系统应用目录，零供应商锁定。
* **极致轻快**：全平台安装包仅 **3.3–4.5 MiB**（macOS `.dmg` ~3.9 MiB、Windows `.exe` ~3.3 MiB、Linux `.deb` ~4.5 MiB），冷启动 `< 0.5s`；Mermaid、LaTeX MathML、Canvas 2D 知识图谱与悬浮速记全部按需动态懒加载。
* **移动端 100% 复用的纯 Rust 内核**：`markia-core`、`markia-sync`、`markia-ai` 零桌面 API 耦合，为后续扩展 iOS / Android 保留完整底座。

---

## 核心特性

### 1. Typora 级沉浸写作与排版
* **CodeMirror 6 Live Preview**：所见即所得实时渲染 + 一键源码模式切换（`⌘/`），按键状态留在编辑器内部、300–500ms 防抖落盘，万字文档丝滑不卡顿。
* **6 套经典主题 × 日夜双模式**：内置 `GitHub`、`Newsprint`、`Gothic`、`Pixyll`、`Whitey`、`Night` 主题与系统原生菜单栏（文件 / 编辑 / 段落 / 格式 / 显示 / 主题 / 帮助）。
* **表格与图片工作流**：可视化 GFM 表格实时编辑；图片支持同级 `./<笔记名>.assets/` 自动归档、移动/重命名自动更新引用、以及 Typora 兼容的 `<img style="zoom:50%;">` 缩放工具条。
* **Markdown 一键格式修复**：支持全篇或选中片段智能修复标题、列表、表格、中文标点链接及粘贴的网页 HTML。
* **零重型依赖的图表与公式**：内置按需懒加载的纯 SVG **Mermaid**（`flowchart` / `sequenceDiagram` / `classDiagram` / `stateDiagram` / `pie`）与 W3C **MathML Core** 数学公式渲染。

### 2. 双向链接、混合检索与知识图谱
* **即时补全**：输入 `[[` 联想笔记与 `#标题` 锚点，输入 `#` 联想 Vault 标签体系。
* **混合语义检索（RRF）**：SQLite `FTS5` + Rust 轻量中文 2-gram 分词 + Int8 量化向量（零配置本地特征哈希 / 可选 OpenAI 兼容 Embedding），毫秒级全文与语义召回，侧边栏自动推荐相关笔记。
* **Canvas 2D 知识图谱（`⌘G`）**：支持全局图谱与当前文档 1-hop / 2-hop 局部图谱、拖拽缩放、筛选与未创建双链虚节点一键新建，静止时 0% CPU 占用。

### 3. 多云 BYOS 同步与端到端加密（E2EE）
* **自带存储（Bring Your Own Storage）**：纯 Rust 实现 **WebDAV**、**S3 / Cloudflare R2 / 阿里云 OSS / MinIO**（手写 AWS SigV4，零 `aws-sdk-s3`）、**GitHub API**（支持 OAuth Device Flow 与大附件 Blob API，零 `git`/`libgit2`）。
* **安全与防丢**：`Argon2id` + `XChaCha20-Poly1305` 端到端加密；`diffy` 三方自动合并，同段落冲突绝不静默覆盖，自动生成冲突副本并高亮提示。

### 4. 静默 AI 与随手采集
* **BYOK AI 助手**：支持任意 OpenAI 兼容接口或本地 Ollama，提供自动标签归类、关键词提取与语义向量索引。
* **全局悬浮速记 HUD（`⌥⌘N`）**：随时唤起极简速记窗口，一键落盘至 `inbox/` 或追加到当日日记 `daily/YYYY-MM-DD.md`。
* **本地 Web Clipper 桥接**：仅监听 `127.0.0.1` 的 Token 鉴权本地 HTTP 桥接，附带 Manifest V3 浏览器扩展（[`packages/web-clipper`](./packages/web-clipper)）与一键 Bookmarklet 书签脚本。

---

## 下载安装

前往 [GitHub Releases](https://github.com/silent-night-no-trace/markia/releases) 直接下载对应平台安装包，支持 **macOS（Apple Silicon / Intel）**、**Windows（x64）** 与 **Linux（deb / rpm / AppImage）**。

---

## 性能与架构指标

| 指标 | 当前实测 |
| --- | --- |
| macOS 安装包（`.dmg`，arm64 / x64） | **3.93 MiB** / **4.11 MiB** |
| Windows 安装包（`.exe` / `.msi`，x64） | **3.29 MiB** / **4.22 MiB** |
| Linux 安装包（`.deb` / `.rpm`，x64） | **4.49 MiB** / **4.49 MiB** |
| 编辑器 & 格式化/Mermaid/Math/补全单测 | 15 / 15 通过 |
| Svelte 5 Runes + TypeScript 严格检查 | 0 errors, 0 warnings |
| Rust Workspace 全量测试（含无桌面特性纯核测试） | 28 / 28 通过 |

### Monorepo 结构

```text
markia/
├── crates/
│   ├── markia-core/        # 纯 Rust：Markdown/Frontmatter 解析、FTS5 2-gram、Int8 向量混合检索、双链图谱
│   ├── markia-sync/        # 纯 Rust：WebDAV / S3(SigV4) / GitHub API、XChaCha20 E2EE、三方合并、加密配置存储
│   └── markia-ai/          # 纯 Rust：BYOK OpenAI 兼容 / Ollama 客户端、Embedding 与自动标签归类
├── packages/
│   ├── editor/             # @markia/editor：CodeMirror 6 Live Preview、格式化、懒加载 Mermaid/MathML、补全
│   └── web-clipper/        # Manifest V3 浏览器网页剪藏扩展（127.0.0.1 本地直连）
├── apps/
│   └── desktop/            # @markia/desktop：Tauri v2 桌面端壳 + Svelte 5 + Tailwind v4 UI
└── docs/                   # SQLite Schema、Sync Manifest 协议规范与架构文档
```

---

## 本地开发与构建

### 环境要求
* **Node.js** `>= 22`（推荐 `24`，用于运行内置 TS 测试）与 **pnpm** `>= 10`
* **Rust** `stable` 工具链（含对应平台的 Tauri v2 系统依赖）

### 常用命令

```bash
# 安装前端依赖
pnpm install

# 启动桌面端热重载开发模式
pnpm dev

# 运行 CodeMirror 6 编辑器单元测试
pnpm test:editor

# 运行 Svelte 5 & TypeScript 严格检查
pnpm check

# 运行 Rust 全量测试与纯核（移动可复用）测试
cargo test --workspace
cargo test -p markia-core --no-default-features

# 打包当前平台桌面端 Release 安装包
pnpm build
```

---

## 开源协议（License）

本项目采用 **MIT + 非商业使用附加条款（MIT + Non-Commercial）**，完整协议请见 [LICENSE](./LICENSE)：

* **允许**：个人自用、学习研究、修改源码及非商业性质的开源再分发（须保留版权声明与本协议）。
* **限制**：未经作者书面授权，**禁止任何形式的商业使用、商业分发、套壳售卖或商业化托管服务**。
* **商业授权咨询**：请通过 [GitHub Issues](https://github.com/silent-night-no-trace/markia/issues) 或邮件 `131155210@qq.com` 联系作者。
