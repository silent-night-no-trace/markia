use std::collections::HashSet;
use std::sync::OnceLock;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use sha2::{Digest, Sha256};

use crate::frontmatter::parse_frontmatter_yaml;
use crate::keywords::{extract_local_keywords, KeywordCandidates};
use crate::models::{ExtractedLink, Heading, LinkType, ParsedDocument};
use crate::vector::chunk_markdown_sections;

fn wikilink_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(!?)\[\[([^\]|#]+)(?:#([^\]|]+))?(?:\|[^\]]+)?\]\]").unwrap())
}

fn inline_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|\s)#([A-Za-z0-9_\-\u{4E00}-\u{9FFF}]+(?:/[A-Za-z0-9_\-\u{4E00}-\u{9FFF}]+)*)")
            .unwrap()
    })
}

pub fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

pub fn sha256_hex(content: &str) -> String {
    sha256_bytes_hex(content.as_bytes())
}

fn split_frontmatter(raw: &str) -> (Option<&str>, &str, usize) {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if !trimmed.starts_with("---\n") && !trimmed.starts_with("---\r\n") {
        return (None, raw, 0);
    }
    let after_open = if trimmed.starts_with("---\r\n") { 5 } else { 4 };
    if let Some(end_idx) = trimmed[after_open..].find("\n---") {
        let yaml_block = &trimmed[after_open..after_open + end_idx];
        let rest_start = after_open + end_idx + 4;
        let rest = trimmed[rest_start..]
            .strip_prefix("\r\n")
            .or_else(|| trimmed[rest_start..].strip_prefix('\n'))
            .unwrap_or(&trimmed[rest_start..]);
        let line_offset = trimmed[..trimmed.len() - rest.len()].lines().count();
        return (Some(yaml_block), rest, line_offset);
    }
    (None, raw, 0)
}

