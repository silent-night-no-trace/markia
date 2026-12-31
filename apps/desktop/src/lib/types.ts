export type ThemeMode = "system" | "light" | "dark";

export type ThemePreset = "github" | "newsprint" | "night" | "pixyll" | "nord" | "solarized";

export type EditorWidthMode = "standard" | "wide" | "full";

export type ImageSaveMode = "sibling_assets" | "vault_assets" | "custom_dir";

export interface ImageAssetSettings {
  save_mode: ImageSaveMode;
  custom_dir: string;
  prefer_relative_path: boolean;
  auto_follow_note_rename: boolean;
}

export interface ImageOpResponse {
  new_src: string;
  new_alt: string | null;
  abs_path: string;
  updated_notes_count: number;
}

export interface BatchArchiveResponse {
  archived_count: number;
  skipped_missing: number;
  updated_markdown: string | null;
  summary: NoteSummary | null;
}

export type ConflictResolutionStrategy = "keep_local" | "accept_remote" | "keep_both";

export interface NoteSummary {
  id: string;
  path: string;
  title: string;
  excerpt: string;
  word_count: number;
  updated_at_ms: number;
}

export type SidebarTreeRow =
  | {
      kind: "folder";
      key: string;
      folderPath: string;
      name: string;
      depth: number;
      expanded: boolean;
      noteCount: number;
    }
  | {
      kind: "note";
      key: string;
      note: NoteSummary;
      depth: number;
    };

export interface Heading {
  level: number;
  text: string;
  slug: string;
  line_number: number;
  byte_offset: number;
}

export interface ExtractedKeyword {
  keyword: string;
  normalized: string;
  weight: number;
  source: "manual" | "local_auto" | "ai";
}

export interface BacklinkItem {
  source_doc_id: string;
  source_path: string;
  source_title: string;
  context_snippet: string;
}

export interface RelatedNoteItem {
  id: string;
  path: string;
  title: string;
  score: number;
  reason: string;
}

export interface TagSummary {
  name: string;
  note_count: number;
}

export interface GraphNode {
  id: string;
  path: string;
  title: string;
  degree: number;
  is_phantom: boolean;
  tags: string[];
}

export interface GraphEdge {
  source: string;
  target: string;
  link_type: string;
}

export interface KnowledgeGraphData {
  nodes: GraphNode[];
  edges: GraphEdge[];
}

export interface DocumentMeta {
  id: string;
  path: string;
  title: string;
  word_count: number;
  tags: string[];
  headings: Heading[];
  keywords: ExtractedKeyword[];
  backlinks: BacklinkItem[];
  related_notes: RelatedNoteItem[];
}

export interface SearchResult {
  id: string;
  path: string;
  title: string;
  excerpt: string;
  rank_score: number;
}

export interface SyncConflictRecord {
  id: number;
  original_path: string;
  conflict_copy_path: string;
  remote_device_name: string;
  detected_at_ms: number;
  resolved: boolean;
}

export interface SyncReport {
  pushed: number;
  pulled: number;
  merged: number;
  conflicts: number;
  deleted: number;
  revision: number;
  encrypted: boolean;
}

export interface AiKeywordsResponse {
  keywords: string[];
  updated_markdown: string | null;
  summary: NoteSummary | null;
}

export interface AiAutoTagResponse {
  tags: string[];
  updated_markdown: string | null;
  summary: NoteSummary | null;
}

export interface EmbeddingIndexReport {
  embedded_chunks: number;
  remaining_chunks: number;
  model_id: string;
}

export type SyncBackendKind = "webdav" | "s3" | "github";

export interface UnifiedSyncConfig {
  backend: SyncBackendKind;
  enabled: boolean;
  device_name: string;
  e2ee_enabled: boolean;
  e2ee_passphrase: string;
  webdav_base_url: string;
  webdav_username: string;
  webdav_password: string;
  s3_endpoint: string;
  s3_region: string;
  s3_bucket: string;
  s3_prefix: string;
  s3_access_key_id: string;
  s3_secret_access_key: string;
  s3_force_path_style: boolean;
  github_api_base_url: string;
  github_owner: string;
  github_repo: string;
  github_branch: string;
  github_prefix: string;
  github_token: string;
  github_oauth_client_id: string;
}

export interface GitHubDeviceCodeResponse {
  device_code: string;
  user_code: string;
  verification_uri: string;
  expires_in: number;
  interval: number;
}

export type GitHubDevicePollOutcome =
  | { status: "authorized"; access_token: string }
  | { status: "pending"; interval_hint: number | null }
  | { status: "expired" }
  | { status: "denied"; message: string };

export interface WebClipperSettings {
  enabled: boolean;
  port: number;
  target_folder: string;
  auth_token: string;
}

export interface WebDavConfig {
  enabled: boolean;
  base_url: string;
  username: string;
  password: string;
  device_name: string;
  e2ee_enabled: boolean;
  e2ee_passphrase: string;
}

export interface KeywordSettings {
  local_keyword_extract: boolean;
  ai_auto_keyword_extract: boolean;
  write_keywords_to_frontmatter: boolean;
}

export interface AiConfig {
  enabled: boolean;
  base_url: string;
  api_key: string;
  model: string;
  embedding_model: string;
  auto_background_organize: boolean;
}
