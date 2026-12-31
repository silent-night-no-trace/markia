//! Compact `int8` Quantized Vector Store primitives, Heading-Aware Markdown Semantic Chunker,
//! and Zero-Config Offline Signed Feature-Hashing Embeddings (`local-fh-256`).
//!
//! Designed for `< 1 ms` Rust in-memory cosine similarity scans over 10,000+ chunks stored as
//! compact 256-byte SQLite BLOBs — working 100% offline out-of-the-box and upgrading seamlessly
//! to BYOK / local Ollama neural embeddings (`emb:<model>`) when configured.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::markdown::sha256_hex;
use crate::tokenizer::tokenize_title_and_path;

pub const LOCAL_VECTOR_MODEL_ID: &str = "local-fh-256";
pub const LOCAL_VECTOR_DIM: usize = 256;

const MAX_CHUNK_CHARS: usize = 720;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuantizedInt8Vector {
    pub scale: f32,
    pub data: Vec<i8>,
}

impl QuantizedInt8Vector {
    /// Symmetric `int8` quantization (`[-127, 127]`) for compact SQLite BLOB storage (4x smaller than `f32`).
    pub fn from_f32(vec: &[f32]) -> Self {
        let max_abs = vec.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        let scale = if max_abs == 0.0 { 1.0 } else { max_abs / 127.0 };
        let data = vec
            .iter()
            .map(|&v| (v / scale).round().clamp(-127.0, 127.0) as i8)
            .collect();
        Self { scale, data }
    }

    pub fn from_blob(scale: f32, blob: &[u8]) -> Self {
        let data = blob.iter().map(|&b| b as i8).collect();
        Self { scale, data }
    }

    pub fn to_blob(&self) -> Vec<u8> {
        self.data.iter().map(|&v| v as u8).collect()
    }

    pub fn dim(&self) -> usize {
        self.data.len()
    }

    /// Fast integer-accumulated cosine similarity (`[-1.0, 1.0]`).
    /// Since symmetric `scale` cancels out in `dot / (||a|| * ||b||)`, accumulation stays in `i32`!
    pub fn cosine_similarity(&self, other: &Self) -> f32 {
        self.cosine_similarity_slice(&other.data)
    }

    pub fn cosine_similarity_slice(&self, other_i8: &[i8]) -> f32 {
        if self.data.len() != other_i8.len() || self.data.is_empty() {
            return 0.0;
        }
        let mut dot: i32 = 0;
        let mut norm_a: i32 = 0;
        let mut norm_b: i32 = 0;
        for (&a, &b) in self.data.iter().zip(other_i8.iter()) {
            let ai = a as i32;
            let bi = b as i32;
            dot += ai * bi;
            norm_a += ai * ai;
            norm_b += bi * bi;
        }
        if norm_a == 0 || norm_b == 0 {
            return 0.0;
        }
        (dot as f32) / ((norm_a as f32).sqrt() * (norm_b as f32).sqrt())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticChunk {
    pub chunk_index: usize,
    pub heading_path: String,
    pub content: String,
    pub content_hash: String,
}

fn strip_frontmatter_body(raw: &str) -> &str {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if !trimmed.starts_with("---\n") && !trimmed.starts_with("---\r\n") {
        return raw;
    }
    let after_open = if trimmed.starts_with("---\r\n") { 5 } else { 4 };
    if let Some(end_idx) = trimmed[after_open..].find("\n---") {
        let rest_start = after_open + end_idx + 4;
        return trimmed[rest_start..]
            .strip_prefix("\r\n")
            .or_else(|| trimmed[rest_start..].strip_prefix('\n'))
            .unwrap_or(&trimmed[rest_start..]);
    }
    raw
}

/// Split a Markdown note into heading-aware semantic chunks (`# H1 > ## H2`) of ~400-720 chars.
pub fn chunk_markdown_sections(doc_title: &str, raw_markdown: &str) -> Vec<SemanticChunk> {
    let body = strip_frontmatter_body(raw_markdown);
    let mut heading_stack: Vec<(u8, String)> = Vec::new();
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut current_buf = String::new();
    let mut in_fence = false;

    let current_heading_path = |stack: &[(u8, String)], fallback: &str| -> String {
        if stack.is_empty() {
            fallback.to_string()
        } else {
            stack
                .iter()
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" > ")
        }
    };

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            current_buf.push_str(raw_line);
            current_buf.push('\n');
            continue;
        }

