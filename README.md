<div align="center">

# Markia

**Lightweight, local-first pure Markdown notes & personal knowledge workspace.**  
*极轻、本地优先的纯 Markdown 桌面笔记与个人知识库*

**English** · [简体中文](./README.zh-CN.md)

[![Build & Release](https://github.com/silent-night-no-trace/markia/actions/workflows/release.yml/badge.svg)](https://github.com/silent-night-no-trace/markia/actions/workflows/release.yml)
[![Latest Release](https://img.shields.io/github/v/release/silent-night-no-trace/markia?label=Release)](https://github.com/silent-night-no-trace/markia/releases)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Rust](https://img.shields.io/badge/Rust-2021-DEA584?logo=rust&logoColor=black)](https://www.rust-lang.org)
[![Svelte 5](https://img.shields.io/badge/Svelte-5%20Runes-FF3E00?logo=svelte&logoColor=white)](https://svelte.dev)
[![Installer Size](https://img.shields.io/badge/Installer-3.3~4.5%20MiB-2ea44f)](#performance--architecture)
[![License](https://img.shields.io/badge/License-MIT%20%2B%20Non--Commercial-blue)](./LICENSE)

</div>

---

## Why Markia?

Modern Markdown note apps often force a tradeoff between **bloated Electron bundles (100+ MB)** and **barebones text editors lacking search, sync, or graph views**.  
**Markia** is built with **Tauri v2 + Rust + Svelte 5 + Tailwind CSS v4 + CodeMirror 6** to deliver both craftsmanship and speed:

* **Your files stay yours (Local-First)**: Open any local folder of plain `.md` files directly without touching your directory layout. SQLite WAL index caches and encrypted credentials live strictly in OS app directories — zero vault pollution, zero vendor lock-in.
* **Featherweight & instant**: Native installers are **3.3–4.5 MiB** (macOS `.dmg` ~3.9 MiB, Windows `.exe` ~3.3 MiB, Linux `.deb` ~4.5 MiB) with `< 0.5s` cold start. Heavy modules (Mermaid, MathML, Canvas 2D Graph, Quick Capture HUD) are strictly lazy-loaded via dynamic `import()`.
* **Mobile-ready pure-Rust core**: `markia-core`, `markia-sync`, and `markia-ai` have zero desktop-only API dependencies, ready for future iOS / Android reuse.

---

## Key Features

### 1. Typora-Grade Writing & Live Preview
* **CodeMirror 6 Live Preview**: Seamless inline rendering with instant Source Mode toggle (`⌘/`). Typing and cursor state stay isolated inside `EditorView` with 300–500 ms debounced writes for smooth editing even on long technical docs.
* **6 Built-in Themes × Light/Dark Modes**: Includes `GitHub`, `Newsprint`, `Gothic`, `Pixyll`, `Whitey`, and `Night` presets, plus full native desktop menus (`File / Edit / Paragraph / Format / View / Themes / Help`).
* **Rich Tables & Image Workflow**: Interactive GFM table editing; automatic sibling `./<note-name>.assets/` image archiving with auto-rewritten links on rename/move, plus Typora-compatible `<img style="zoom:50%;">` scaling controls.
* **One-Click Markdown Format Repair**: Fix broken headings, lists, tables, full-width bracket links, and pasted web HTML across the entire document or selected fragment.
* **Zero-Bloat Diagrams & Math**: Lazy-loaded pure-SVG **Mermaid** (`flowchart`, `sequenceDiagram`, `classDiagram`, `stateDiagram`, `pie`) and W3C **MathML Core** rendering for `$...$` and `$$...$$`.

### 2. Wikilinks, Hybrid Search & Knowledge Graph
* **Instant Autocomplete**: Type `[[` for note titles & `#Heading` anchors, or `#` for your Vault tag taxonomy.
* **Hybrid RRF Search**: Combines SQLite `FTS5` + lightweight Rust CJK 2-gram tokenization with quantized `Int8` vector search (zero-config local feature hashing or optional OpenAI-compatible embeddings) plus automatic related-note recommendations.
* **Canvas 2D Knowledge Graph (`⌘G`)**: Global and local (1-hop / 2-hop) ego graphs with drag/pan/zoom, filtering, phantom uncreated wikilink creation, and 0% idle CPU usage.

### 3. Multi-Cloud BYOS Sync & End-to-End Encryption (E2EE)
* **Bring Your Own Storage**: Pure-Rust clients for **WebDAV**, **S3 / Cloudflare R2 / Aliyun OSS / MinIO** (hand-rolled AWS SigV4, no `aws-sdk-s3`), and **GitHub API** (OAuth Device Flow + Git Blobs API for attachments > 1 MB, no `git`/`libgit2`).
* **Safe Merging & Zero Silent Overwrites**: `Argon2id` + `XChaCha20-Poly1305` E2EE and `diffy` 3-way paragraph merging; conflicting edits generate explicit conflict copies instead of silently losing data.

### 4. Quiet AI & Instant Capture
* **BYOK AI Organizer**: Works with any OpenAI-compatible API or local Ollama for automatic tag classification, keyword extraction, and semantic embeddings.
* **Floating Quick Capture HUD (`⌥⌘N`)**: Always-on-top instant capture window saving directly to `inbox/` or appending to `daily/YYYY-MM-DD.md`.
* **Local Web Clipper Bridge**: Loopback-only (`127.0.0.1`) token-authenticated HTTP bridge with a ready-to-load Manifest V3 browser extension ([`packages/web-clipper`](./packages/web-clipper)) and 1-click Bookmarklet.

---

## Download

Pre-built installers for **macOS (Apple Silicon / Intel)**, **Windows (x64)**, and **Linux (deb / rpm / AppImage)** are available on the [GitHub Releases](https://github.com/silent-night-no-trace/markia/releases) page.

---

## Performance & Architecture

| Metric | Measured |
| --- | --- |
| macOS Installer (`.dmg`, arm64 / x64) | **3.93 MiB** / **4.11 MiB** |
| Windows Installer (`.exe` / `.msi`, x64) | **3.29 MiB** / **4.22 MiB** |
| Linux Package (`.deb` / `.rpm`, x64) | **4.49 MiB** / **4.49 MiB** |
| Editor, Formatter, Mermaid, MathML & Autocomplete Tests | 15 / 15 passing |
| Svelte 5 Runes & TypeScript Strict Check | 0 errors, 0 warnings |
| Rust Workspace & Mobile-Ready Pure Core Tests | 28 / 28 passing |

### Monorepo Structure

```text
markia/
├── crates/
│   ├── markia-core/        # Pure Rust: Markdown/Frontmatter, FTS5 2-gram, Int8 hybrid vectors, graph
│   ├── markia-sync/        # Pure Rust: WebDAV / S3(SigV4) / GitHub API, XChaCha20 E2EE, 3-way merge
│   └── markia-ai/          # Pure Rust: BYOK OpenAI-compatible / Ollama embeddings & auto-tagging
├── packages/
│   ├── editor/             # @markia/editor: CodeMirror 6 Live Preview, formatter, lazy Mermaid/MathML
│   └── web-clipper/        # Manifest V3 browser extension (127.0.0.1 local bridge)
├── apps/
│   └── desktop/            # @markia/desktop: Tauri v2 shell + Svelte 5 + Tailwind CSS v4 UI
└── docs/                   # SQLite schema, Sync Manifest spec, and architecture handoff docs
```

---

## Development & Building

### Prerequisites
* **Node.js** `>= 22` (Node 24 recommended) & **pnpm** `>= 10`
* **Rust** `stable` toolchain + platform Tauri v2 prerequisites

### Commands

```bash
# Install dependencies
pnpm install

# Run desktop dev server with HMR
pnpm dev

# Run CodeMirror 6 editor unit tests
pnpm test:editor

# Run Svelte 5 & TypeScript strict diagnostics
pnpm check

# Run Rust workspace & pure mobile-ready core tests
cargo test --workspace
cargo test -p markia-core --no-default-features

# Build release bundle for the current platform
pnpm build
```

---

## License

Licensed under **MIT + Non-Commercial Additional Terms (MIT + NC)**. See [LICENSE](./LICENSE) for full details:

* **Permitted**: Free to use, study, modify, and redistribute for personal, academic, educational, or open-source non-commercial purposes (with copyright and license notice retained).
* **Restricted**: Any commercial use, paid distribution, resale, bundling into commercial products, or commercial SaaS/hosted offerings requires prior written authorization from the author.
* **Commercial Inquiries**: Open an issue on [GitHub](https://github.com/silent-night-no-trace/markia/issues) or email `131155210@qq.com`.
