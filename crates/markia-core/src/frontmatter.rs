//! Safe, zero-dependency YAML Frontmatter subset parser for Markdown notes.
//!
//! Replaces deprecated `serde_yaml` / `unsafe-libyaml` to keep `markia-core`
//! 100% safe Rust and compact for desktop and mobile targets.
//!
//! Supports:
//! - Key-value scalars (`title: Hello`, quoted strings, numbers, booleans)
//! - Inline arrays (`tags: [rust, local-first, "three-way merge"]`)
//! - Block sequence lists:
//!   ```yaml
//!   keywords:
//!     - Local-First
//!     - 三方合并
//!   ```

use serde_json::{Map, Value};

pub fn parse_frontmatter_yaml(yaml: &str) -> Option<Value> {
    let mut map = Map::new();
    let lines: Vec<&str> = yaml.lines().collect();
    let mut idx = 0;

    while idx < lines.len() {
        let raw_line = lines[idx];
        let trimmed = strip_comment(raw_line).trim();
        if trimmed.is_empty() {
            idx += 1;
            continue;
        }

        // Top-level `key: value`
        let indent = leading_spaces(raw_line);
        if indent > 0 {
            idx += 1;
            continue;
        }

        let Some((raw_key, raw_val)) = split_key_value(trimmed) else {
            idx += 1;
            continue;
        };

        let key = unquote(raw_key.trim());
        if key.is_empty() {
            idx += 1;
            continue;
        }

        let val_str = raw_val.trim();
        if val_str.is_empty() {
            // Look ahead for indented `- item` block list
            let mut items: Vec<Value> = Vec::new();
            let mut next = idx + 1;
            while next < lines.len() {
                let sub_raw = lines[next];
                let sub_trim = strip_comment(sub_raw).trim();
                if sub_trim.is_empty() {
                    next += 1;
                    continue;
                }
                let sub_indent = leading_spaces(sub_raw);
                if sub_indent == 0 && !sub_trim.starts_with('-') {
                    break;
                }
                if let Some(rest) = sub_trim.strip_prefix('-') {
                    let item_text = rest.trim();
                    if !item_text.is_empty() {
                        items.push(parse_scalar(item_text));
                    }
                    next += 1;
                } else {
                    break;
                }
            }
            if !items.is_empty() {
                map.insert(key, Value::Array(items));
                idx = next;
                continue;
            } else {
                map.insert(key, Value::Null);
            }
        } else if val_str.starts_with('[') && val_str.ends_with(']') {
            let inner = &val_str[1..val_str.len() - 1];
            let items = split_inline_array(inner)
                .into_iter()
                .map(|s| parse_scalar(&s))
                .collect();
            map.insert(key, Value::Array(items));
        } else {
            map.insert(key, parse_scalar(val_str));
        }

        idx += 1;
    }

    Some(Value::Object(map))
}

fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

fn strip_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_space = true;

    for (i, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double && prev_space => {
                return &line[..i];
            }
            _ => {}
        }
        prev_space = ch.is_whitespace();
    }
    line
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            ':' if !in_single && !in_double => {
                let rest = &line[i + 1..];
                if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                    return Some((&line[..i], rest));
                }
            }
            _ => {}
        }
    }
    None
}

fn split_inline_array(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;

    for ch in inner.chars() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                current.push(ch);
            }
            '"' if !in_single => {
                in_double = !in_double;
                current.push(ch);
            }
            ',' if !in_single && !in_double => {
                let t = current.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

fn unquote(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        trimmed.to_string()
    }
}

