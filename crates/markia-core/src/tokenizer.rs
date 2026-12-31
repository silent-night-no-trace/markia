use std::collections::HashSet;

/// Lightweight CJK 2-gram + 1-gram fallback + Latin/ASCII word tokenizer for SQLite FTS5 (`unicode61`).
///
/// Avoids FTS5 `trigram` (fails on 1–2 char Chinese queries) and avoids bundling
/// multi-megabyte dictionaries like `jieba-rs`.
pub fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0xF900..=0xFAFF
            | 0x3040..=0x309F
            | 0x30A0..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

/// Tokenize arbitrary mixed CJK + ASCII text into space-separated FTS5 tokens.
/// - Contiguous ASCII alphanumeric/underscore runs are lowercased (hyphens split words
///   consistently with SQLite FTS5 `unicode61`, so `Local-First` indexes `local` and `first`).
/// - Contiguous CJK runs emit overlapping 2-grams for multi-character precision PLUS
///   deduplicated 1-grams so 1-character queries also match inside 3+ character phrases.
pub fn tokenize_for_fts(input: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            out.push(buf.to_lowercase());
            buf.clear();
        }
    };

    let flush_cjk = |buf: &mut Vec<char>, out: &mut Vec<String>| {
        if buf.is_empty() {
            return;
        }
        if buf.len() == 1 {
            out.push(buf[0].to_string());
        } else {
            for pair in buf.windows(2) {
                let mut gram = String::with_capacity(8);
                gram.push(pair[0]);
                gram.push(pair[1]);
                out.push(gram);
            }
            let mut seen_single = HashSet::with_capacity(buf.len());
            for &ch in buf.iter() {
                if seen_single.insert(ch) {
                    out.push(ch.to_string());
                }
            }
        }
        buf.clear();
    };

    for ch in input.chars() {
        if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut tokens);
            cjk_buf.push(ch);
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            flush_cjk(&mut cjk_buf, &mut tokens);
            ascii_buf.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens);
            flush_cjk(&mut cjk_buf, &mut tokens);
        }
    }

    flush_ascii(&mut ascii_buf, &mut tokens);
    flush_cjk(&mut cjk_buf, &mut tokens);

    tokens.join(" ")
}

/// Split an ASCII identifier on `_`, CamelCase (`SpringSecurity` -> `spring`, `security`),
/// acronym boundaries (`HTMLParser` -> `html`, `parser`), and letter-digit boundaries (`oauth2` -> `oauth`, `2`).
fn split_ascii_subwords(ident: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in ident.split('_').filter(|s| !s.is_empty()) {
        let chars: Vec<char> = part.chars().collect();
        if chars.is_empty() {
            continue;
        }
        let mut start = 0usize;
        for i in 1..chars.len() {
            let prev = chars[i - 1];
            let curr = chars[i];
            let next_is_lower = chars
                .get(i + 1)
                .map(|c| c.is_ascii_lowercase())
                .unwrap_or(false);

            let camel_boundary = prev.is_ascii_lowercase() && curr.is_ascii_uppercase();
            let acronym_boundary = (i - start >= 2)
                && prev.is_ascii_uppercase()
                && curr.is_ascii_uppercase()
                && next_is_lower;
            let digit_boundary = prev.is_ascii_alphabetic() != curr.is_ascii_alphabetic();

            if camel_boundary || acronym_boundary || digit_boundary {
                let sub: String = chars[start..i].iter().collect();
                if !sub.is_empty() {
                    out.push(sub.to_lowercase());
                }
                start = i;
            }
        }
        if start > 0 {
            let tail: String = chars[start..].iter().collect();
            if !tail.is_empty() {
                out.push(tail.to_lowercase());
            }
        } else if ident.contains('_') {
            out.push(part.to_lowercase());
        }
    }
    out
}

/// Collect concatenated compound tokens for adjacent ASCII words separated by spaces, `-`, or `_`
/// (e.g. `"Spring Boot"` -> `"springboot"`, `"spring-mvc"` -> `"springmvc"`).
fn collect_ascii_compounds(text: &str, out: &mut Vec<String>) {
    let mut run_words: Vec<String> = Vec::new();
    let mut cur = String::new();

    let flush_run = |words: &mut Vec<String>, dest: &mut Vec<String>| {
        if words.len() >= 2 {
            for pair in words.windows(2) {
                dest.push(format!("{}{}", pair[0], pair[1]));
            }
            if words.len() > 2 && words.len() <= 5 {
                dest.push(words.join(""));
            }
        }
        words.clear();
    };

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch.to_ascii_lowercase());
        } else if matches!(ch, ' ' | '-' | '_') {
            if !cur.is_empty() {
                run_words.push(std::mem::take(&mut cur));
            }
        } else {
            if !cur.is_empty() {
                run_words.push(std::mem::take(&mut cur));
            }
            flush_run(&mut run_words, out);
        }
    }
    if !cur.is_empty() {
        run_words.push(cur);
    }
    flush_run(&mut run_words, out);
}