fn slugify(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c as u32 > 0x7F {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn title_from_path(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".md").unwrap_or(file).to_string()
}

fn extract_yaml_string_list(val: &serde_json::Value, key: &str) -> Vec<String> {
    match val.get(key) {
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Some(serde_json::Value::String(s)) => s
            .split([',', '，'])
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// Parse a Markdown document into structured metadata, headings, links, tags, and keywords.
pub fn parse_markdown(path: &str, raw: &str, enable_local_keywords: bool) -> ParsedDocument {
    let content_hash = sha256_hex(raw);
    let size_bytes = raw.len();

    let (fm_raw, body, line_offset) = split_frontmatter(raw);
    let mut fm_title: Option<String> = None;
    let mut frontmatter_json: Option<String> = None;
    let mut tags: Vec<(String, String)> = Vec::new();
    let mut seen_tags: HashSet<String> = HashSet::new();
    let mut manual_terms: Vec<String> = Vec::new();

    if let Some(yaml_str) = fm_raw {
        if let Some(yaml_val) = parse_frontmatter_yaml(yaml_str) {
            if let Some(t) = yaml_val.get("title").and_then(|v| v.as_str()) {
                let t = t.trim();
                if !t.is_empty() {
                    fm_title = Some(t.to_string());
                }
            }
            for tag in extract_yaml_string_list(&yaml_val, "tags") {
                let clean = tag.trim_start_matches('#').to_string();
                if seen_tags.insert(clean.to_lowercase()) {
                    tags.push((clean.clone(), "frontmatter".to_string()));
                }
                manual_terms.push(clean);
            }
            for kw in extract_yaml_string_list(&yaml_val, "keywords") {
                manual_terms.push(kw);
            }
            for alias in extract_yaml_string_list(&yaml_val, "aliases") {
                manual_terms.push(alias);
            }
            frontmatter_json = serde_json::to_string(&yaml_val).ok();
        }
    }

    let mut headings: Vec<Heading> = Vec::new();
    let mut links: Vec<ExtractedLink> = Vec::new();
    let mut plain_parts: Vec<String> = Vec::new();
    let mut heading_terms: Vec<String> = Vec::new();
    let mut emphasis_terms: Vec<String> = Vec::new();
    let mut code_terms: Vec<String> = Vec::new();

    let mut in_heading: Option<(u8, usize, String)> = None;
    let mut in_strong = false;
    let mut code_block_start: Option<usize> = None;
    let mut code_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut strong_buf = String::new();

    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;

    let parser = Parser::new_ext(body, opts).into_offset_iter();

    for (event, range) in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                in_heading = Some((level as u8, range.start, String::new()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, byte_offset, text)) = in_heading.take() {
                    let clean = text.trim().to_string();
                    if !clean.is_empty() {
                        let line_number =
                            line_offset + body[..byte_offset].bytes().filter(|&b| b == b'\n').count() + 1;
                        if level <= 3 {
                            heading_terms.push(clean.clone());
                        }
                        headings.push(Heading {
                            level,
                            slug: slugify(&clean),
                            text: clean,
                            line_number,
                            byte_offset,
                        });
                    }
                }
            }
            Event::Start(Tag::Strong) => {
                in_strong = true;
                strong_buf.clear();
            }
            Event::End(TagEnd::Strong) => {
                in_strong = false;
                let s = strong_buf.trim().to_string();
                if !s.is_empty() {
                    emphasis_terms.push(s);
                }
                strong_buf.clear();
            }
            Event::Start(Tag::CodeBlock(_)) => {
                code_block_start = Some(range.start);
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(start) = code_block_start.take() {
                    code_ranges.push(start..range.end);
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let dest = dest_url.to_string();
                if !dest.starts_with("http://")
                    && !dest.starts_with("https://")
                    && !dest.starts_with("mailto:")
                {
                    let (target, anchor) = match dest.split_once('#') {
                        Some((t, a)) => (t.to_string(), Some(a.to_string())),
                        None => (dest, None),
                    };
                    if !target.is_empty() {
                        links.push(ExtractedLink {
                            target_raw: target,
                            link_type: LinkType::Markdown,
                            anchor,
                            context_snippet: String::new(),
                        });
                    }
                }
            }
            Event::Code(code) => {
                code_ranges.push(range.clone());
                let c = code.to_string();
                if let Some((_, _, ref mut buf)) = in_heading {
                    buf.push_str(&c);
                }
                code_terms.push(c.clone());
                plain_parts.push(c);
            }
            Event::Text(text) => {
                let t = text.to_string();
                if let Some((_, _, ref mut buf)) = in_heading {
                    buf.push_str(&t);
                }
                if in_strong {
                    strong_buf.push_str(&t);
                }
                plain_parts.push(t);
            }
            Event::SoftBreak | Event::HardBreak => {
                plain_parts.push(" ".to_string());
            }
            _ => {}
        }
    }

    // Extract [[wikilinks]], ![[embeds]], and inline #tags line-by-line outside code ranges.
    // (pulldown-cmark splits `[` and `]` across multiple Text events, so raw-line scanning
    // filtered by AST `code_ranges` guarantees accurate extraction and full-line context snippets.)
    code_ranges.sort_by_key(|r| r.start);
    let is_in_code = |byte_pos: usize| -> bool {
        code_ranges
            .binary_search_by(|r| {
                if byte_pos < r.start {
                    std::cmp::Ordering::Greater
                } else if byte_pos >= r.end {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    };

    let mut line_byte_start = 0usize;
    for raw_line in body.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let snippet: String = line.trim().chars().take(160).collect();

        for cap in wikilink_regex().captures_iter(line) {
            let Some(full) = cap.get(0) else { continue };
            if is_in_code(line_byte_start + full.start()) {
                continue;
            }
            let is_embed = cap.get(1).map(|m| m.as_str() == "!").unwrap_or(false);
            let target = cap[2].trim().to_string();
            let anchor = cap.get(3).map(|m| m.as_str().trim().to_string());
            if !target.is_empty() {
                manual_terms.push(target.clone());
                links.push(ExtractedLink {
                    target_raw: target,
                    link_type: if is_embed {
                        LinkType::Embed
                    } else {
                        LinkType::Wikilink
                    },
                    anchor,
                    context_snippet: snippet.clone(),
                });
            }
        }

        // Skip ATX heading markers (`# Title`) when extracting inline `#tags`
        let trimmed_start = line.trim_start();
        let is_atx_heading_only = trimmed_start.starts_with('#')
            && trimmed_start
                .chars()
                .skip_while(|&c| c == '#')
                .next()
                .map(|c| c.is_whitespace())
                .unwrap_or(true);
        let tag_scan_slice = if is_atx_heading_only {
            let hashes_end = line.len() - trimmed_start.len()
                + trimmed_start.chars().take_while(|&c| c == '#').count();
            &line[hashes_end..]
        } else {
            line
        };
        let tag_slice_offset = line.len() - tag_scan_slice.len();

        for cap in inline_tag_regex().captures_iter(tag_scan_slice) {
            let Some(full) = cap.get(0) else { continue };
            if is_in_code(line_byte_start + tag_slice_offset + full.start()) {
                continue;
            }
            let tag = cap[1].to_string();
            if seen_tags.insert(tag.to_lowercase()) {
                tags.push((tag.clone(), "inline".to_string()));
            }
            manual_terms.push(tag);
        }

        line_byte_start += raw_line.len() + 1;
    }

    let plain_text = plain_parts.join(" ");
    let title = fm_title
        .or_else(|| headings.iter().find(|h| h.level == 1).map(|h| h.text.clone()))
        .unwrap_or_else(|| title_from_path(path));

    let word_count = plain_text
        .chars()
        .filter(|c| !c.is_whitespace())
        .count();

    let excerpt: String = plain_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();

    let keywords = extract_local_keywords(
        &KeywordCandidates {
            manual_terms,
            heading_terms,
            emphasis_terms,
            code_terms,
        },
        enable_local_keywords,
        10,
    );

    let chunks = chunk_markdown_sections(&title, raw);

    ParsedDocument {
        path: path.to_string(),
        title,
        content_hash,
        size_bytes,
        word_count,
        frontmatter_json,
        excerpt,
        plain_text,
        headings,
        links,
        tags,
        keywords,
        chunks,
    }
}
