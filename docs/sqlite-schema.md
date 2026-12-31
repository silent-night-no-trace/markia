# Markia SQLite Schema 与检索/关键词架构规范

> **版本**：v1.1  
> **适用模块**：`crates/markia-core`、`crates/markia-ai`、`crates/markia-sync`  
> **存储隔离架构**：
> - **用户笔记目录（Vault）**：保持 100% 纯净 `.md` 与 `assets/` 附件，兼容 iCloud / OneDrive / Dropbox / Git。
> - **SQLite WAL 检索缓存**：默认隔离于系统缓存目录 `<app_cache_dir>/vault-indexes/<fingerprint>.db`（通过 `DatabasePool` 提供 1 串行写连接 + 4 并发只读连接，损坏可由 `.md` 全量重建）。
> - **应用配置与密钥**：隔离于 `<app_data_dir>/config.json` 与 `XChaCha20-Poly1305` 加密的 `<app_data_dir>/secrets.enc`（`markia_sync::AppConfigStore` + `MasterKeyProvider`）。

---

## 1. 运行时 Pragma 配置

打开连接后立即执行，确保桌面端低内存（40–80 MB 目标）与万级笔记毫秒级读写：

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -16000;      -- 约 16 MB 页缓存
PRAGMA busy_timeout = 5000;
```

---

## 2. 完整 DDL 表结构设计

### 2.1 文档主表、大纲、双链与标签

```sql
-- 1. 文档主表
CREATE TABLE documents (
    id               TEXT PRIMARY KEY,                 -- UUID v7（稳定逻辑 ID，重命名不变）
    path             TEXT NOT NULL UNIQUE,             -- POSIX 相对路径，如 notes/arch.md
    title            TEXT NOT NULL,                    -- 优先 Frontmatter title -> H1 -> 文件名
    content_hash     TEXT NOT NULL,                    -- SHA-256，用于判断文件是否需要重新解析
    size_bytes       INTEGER NOT NULL DEFAULT 0,
    disk_mtime_ms    INTEGER NOT NULL DEFAULT 0,       -- 磁盘 mtime，支撑 O(1) 零读取增量扫描与重命名识别
    word_count       INTEGER NOT NULL DEFAULT 0,
    frontmatter_json TEXT,                             -- 解析后的 YAML Frontmatter JSON
    excerpt          TEXT,                             -- 前 200 字纯文本摘要，用于搜索列表预览
    created_at_ms    INTEGER NOT NULL,
    updated_at_ms    INTEGER NOT NULL,
    indexed_at_ms    INTEGER NOT NULL,
    is_deleted       INTEGER NOT NULL DEFAULT 0        -- 0=正常，1=软删/待清理
);

CREATE INDEX idx_documents_updated ON documents(updated_at_ms DESC) WHERE is_deleted = 0;
CREATE INDEX idx_documents_path ON documents(path);