        if !in_fence && trimmed.starts_with('#') {
            let hashes = trimmed.chars().take_while(|&c| c == '#').count();
            if (1..=6).contains(&hashes) {
                let after = trimmed[hashes..].trim();
                if !after.is_empty() && trimmed[hashes..].starts_with(char::is_whitespace) {
                    if !current_buf.trim().is_empty() {
                        sections.push((
                            current_heading_path(&heading_stack, doc_title),
                            std::mem::take(&mut current_buf),
                        ));
                    } else {
                        current_buf.clear();
                    }
                    let level = hashes as u8;
                    while heading_stack
                        .last()
                        .map(|(l, _)| *l >= level)
                        .unwrap_or(false)
                    {
                        heading_stack.pop();
                    }
                    heading_stack.push((level, after.to_string()));
                    continue;
                }
            }
        }

        current_buf.push_str(raw_line);
        current_buf.push('\n');
    }

    if !current_buf.trim().is_empty() || sections.is_empty() {
        sections.push((
            current_heading_path(&heading_stack, doc_title),
            current_buf,
        ));
    }

    let mut chunks: Vec<SemanticChunk> = Vec::new();
    for (h_path, sec_text) in sections {
        let clean_sec = sec_text.trim();
        if clean_sec.is_empty() && !chunks.is_empty() {
            continue;
        }
        if clean_sec.chars().count() <= MAX_CHUNK_CHARS {
            let payload = if clean_sec.is_empty() {
                h_path.clone()
            } else {
                clean_sec.to_string()
            };
            let hash = sha256_hex(&format!("{}\n{}", h_path, payload));
            chunks.push(SemanticChunk {
                chunk_index: chunks.len(),
                heading_path: h_path,
                content: payload,
                content_hash: hash,
            });
            continue;
        }

        // Split oversized sections along blank-line paragraphs
        let mut acc = String::new();
        for para in clean_sec.split("\n\n") {
            let p = para.trim();
            if p.is_empty() {
                continue;
            }
            if !acc.is_empty() && acc.chars().count() + p.chars().count() > MAX_CHUNK_CHARS {
                let hash = sha256_hex(&format!("{}\n{}", h_path, acc));
                chunks.push(SemanticChunk {
                    chunk_index: chunks.len(),
                    heading_path: h_path.clone(),
                    content: std::mem::take(&mut acc),
                    content_hash: hash,
                });
            }
            if !acc.is_empty() {
                acc.push_str("\n\n");
            }
            acc.push_str(p);
        }
        if !acc.is_empty() {
            let hash = sha256_hex(&format!("{}\n{}", h_path, acc));
            chunks.push(SemanticChunk {
                chunk_index: chunks.len(),
                heading_path: h_path,
                content: acc,
                content_hash: hash,
            });
        }
    }

    if chunks.is_empty() {
        let fallback = doc_title.trim().to_string();
        chunks.push(SemanticChunk {
            chunk_index: 0,
            heading_path: fallback.clone(),
            content: fallback.clone(),
            content_hash: sha256_hex(&fallback),
        });
    }

    chunks
}

/// Fast 64-bit SplitMix64-mixed FNV-1a token hash for signed random-projection feature hashing.
fn hash_feature_token(token: &str, seed: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325 ^ seed;
    for &b in token.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d049bb133111eb);
    h ^ (h >> 31)
}

fn accumulate_weighted_tokens(
    tf_map: &mut HashMap<String, f32>,
    tokenized: &str,
    field_weight: f32,
) {
    for tok in tokenized.split_whitespace() {
        // Ignore single-character ASCII noise (`a`, `1`) and lightly weight single CJK chars
        // so 2-gram CJK phrases (`鉴权`, `网关`) and technical identifiers (`oauth2`, `jwt`) dominate L2 norm.
        if tok.len() == 1 && tok.is_ascii() {
            continue;
        }
        let char_factor = if tok.chars().count() <= 1 { 0.12 } else { 1.0 };
        *tf_map.entry(tok.to_string()).or_insert(0.0) += field_weight * char_factor;
    }
}