fn parse_scalar(s: &str) -> Value {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed == "~" || trimmed.eq_ignore_ascii_case("null") {
        return Value::Null;
    }
    if (trimmed.starts_with('"') && trimmed.ends_with('"'))
        || (trimmed.starts_with('\'') && trimmed.ends_with('\''))
    {
        return Value::String(unquote(trimmed));
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    if let Ok(n) = trimmed.parse::<i64>() {
        return Value::Number(n.into());
    }
    if let Ok(f) = trimmed.parse::<f64>() {
        if let Some(num) = serde_json::Number::from_f64(f) {
            return Value::Number(num);
        }
    }
    Value::String(trimmed.to_string())
}

fn format_yaml_scalar(item: &str) -> String {
    let trimmed = item.trim();
    let needs_quote = trimmed.is_empty()
        || trimmed.contains([
            ':', ',', '[', ']', '{', '}', '#', '"', '\'', '&', '*', '!', '|', '>', '%', '@', '`',
        ])
        || trimmed.starts_with('-')
        || trimmed.starts_with('?');
    if needs_quote {
        format!(
            "\"{}\"",
            trimmed.replace('\\', "\\\\").replace('"', "\\\"")
        )
    } else {
        trimmed.to_string()
    }
}

/// Safely merge/upsert `keywords: [...]` into a Markdown note's YAML Frontmatter
/// without clobbering user comments, custom keys, or existing manual keywords.
pub fn upsert_frontmatter_keywords(raw_markdown: &str, new_keywords: &[String]) -> String {
    upsert_frontmatter_string_array(raw_markdown, "keywords", new_keywords)
}

/// Safely merge/upsert `tags: [...]` into a Markdown note's YAML Frontmatter
/// without clobbering user comments, custom keys, or existing tags.
pub fn upsert_frontmatter_tags(raw_markdown: &str, new_tags: &[String]) -> String {
    let normalized: Vec<String> = new_tags
        .iter()
        .map(|t| t.trim().trim_start_matches('#').trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    upsert_frontmatter_string_array(raw_markdown, "tags", &normalized)
}

fn upsert_frontmatter_string_array(
    raw_markdown: &str,
    field_key: &str,
    new_values: &[String],
) -> String {
    let cleaned_new: Vec<String> = new_values
        .iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();
    if cleaned_new.is_empty() {
        return raw_markdown.to_string();
    }

    let without_bom = raw_markdown.strip_prefix('\u{feff}').unwrap_or(raw_markdown);
    let newline = if without_bom.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };

    if without_bom.starts_with("---\n") || without_bom.starts_with("---\r\n") {
        let after_open = if without_bom.starts_with("---\r\n") {
            5
        } else {
            4
        };
        if let Some(end_rel) = without_bom[after_open..].find("\n---") {
            let yaml_part = without_bom[after_open..after_open + end_rel].trim_end_matches('\r');
            let after_close_idx = after_open + end_rel + 4;
            let body_rest = &without_bom[after_close_idx..];

            let mut merged: Vec<String> = Vec::new();
            let mut seen_lower: std::collections::HashSet<String> =
                std::collections::HashSet::new();

            if let Some(parsed) = parse_frontmatter_yaml(yaml_part) {
                if let Some(arr) = parsed.get(field_key).and_then(|v| v.as_array()) {
                    for v in arr {
                        if let Some(s) = v.as_str() {
                            let t = s.trim();
                            if !t.is_empty() && seen_lower.insert(t.to_lowercase()) {
                                merged.push(t.to_string());
                            }
                        }
                    }
                }
            }
            for kw in cleaned_new {
                if seen_lower.insert(kw.to_lowercase()) {
                    merged.push(kw);
                }
            }

            let formatted_line = format!(
                "{}: [{}]",
                field_key,
                merged
                    .iter()
                    .map(|k| format_yaml_scalar(k))
                    .collect::<Vec<_>>()
                    .join(", ")
            );

            let yaml_lines: Vec<&str> = yaml_part.lines().collect();
            let mut rebuilt_yaml: Vec<String> = Vec::with_capacity(yaml_lines.len() + 1);
            let mut replaced = false;
            let mut i = 0;

            while i < yaml_lines.len() {
                let line = yaml_lines[i];
                let trimmed = strip_comment(line).trim();
                let indent = leading_spaces(line);
                if indent == 0 {
                    if let Some((raw_k, raw_v)) = split_key_value(trimmed) {
                        if unquote(raw_k.trim()) == field_key {
                            if !replaced {
                                rebuilt_yaml.push(formatted_line.clone());
                                replaced = true;
                            }
                            i += 1;
                            if raw_v.trim().is_empty() {
                                while i < yaml_lines.len() {
                                    let sub = yaml_lines[i];
                                    let raw_trim = sub.trim();
                                    if raw_trim.is_empty() {
                                        i += 1;
                                        continue;
                                    }
                                    if raw_trim.starts_with('#') && leading_spaces(sub) == 0 {
                                        break;
                                    }
                                    if leading_spaces(sub) > 0 || raw_trim.starts_with('-') {
                                        i += 1;
                                    } else {
                                        break;
                                    }
                                }
                            }
                            continue;
                        }
                    }
                }
                rebuilt_yaml.push(line.to_string());
                i += 1;
            }

            if !replaced {
                rebuilt_yaml.push(formatted_line);
            }

            return format!(
                "---{}{}{}---{}",
                newline,
                rebuilt_yaml.join(newline),
                newline,
                body_rest
            );
        }
    }

    let mut merged: Vec<String> = Vec::new();
    let mut seen_lower = std::collections::HashSet::new();
    for kw in cleaned_new {
        if seen_lower.insert(kw.to_lowercase()) {
            merged.push(kw);
        }
    }
    let formatted_line = format!(
        "{}: [{}]",
        field_key,
        merged
            .iter()
            .map(|k| format_yaml_scalar(k))
            .collect::<Vec<_>>()
            .join(", ")
    );
    format!(
        "---{}{}{}---{}{}{}",
        newline, formatted_line, newline, newline, newline, without_bom
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_and_block_frontmatter() {
        let yaml = r#"
title: "欢迎: Markia"
tags: [rust, local-first, "three-way, merge"]
keywords:
  - 三方合并
  - BYOS
pinned: true
revision: 3
"#;
        let val = parse_frontmatter_yaml(yaml).unwrap();
        assert_eq!(val["title"], "欢迎: Markia");
        assert_eq!(
            val["tags"],
            serde_json::json!(["rust", "local-first", "three-way, merge"])
        );
        assert_eq!(val["keywords"], serde_json::json!(["三方合并", "BYOS"]));
        assert_eq!(val["pinned"], true);
        assert_eq!(val["revision"], 3);
    }

    #[test]
    fn upserts_frontmatter_keywords_preserving_existing_fields() {
        let doc = "---\ntitle: 架构笔记\nkeywords:\n  - Local-First\n# user comment\n---\n\n# 正文\n";
        let updated = upsert_frontmatter_keywords(
            doc,
            &[
                "local-first".to_string(),
                "三方合并".to_string(),
                "WebDAV: E2EE".to_string(),
            ],
        );
        assert!(updated.contains("title: 架构笔记"));
        assert!(updated.contains("# user comment"));
        assert!(updated.contains("keywords: [Local-First, 三方合并, \"WebDAV: E2EE\"]"));
        assert!(updated.ends_with("\n\n# 正文\n"));

        let plain = "# 无头笔记\n内容\n";
        let with_fm = upsert_frontmatter_keywords(plain, &["离线优先".to_string()]);
        assert!(with_fm.starts_with("---\nkeywords: [离线优先]\n---\n\n# 无头笔记\n"));
    }
}
