use std::collections::{HashMap, HashSet};

use crate::models::{ExtractedKeyword, KeywordSource};

const STOPWORDS: &[&str] = &[
    // English common stopwords
    "the", "and", "for", "that", "this", "with", "from", "are", "was", "were", "have", "has",
    "had", "not", "but", "you", "your", "can", "will", "into", "about", "more", "than", "then",
    "when", "what", "which", "how", "use", "using", "used", "also", "just", "only", "true",
    "false", "null", "none",
    // Chinese common stopwords
    "我们", "你们", "他们", "可以", "需要", "进行", "通过", "使用", "一个", "这个", "那个",
    "如果", "因为", "所以", "但是", "或者", "以及", "已经", "目前", "现在", "时候", "问题",
    "相关", "支持", "实现", "方式", "情况", "内容", "主要", "包括", "提供", "以下", "如下",
];

fn is_stopword(norm: &str) -> bool {
    STOPWORDS.contains(&norm)
}

fn normalize_kw(raw: &str) -> String {
    raw.trim().to_lowercase()
}

pub struct KeywordCandidates {
    pub manual_terms: Vec<String>,
    pub heading_terms: Vec<String>,
    pub emphasis_terms: Vec<String>,
    pub code_terms: Vec<String>,
}

/// Zero-config local keyword extraction pipeline (`manual` + `local_auto`).
pub fn extract_local_keywords(
    candidates: &KeywordCandidates,
    enable_local_auto: bool,
    max_local_auto: usize,
) -> Vec<ExtractedKeyword> {
    let mut results: Vec<ExtractedKeyword> = Vec::new();
    let mut seen_manual: HashSet<String> = HashSet::new();

    // 1. High-weight explicit signals: frontmatter keywords/aliases/tags, #tags, [[wikilinks]]
    for term in &candidates.manual_terms {
        let trimmed = term.trim();
        let norm = normalize_kw(trimmed);
        if norm.chars().count() < 2 || norm.chars().count() > 40 || is_stopword(&norm) {
            continue;
        }
        if seen_manual.insert(norm.clone()) {
            results.push(ExtractedKeyword {
                keyword: trimmed.to_string(),
                normalized: norm,
                weight: 3.0,
                source: KeywordSource::Manual,
            });
        }
    }

    if !enable_local_auto {
        return results;
    }

    // 2. Local heuristic scoring from headings, bold phrases, and inline code identifiers
    let mut scores: HashMap<String, (String, f64)> = HashMap::new();

    let mut add_score = |raw: &str, delta: f64| {
        let trimmed = raw.trim().trim_matches(|c: char| !c.is_alphanumeric() && c as u32 <= 0x7F);
        let char_len = trimmed.chars().count();
        if !(2..=32).contains(&char_len) {
            return;
        }
        let norm = normalize_kw(trimmed);
        if is_stopword(&norm) || seen_manual.contains(&norm) {
            return;
        }
        scores
            .entry(norm)
            .and_modify(|(_, s)| *s += delta)
            .or_insert_with(|| (trimmed.to_string(), delta));
    };

    for h in &candidates.heading_terms {
        add_score(h, 1.5);
    }
    for em in &candidates.emphasis_terms {
        add_score(em, 1.2);
    }
    for code in &candidates.code_terms {
        add_score(code, 1.0);
    }

    let mut ranked: Vec<(String, String, f64)> = scores
        .into_iter()
        .map(|(norm, (orig, score))| (norm, orig, score.min(1.5)))
        .collect();

    ranked.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    for (norm, orig, weight) in ranked.into_iter().take(max_local_auto) {
        results.push(ExtractedKeyword {
            keyword: orig,
            normalized: norm,
            weight,
            source: KeywordSource::LocalAuto,
        });
    }

    results
}