fn project_tf_map_to_int8(tf_map: &HashMap<String, f32>) -> QuantizedInt8Vector {
    let mut vec = [0.0_f32; LOCAL_VECTOR_DIM];
    for (tok, &raw_tf) in tf_map {
        if raw_tf <= 0.0 {
            continue;
        }
        let sublinear = raw_tf.sqrt();
        // Dual-hash projection reduces collision variance in 256-dim space
        for (seed, scale) in [(0x9e3779b97f4a7c15_u64, 1.0_f32), (0x517cc1b727220a95_u64, 0.7_f32)]
        {
            let h = hash_feature_token(tok, seed);
            let idx = (h as usize) & (LOCAL_VECTOR_DIM - 1);
            let sign = if ((h >> 16) & 1) == 0 { 1.0 } else { -1.0 };
            vec[idx] += sign * sublinear * scale;
        }
    }

    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    QuantizedInt8Vector::from_f32(&vec)
}

/// Compute a 256-dim offline `QuantizedInt8Vector` for a document chunk (`< 35 µs`, zero external API).
pub fn compute_local_chunk_vector(
    doc_path: &str,
    doc_title: &str,
    heading_path: &str,
    tags_and_keywords: &str,
    chunk_body: &str,
) -> QuantizedInt8Vector {
    let mut tf_map: HashMap<String, f32> = HashMap::new();
    let title_tokens = tokenize_title_and_path(doc_path, doc_title);
    let heading_tokens = tokenize_title_and_path("", heading_path);
    let kw_tokens = tokenize_title_and_path("", tags_and_keywords);
    let body_tokens = tokenize_title_and_path("", chunk_body);

    accumulate_weighted_tokens(&mut tf_map, &title_tokens, 3.6);
    accumulate_weighted_tokens(&mut tf_map, &kw_tokens, 3.0);
    accumulate_weighted_tokens(&mut tf_map, &heading_tokens, 2.2);
    accumulate_weighted_tokens(&mut tf_map, &body_tokens, 1.0);

    project_tf_map_to_int8(&tf_map)
}

/// Compute a 256-dim offline `QuantizedInt8Vector` for an arbitrary user search query.
pub fn compute_local_query_vector(raw_query: &str) -> QuantizedInt8Vector {
    let mut tf_map: HashMap<String, f32> = HashMap::new();
    let tokens = tokenize_title_and_path("", raw_query);
    accumulate_weighted_tokens(&mut tf_map, &tokens, 2.0);
    project_tf_map_to_int8(&tf_map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_headings_and_scores_related_topics_higher_than_unrelated() {
        let md_a = "# Spring Security 认证架构\n\n## OAuth2 与 JWT 令牌\n基于过滤链实现无状态认证与角色鉴权。";
        let md_b = "# 微服务鉴权指南\n\n使用 OAuth2、JWT 与 SpringSecurity 构建统一登录网关。";
        let md_c = "# 番茄牛腩食谱\n\n小火慢炖两小时，加入土豆和胡萝卜。";

        let chunks_a = chunk_markdown_sections("Spring Security 认证架构", md_a);
        assert!(!chunks_a.is_empty());
        assert!(chunks_a[0].heading_path.contains("Spring Security"));

        let va = compute_local_chunk_vector(
            "SpringSecurity.md",
            "Spring Security 认证架构",
            &chunks_a[0].heading_path,
            "oauth2 jwt 鉴权",
            &chunks_a[0].content,
        );
        let vb = compute_local_chunk_vector(
            "AuthGateway.md",
            "微服务鉴权指南",
            "微服务鉴权指南",
            "oauth2 jwt",
            md_b,
        );
        let vc = compute_local_chunk_vector("Recipe.md", "番茄牛腩食谱", "番茄牛腩食谱", "美食", md_c);

        let sim_ab = va.cosine_similarity(&vb);
        let sim_ac = va.cosine_similarity(&vc);
        assert!(
            sim_ab > 0.25 && sim_ab > sim_ac + 0.18,
            "expected related tech notes ({sim_ab}) >> unrelated recipe ({sim_ac})"
        );
    }
}
