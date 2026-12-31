# Markia 同步协议与三方合并状态机规范（Sync Manifest Spec）

> **版本**：v1.1  
> **适用模块**：`crates/markia-sync`、`crates/markia-core`  
> **设计原则**：BYOS 后端无关、纯 `.md` + `assets/` 附件同权、无 CRDT 负担、零静默数据丢失、提交成功后再落本地基线。

---

## 1. 远端存储目录布局

所有同步后端（WebDAV / GitHub API / S3 / Google Drive）均映射到同一套逻辑目录结构，支持**明文模式（默认）**与**端到端加密模式（E2EE）**两种存储视图：

### 1.1 明文模式（默认，便于网盘/GitHub 直接浏览）
```text
<remote_root>/
├── .markia/
│   ├── meta.json             # 仓库元信息（schema_version、vault_id、encryption=false）
│   └── manifest.json         # 全局文件清单（SyncManifest）
├── notes/
│   └── 2026-12-27.md         # 与本地相对路径完全一致的纯文本 Markdown
└── assets/
    └── img-9f8e7d.png        # 二进制附件
```

### 1.2 E2EE 加密模式（零知识隐私）
```text
<remote_root>/
├── .markia/
│   ├── meta.json             # 明文头：encryption=true + Argon2id 参数 + 密钥校验密文
│   └── manifest.enc          # XChaCha20-Poly1305 加密后的 SyncManifest
└── blobs/
    └── <sha256_prefix_2>/
        └── <blob_id>.enc     # 加密后的文件内容（逻辑路径仅存在于 manifest.enc 内）
```

---

## 2. `meta.json` 规范

用于新设备首次接入时校验协议版本与主密码（仅加密模式）：

```json
{
  "schema_version": 1,
  "vault_id": "01940c7a-6b3e-7f20-a11c-9e4d2f8b1024",
  "created_at": "2026-12-27T19:30:00Z",
  "encryption": {
    "enabled": false,
    "cipher": "xchacha20-poly1305",
    "kdf": "argon2id",
    "kdf_params": {
      "salt_b64": "",
      "mem_kib": 65536,
      "iterations": 3,
      "parallelism": 4
    },
    "key_check_b64": ""
  }
}
```

* `key_check_b64`：使用派生出的主密钥加密固定常量 `"markia-key-check-v1"` 的密文（含 24 字节随机 Nonce + 16 字节 Poly1305 Tag），新设备输入主密码后先解密校验，避免解错密文破坏清单。

---

## 3. `sync-manifest.json` 规范

```json
{
  "schema_version": 1,
  "vault_id": "01940c7a-6b3e-7f20-a11c-9e4d2f8b1024",
  "revision": 42,
  "updated_at": "2026-12-27T19:35:12Z",
  "last_writer_device": {
    "device_id": "dev-macbook-pro-01",
    "device_name": "MacBook-Pro"
  },
  "entries": {
    "notes/architecture.md": {
      "file_id": "01940c7b-1022-7a11-8c12-1a2b3c4d5e6f",
      "kind": "note",
      "content_hash": "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      "size": 4820,
      "mtime_ms": 1798428900000,
      "deleted": false,
      "deleted_at": null,
      "blob_ref": "notes/architecture.md",
      "encrypted_size": null
    },
    "notes/old-draft.md": {
      "file_id": "01940c7b-9988-7c00-9f33-abcdef123456",
      "kind": "note",
      "content_hash": "sha256:...",
      "size": 0,
      "mtime_ms": 1798420000000,
      "deleted": true,
      "deleted_at": "2026-12-27T18:00:00Z",
      "blob_ref": null,
      "encrypted_size": null
    }
  }
}
```

### 字段约束说明
* **路径规范**：`entries` 的 Key 统一使用 POSIX 风格相对路径（`/` 分隔、禁止前导 `/`、禁止 `..`、NFC 标准化 Unicode，避免 macOS NFD 与 Windows/Linux NFC 产生重复文件）。
* **变更判定**：严格以 `content_hash`（明文内容 SHA-256）为准，`mtime_ms` 仅用于展示与排序，**不可**作为变更唯一依据。
* **墓碑机制（Tombstone）**：删除文件不直接从 `entries` 移除，而是置 `deleted = true` 并记录 `deleted_at`，防止长时间离线的设备重新上线后把已删除笔记“复活”。墓碑保留 **30 天** 后由任意客户端在同步时自动清理（GC）。
* **重命名识别**：通过稳定的 `file_id` 关联，避免重命名文件时触发重复上传大附件。

---

## 4. E2EE 加密信封格式（单个加密对象）

所有 `.enc` 文件（包括 `manifest.enc` 与 `blobs/*.enc`）采用统一二进制信封：

```text
+------------------+------------------+------------------------+------------------+
| Magic (4 bytes)  | Version (1 byte) | Nonce (24 bytes)       | Ciphertext + Tag |
| "ONEC"           | 0x01             | XChaCha20 random nonce | (N + 16 bytes)   |
+------------------+------------------+------------------------+------------------+
```

* 加密前可对超过 1 KB 的纯文本（Markdown / Manifest）先做 `zstd` 压缩（Level 3），再加密，降低流量与远端存储占用。
* AAD（附加认证数据）绑定 `vault_id + blob_ref`，防止远端文件被恶意调包。

