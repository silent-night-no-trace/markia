use serde::{Deserialize, Serialize};

use crate::vector::SemanticChunk;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub slug: String,
    pub line_number: usize,
    pub byte_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkType {
    Wikilink,
    Markdown,
    Embed,
}

impl LinkType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Wikilink => "wikilink",
            Self::Markdown => "markdown",
            Self::Embed => "embed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedLink {
    pub target_raw: String,
    pub link_type: LinkType,
    pub anchor: Option<String>,
    pub context_snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeywordSource {
    Manual,
    LocalAuto,
    Ai,
}

impl KeywordSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::LocalAuto => "local_auto",
            Self::Ai => "ai",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "manual" => Self::Manual,
            "ai" => Self::Ai,
            _ => Self::LocalAuto,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedKeyword {
    pub keyword: String,
    pub normalized: String,
    pub weight: f64,
    pub source: KeywordSource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedDocument {
    pub path: String,
    pub title: String,
    pub content_hash: String,
    pub size_bytes: usize,
    pub word_count: usize,
    pub frontmatter_json: Option<String>,
    pub excerpt: String,
    pub plain_text: String,
    pub headings: Vec<Heading>,
    pub links: Vec<ExtractedLink>,
    pub tags: Vec<(String, String)>,
    pub keywords: Vec<ExtractedKeyword>,
    #[serde(default)]
    pub chunks: Vec<SemanticChunk>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentSummary {
    pub id: String,
    pub path: String,
    pub title: String,
    pub excerpt: String,
    pub word_count: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacklinkItem {
    pub source_doc_id: String,
    pub source_path: String,
    pub source_title: String,
    pub context_snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelatedNoteItem {
    pub id: String,
    pub path: String,
    pub title: String,
    pub score: f32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagSummary {
    pub name: String,
    pub note_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub path: String,
    pub title: String,
    pub degree: usize,
    pub is_phantom: bool,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub link_type: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KnowledgeGraphData {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingEmbeddingChunk {
    pub chunk_id: i64,
    pub doc_path: String,
    pub doc_title: String,
    pub heading_path: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentMeta {
    pub id: String,
    pub path: String,
    pub title: String,
    pub word_count: i64,
    #[serde(default)]
    pub tags: Vec<String>,
    pub headings: Vec<Heading>,
    pub keywords: Vec<ExtractedKeyword>,
    pub backlinks: Vec<BacklinkItem>,
    #[serde(default)]
    pub related_notes: Vec<RelatedNoteItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub id: String,
    pub path: String,
    pub title: String,
    pub excerpt: String,
    pub rank_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStateRecord {
    pub path: String,
    pub file_id: String,
    pub kind: String,
    pub base_hash: Option<String>,
    pub base_deleted: bool,
    pub remote_etag: Option<String>,
    pub remote_revision: u64,
    pub sync_status: String,
    pub last_synced_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConflictRecord {
    pub id: i64,
    pub original_path: String,
    pub conflict_copy_path: String,
    pub remote_device_name: String,
    pub detected_at_ms: i64,
    pub resolved: bool,
}