-- 2. 标题大纲表（支持侧边栏大纲与 [[笔记#标题]] 锚点跳转）
CREATE TABLE headings (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    doc_id      TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    level       INTEGER NOT NULL CHECK (level BETWEEN 1 AND 6),
    text        TEXT NOT NULL,
    slug        TEXT NOT NULL,
    line_number INTEGER NOT NULL,
    byte_offset INTEGER NOT NULL
);

CREATE INDEX idx_headings_doc ON headings(doc_id, line_number);

-- 3. 双链关系表（支持反向链接与关系图谱，预计算小写归一化索引避免全表扫描）
CREATE TABLE links (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    source_doc_id    TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    target_raw       TEXT NOT NULL,                     -- 原始链接文本，如 "架构设计" 或 "notes/arch.md"
    target_norm      TEXT NOT NULL DEFAULT '',          -- 去扩展名小写归一化路径/标题
    target_stem_norm TEXT NOT NULL DEFAULT '',          -- 小写文件名词干
    target_doc_id    TEXT REFERENCES documents(id) ON DELETE SET NULL, -- 未解析/未创建笔记时为 NULL
    link_type        TEXT NOT NULL CHECK (link_type IN ('wikilink', 'markdown', 'embed')),
    anchor           TEXT,                              -- 可选标题锚点，如 #同步方案
    context_snippet  TEXT                               -- 所在行上下文，用于反向链接预览
);

CREATE INDEX idx_links_source ON links(source_doc_id);
CREATE INDEX idx_links_target ON links(target_doc_id);
CREATE INDEX idx_links_target_raw ON links(target_raw);
CREATE INDEX idx_links_target_norm ON links(target_norm);
CREATE INDEX idx_links_target_stem_norm ON links(target_stem_norm);

-- 4. 标签表（支持层级标签，如 tech/rust）
CREATE TABLE tags (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);

CREATE TABLE document_tags (
    doc_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    source TEXT NOT NULL DEFAULT 'inline' CHECK (source IN ('frontmatter', 'inline')),
    PRIMARY KEY (doc_id, tag_id)
);

CREATE INDEX idx_document_tags_tag ON document_tags(tag_id);
```

### 2.2 关键词表（支持多来源分级与开关控制）

```sql
-- 5. 文档关键词表（独立于原始 .md，默认不回写文件）
CREATE TABLE document_keywords (
    doc_id             TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    keyword            TEXT NOT NULL,                  -- 展示用原始词，如 "Local-First"、"三方合并"
    normalized_keyword TEXT NOT NULL,                  -- 归一化小写词，用于去重与匹配
    weight             REAL NOT NULL DEFAULT 1.0,      -- 权重（manual=3.0, ai=2.0, local_auto=0.5~1.5）
    source             TEXT NOT NULL CHECK (source IN ('manual', 'local_auto', 'ai')),
    updated_at_ms      INTEGER NOT NULL,
    PRIMARY KEY (doc_id, normalized_keyword, source)
);

CREATE INDEX idx_keywords_norm ON document_keywords(normalized_keyword);
CREATE INDEX idx_keywords_doc_weight ON document_keywords(doc_id, weight DESC);
```

### 2.3 FTS5 中文 2-gram 全文检索虚拟表

```sql
-- 6. FTS5 全文检索表（由 Rust 写入 2-gram 预分词文本，支持加权排序）
CREATE VIRTUAL TABLE documents_fts USING fts5(
    doc_id UNINDEXED,
    title_tokens,                                      -- 权重最高 (10.0)
    keywords_tokens,                                   -- 次高 (6.0)：汇聚 manual / local_auto / ai 关键词
    tags_tokens,                                       -- 中等 (4.0)
    body_tokens,                                       -- 基础 (1.0)：正文去 Markdown 标记后的预分词文本
    tokenize = 'unicode61 remove_diacritics 2'
);
```

**中文 2-gram 预分词与检索规则**：
* 写入 `documents_fts` 前，Rust 对文本执行轻量预分词（零外部词典）：
  * 连续英文/数字/下划线保留完整词元（如 `CodeMirror6`、`rustls`），连字符词（如 `Local-First`）按统一边界切分，支持 FTS5 前缀匹配 `rust*`。
  * 连续汉字拆分为重叠 2-gram，同时为 3 字及以上中文短语附加去重单字回退词元（如 `三方合并` → `三方 方合 合并 三 方 合 并`，`树` → `树`），确保单字与多字检索 100% 召回。
* 检索时对用户查询词执行相同切分，使用 `bm25` 列加权排序：

```sql
SELECT
    d.id,
    d.path,
    d.title,
    d.excerpt,
    bm25(documents_fts, 0.0, 10.0, 6.0, 4.0, 1.0) AS rank_score
FROM documents_fts
JOIN documents d ON d.id = documents_fts.doc_id
WHERE documents_fts MATCH ?1
  AND d.is_deleted = 0
ORDER BY rank_score ASC
LIMIT 50;
```

### 2.4 AI 语义分块与本地量化向量表

```sql
-- 7. 文档语义分块与量化向量（纯 Rust SIMD 内存点积扫描，无需 sqlite-vec C 扩展）
CREATE TABLE document_chunks (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    doc_id       TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    chunk_index  INTEGER NOT NULL,
    heading_path TEXT,                                 -- 如 "技术选型 > 编辑器内核"
    content      TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    UNIQUE (doc_id, chunk_index)
);

CREATE TABLE chunk_embeddings (
    chunk_id      INTEGER PRIMARY KEY REFERENCES document_chunks(id) ON DELETE CASCADE,
    model_id      TEXT NOT NULL,                       -- 如 "text-embedding-3-small" / "nomic-embed-text"
    dim           INTEGER NOT NULL,
    quantization  TEXT NOT NULL CHECK (quantization IN ('int8', 'f16')),
    scale         REAL NOT NULL DEFAULT 1.0,           -- int8 量化缩放因子
    vector_blob   BLOB NOT NULL,                       -- 紧凑字节序列（768 维 int8 仅 768 字节）
    updated_at_ms INTEGER NOT NULL
);

CREATE INDEX idx_chunks_doc ON document_chunks(doc_id);
```

### 2.5 同步基线、冲突记录与本地设置表

```sql
-- 8. 同步基线状态表（支撑三方合并）
CREATE TABLE sync_state (
    path            TEXT PRIMARY KEY,
    file_id         TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('note', 'attachment')),
    base_hash       TEXT,                              -- 上次同步成功的明文 SHA-256（已删为 NULL）
    base_deleted    INTEGER NOT NULL DEFAULT 0,
    remote_etag     TEXT,
    remote_revision INTEGER NOT NULL DEFAULT 0,
    sync_status     TEXT NOT NULL DEFAULT 'synced'
                    CHECK (sync_status IN ('synced', 'dirty', 'conflict')),
    last_synced_ms  INTEGER NOT NULL
);

-- 9. 三方合并基准快照内容表（仅存 Markdown 文本的 zstd 压缩快照，不存大附件）
CREATE TABLE sync_base_blobs (
    path              TEXT PRIMARY KEY REFERENCES sync_state(path) ON DELETE CASCADE,
    content_hash      TEXT NOT NULL,
    content_zstd      BLOB NOT NULL,
    updated_at_ms     INTEGER NOT NULL
);

-- 10. 同步冲突追踪表（驱动 UI 顶部冲突横幅）
CREATE TABLE sync_conflicts (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    original_path      TEXT NOT NULL,
    conflict_copy_path TEXT NOT NULL UNIQUE,
    remote_device_name TEXT NOT NULL,
    detected_at_ms     INTEGER NOT NULL,
    resolved           INTEGER NOT NULL DEFAULT 0
);

-- 11. 应用本地索引开关缓存表
CREATE TABLE app_settings (
    key           TEXT PRIMARY KEY,
    value_json    TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

-- 12. 二进制附件增量哈希缓存表（避免每次同步重复读取未变更的大图片/PDF）
CREATE TABLE attachment_cache (
    path          TEXT PRIMARY KEY,
    size_bytes    INTEGER NOT NULL DEFAULT 0,
    disk_mtime_ms INTEGER NOT NULL DEFAULT 0,
    content_hash  TEXT NOT NULL
);
```

---

## 3. 文档关键词提取策略与配置开关

为兼顾**开箱即用零配置**、**纯文本不污染**与**可选 AI 语义增强**，关键词提取采用**两层架构 + 三个显式配置项**：

### 3.1 配置开关与默认值（存于 `app_settings`）

| 配置键 | 默认值 | 说明 |
|---|---|---|
| `search.local_keyword_extract` | **`true`** | **默认开启**。纯本地 Rust 启发式 + TF-IDF 统计提取，零配置、零网络、零外部词典体积。 |
| `ai.auto_keyword_extract` | **`false`** | **默认关闭**。仅在用户配置 BYOK / Ollama 后可手动开启，后台异步补齐同义/抽象语义关键词。 |
| `ai.write_keywords_to_frontmatter` | **`false`** | **默认关闭**。关键词默认只写 SQLite `document_keywords` 表，绝不擅自修改 `.md` 文件，避免产生多余同步 Diff。 |

### 3.2 不配置时的默认本地提取管线（`source = 'manual'` & `'local_auto'`）
在 `markia-core` 解析单篇 Markdown 时同步完成（单篇耗时 `< 2 ms`）：
1. **显式高权重提取（`source = 'manual'`，`weight = 3.0`）**：
   * Frontmatter 中的 `keywords`、`aliases`、`tags`
   * 正文 `#tag` 与双链目标 `[[标题]]`
2. **结构化候选提取（`source = 'local_auto'`，`weight = 1.0–1.5`）**：
   * 提取 `H1–H3` 标题核心短语、正文加粗短语（`**...**`）与行内代码标识符（`` `...` ``）。
3. **轻量统计筛选（TF-IDF 近似）**：
   * 过滤内置超轻量中英停用词表（约 300 词，< 5 KB），结合全库文档频率（DF）剔除全库高频通用词，取 Top 8–10 写入 `document_keywords`，并同步刷新 `documents_fts.keywords_tokens`。

### 3.3 开启 AI 增强后的异步补齐（`source = 'ai'`，`weight = 2.0`）
* 仅对字数大于阈值（如 > 200 字）且 `content_hash` 变更的笔记入后台低优先级队列。
* 调用 BYOK / Ollama 生成 3–8 个语义概括词（弥补原文未直接出现的同义概念，如正文写“断网可编辑”补出 `离线优先`、`Local-First`）。
* 写入 `document_keywords` 时按 `(doc_id, source = 'ai')` 独立覆盖，不破坏 `manual` 与 `local_auto` 记录，并即时刷新对应行的 `documents_fts.keywords_tokens`。