/// Tokenize both the Vault-relative file `path` (e.g. `notes/SpringSecurity.md`) and parsed `title`
/// for the high-weight FTS5 `title_tokens` column:
/// - Indexes full filename, folder segments, `.md` extension, and parsed `# H1` / frontmatter title.
/// - Emits CamelCase/underscore subwords (`SpringSecurity` -> `spring`, `security`) so space-separated
///   or suffix queries (`Spring Security`, `Security`) match CamelCase filenames.
/// - Emits joined ASCII compounds (`Spring Boot` -> `springboot`, `spring-mvc` -> `springmvc`)
///   so camel/unspaced queries match spaced or hyphenated filenames.
pub fn tokenize_title_and_path(path: &str, title: &str) -> String {
    let combined = format!("{} {}", path, title);
    let base = tokenize_for_fts(&combined);
    let mut extra: Vec<String> = Vec::new();

    let mut ascii_buf = String::new();
    for ch in combined.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            ascii_buf.push(ch);
        } else if !ascii_buf.is_empty() {
            extra.extend(split_ascii_subwords(&ascii_buf));
            ascii_buf.clear();
        }
    }
    if !ascii_buf.is_empty() {
        extra.extend(split_ascii_subwords(&ascii_buf));
    }

    let file_name = path.rsplit('/').next().unwrap_or(path);
    let stem = file_name
        .strip_suffix(".md")
        .or_else(|| file_name.strip_suffix(".MD"))
        .unwrap_or(file_name);
    collect_ascii_compounds(stem, &mut extra);
    collect_ascii_compounds(title, &mut extra);

    let mut seen: HashSet<String> = base.split_whitespace().map(|s| s.to_string()).collect();
    let mut all_tokens: Vec<String> = if base.is_empty() {
        Vec::new()
    } else {
        vec![base]
    };
    for tok in extra {
        if !tok.is_empty() && seen.insert(tok.clone()) {
            all_tokens.push(tok);
        }
    }

    all_tokens.join(" ")
}

/// Build an FTS5 `MATCH` query string from raw user input.
/// ASCII tokens get prefix matching (`"token"*`), CJK runs become quoted 2-grams
/// (or 1-gram for single-char CJK queries) joined by `AND`.
pub fn build_fts_query(raw_query: &str) -> Option<String> {
    let mut clauses: Vec<String> = Vec::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            let clean = buf.to_lowercase();
            out.push(format!("\"{}\"*", clean));
            buf.clear();
        }
    };

    let flush_cjk = |buf: &mut Vec<char>, out: &mut Vec<String>| {
        if buf.is_empty() {
            return;
        }
        if buf.len() == 1 {
            out.push(format!("\"{}\"", buf[0]));
        } else {
            for pair in buf.windows(2) {
                let mut gram = String::with_capacity(8);
                gram.push(pair[0]);
                gram.push(pair[1]);
                out.push(format!("\"{}\"", gram));
            }
        }
        buf.clear();
    };

    for ch in raw_query.chars() {
        if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut clauses);
            cjk_buf.push(ch);
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            flush_cjk(&mut cjk_buf, &mut clauses);
            ascii_buf.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut clauses);
            flush_cjk(&mut cjk_buf, &mut clauses);
        }
    }

    flush_ascii(&mut ascii_buf, &mut clauses);
    flush_cjk(&mut cjk_buf, &mut clauses);

    if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_mixed_cjk_and_ascii_and_single_chars() {
        let out = tokenize_for_fts("Tauri v2 Local-First 三方合并");
        assert!(out.contains("tauri"));
        assert!(out.contains("v2"));
        assert!(out.contains("local"));
        assert!(out.contains("first"));
        assert!(out.contains("三方"));
        assert!(out.contains("方合"));
        assert!(out.contains("合并"));
        // Single characters from 4-char CJK phrase must also be searchable
        assert!(out.split_whitespace().any(|t| t == "三"));
        assert!(out.split_whitespace().any(|t| t == "并"));
    }

    #[test]
    fn handles_single_and_two_char_cjk() {
        assert_eq!(tokenize_for_fts("树"), "树");
        let two = tokenize_for_fts("同步");
        assert!(two.contains("同步"));
        assert!(two.contains("同"));
        assert!(two.contains("步"));
    }

    #[test]
    fn builds_fts_query_safely_with_hyphens() {
        let q = build_fts_query("Local-First 同步").unwrap();
        assert_eq!(q, "\"local\"* AND \"first\"* AND \"同步\"");
        assert!(build_fts_query("   ").is_none());
    }

    #[test]
    fn tokenizes_filename_camelcase_and_compounds_for_title_column() {
        let tokens = tokenize_title_and_path(
            "backend/SpringSecurity.md",
            "Spring Security OAuth2.0认证授权",
        );
        let set: HashSet<&str> = tokens.split_whitespace().collect();
        assert!(set.contains("backend"));
        assert!(set.contains("springsecurity"));
        assert!(set.contains("spring"));
        assert!(set.contains("security"));
        assert!(set.contains("md"));
        assert!(set.contains("oauth"));

        let spaced = tokenize_title_and_path("Spring Boot编程思想.md", "Spring Boot编程思想");
        assert!(spaced.split_whitespace().any(|t| t == "springboot"));

        let cloud = tokenize_title_and_path("SpringCloud.md", "设置 hystrix 超时时间");
        let cloud_set: HashSet<&str> = cloud.split_whitespace().collect();
        assert!(cloud_set.contains("springcloud"));
        assert!(cloud_set.contains("spring"));
        assert!(cloud_set.contains("cloud"));
        assert!(cloud_set.contains("md"));
    }
}
