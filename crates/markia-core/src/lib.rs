pub mod db;
pub mod error;
pub mod frontmatter;
pub mod keywords;
pub mod markdown;
pub mod models;
pub mod storage;
pub mod tokenizer;
pub mod vault;
pub mod vector;

pub use db::{Database, DatabasePool};
pub use error::{CoreError, Result};
pub use frontmatter::{upsert_frontmatter_keywords, upsert_frontmatter_tags};
pub use markdown::{sha256_bytes_hex, sha256_hex};
pub use models::{
    BacklinkItem, DocumentMeta, DocumentSummary, ExtractedKeyword, ExtractedLink, GraphEdge,
    GraphNode, Heading, KeywordSource, KnowledgeGraphData, LinkType, ParsedDocument,
    PendingEmbeddingChunk, RelatedNoteItem, SearchResult, SyncConflictRecord, SyncStateRecord,
    TagSummary,
};
pub use storage::{is_markdown_path, normalize_rel_path, PosixStorage, StorageFileEntry, VaultStorage};
pub use vault::{LocalFileMeta, ScanStats, Vault};
pub use vector::{
    chunk_markdown_sections, compute_local_chunk_vector, compute_local_query_vector,
    QuantizedInt8Vector, SemanticChunk, LOCAL_VECTOR_DIM, LOCAL_VECTOR_MODEL_ID,
};