---

## 5. 三方合并与同步状态机（Three-Way Merge）

### 5.1 核心状态定义
同步周期启动后，针对每个逻辑路径 `P`，比较三个快照的 `content_hash`（不存在或 `deleted=true` 记为 `∅`）：
* **Base (`B`)**：本地 SQLite `sync_state` 记录的上次同步成功状态（含 `sync_base_blobs` 压缩正文）。
* **Local (`L`)**：当前工作区磁盘文件状态。
* **Remote (`R`)**：本次拉取的远端 `SyncManifest` 状态。

### 5.2 决策矩阵（全场景覆盖）

| 场景 | 状态关系 | 执行动作 | 同步后 Base 更新 |
|---|---|---|---|
| **1. 无变化** | `L == B && R == B` | 无操作（`NOOP`） | 保持不变 |
| **2. 仅本地修改/新增** | `L != B && R == B`（`L != ∅`） | 上传 `L` 至远端 | `Base = L` |
| **3. 仅本地删除** | `L == ∅ && B != ∅ && R == B` | 远端标为 Tombstone 并删远端 Blob | `Base = ∅` |
| **4. 仅远端修改/新增** | `L == B && R != B`（`R != ∅`） | 下载 `R` 原子写回本地磁盘 | `Base = R` |
| **5. 仅远端删除** | `L == B && B != ∅ && R == ∅` | 将本地文件移入本地回收站/删除 | `Base = ∅` |
| **6. 双端收敛一致** | `L != B && R != B && L == R` | 内容已一致，无需传输 | `Base = L` |
| **7. 双端并发修改（Markdown）** | `L != B && R != B && L != R` | 执行 `diffy::merge(B, L, R)`：<br>① 无冲突：合并结果写本地并上传<br>② 有同段落冲突：进入 **5.3 冲突处理协议** | ① `Base = Merged`<br>② 见 5.3 |
| **8. 双端并发修改（二进制附件）** | `L != B && R != B && L != R` | 无法文本合并，直接进入 **5.3 冲突处理协议** | 见 5.3 |
| **9. 修改 vs 删除冲突** | `(L != B && R == ∅)` 或 `(L == ∅ && R != B)` | **绝不静默丢弃修改**：保留存活修改版本并写回双端，写入冲突通知日志 | `Base = 存活版本` |

### 5.3 同段落冲突处理协议（零丢失不变量）
当 `diffy::merge` 返回冲突或二进制附件并发修改时：
1. **不打断当前写作**：本地原路径 `foo.md` 保持用户当前内容 `L` 不变。
2. **安全落盘远端副本**：将远端内容 `R` 写入同目录新文件：`foo (conflict-<RemoteDeviceName>-YYYYMMDD-HHmmss).md`（附件同理保留扩展名）。
3. **更新基线与未决冲突门控（防止静默覆盖远端）**：在本地 `sync_state` 中记录 `foo.md` 的 `Base = R`、`sync_status = 'conflict'`，并在 `sync_conflicts` 表插入未解决记录。**在冲突未解决前，同步协调器自动暂停自动推送 `foo.md` 与本地 `(conflict-...)` 副本**，驱动 UI 顶部冲突横幅提供「查看远端副本 / 保留本地 / 采用远端 / 保留两者」四项显式操作；用户处置（或手动删除冲突副本）后自动解除暂停。
4. **原子写入**：所有写回本地磁盘操作必须先写 `.tmp` 同目录临时文件再 `rename` 替换，防止崩溃导致半截文件。

### 5.4 并发控制与状态机流转
```text
IDLE
  │ (手动触发 / 定时 / 本地防抖变更)
  ▼
FETCH_REMOTE_MANIFEST  ──(网络失败)──▶ ERROR_RETRY (指数退避，本地离线队列保留)
  │ (记录 remote_etag / revision)
  ▼
COMPUTE_DIFF_PLAN      (逐文件比对 Base / Local / Remote，生成 Push/Pull/Merge 队列)
  │
  ▼
EXECUTE_TRANSFERS      (并发下载 Pull/Merge 载荷暂存内存，并发上传新增/变更内容寻址 Blob，限流并发 4)
  │
  ▼
COMMIT_MANIFEST        (revision + 1，首次创建带 If-None-Match: "*"，更新带 If-Match: remote_etag)
  │
  ├─(412 Precondition Failed / 远端已被其他设备更新)──▶ 本地磁盘与 SQLite 尚未变更，安全回退至 FETCH_REMOTE_MANIFEST (最多重试 3 次)
  ▼
CLEANUP_SUPERSEDED     (清单提交成功后，尽力异步清理被替换的旧 E2EE `.enc` 块与已退役墓碑块，跳过仍被其他路径引用的共享块)
  │
  ▼
APPLY_LOCAL_BATCH      (原子落盘暂存的本地变更，并在单事务内提交 SQLite sync_state 与 sync_base_blobs)
  │
  ▼
IDLE
```

* 若某后端（如部分弱实现 WebDAV）不返回 `ETag` 响应头，`COMMIT_MANIFEST` 在 `PUT` 前自动执行二次 `GET` 校验远端 `revision` 一致性，若发现并发推进同样触发 `PreconditionFailed` 安全重试。
