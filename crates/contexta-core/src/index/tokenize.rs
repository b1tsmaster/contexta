use std::collections::HashSet;
use std::fs;
use std::sync::{OnceLock, RwLock};

use jieba_rs::Jieba;
use xxhash_rust::xxh3::xxh3_64;

use crate::paths::Home;

const CJK_STOPWORDS: &[&str] = &[
    "的", "了", "和", "是", "在", "与", "及", "或", "也", "就", "都", "而", "着", "过", "把", "被",
    "让", "给", "对", "向", "从", "到", "于", "为", "以", "之", "其", "这", "那", "个", "不", "很",
    "但", "并", "且", "等",
];

static JIEBA: OnceLock<RwLock<Jieba>> = OnceLock::new();
static CURRENT_DICT_HASH: OnceLock<RwLock<u64>> = OnceLock::new();

fn jieba_lock() -> &'static RwLock<Jieba> {
    JIEBA.get_or_init(|| RwLock::new(Jieba::new()))
}

fn dict_hash_lock() -> &'static RwLock<u64> {
    CURRENT_DICT_HASH.get_or_init(|| RwLock::new(0))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryToken {
    pub text: String,
    pub is_last_ascii: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Tokenizer;

impl Tokenizer {
    pub fn new() -> Self {
        Self
    }

    /// Normalize full-width ASCII/space to half-width and lowercase.
    pub fn normalize(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            let c = match ch as u32 {
                0xFF01..=0xFF5E => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
                0x3000 => ' ',
                _ => ch,
            };
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
        out
    }

    /// Tokenize text for FTS5 indexing: returns space-separated tokens.
    pub fn index_text(&self, text: &str) -> String {
        let tokens = self.tokenize_internal(text, false);
        tokens.into_iter().map(|(t, _)| t).collect::<Vec<_>>().join(" ")
    }

    /// Tokenize query for FTS5 MATCH: returns deduplicated tokens with `is_last_ascii` set on the last ASCII token.
    pub fn query_tokens(&self, query: &str) -> Vec<QueryToken> {
        let raw = self.tokenize_internal(query, true);
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        for (tok, is_ascii) in raw {
            if tok.is_empty() {
                continue;
            }
            if seen.insert(tok.clone()) {
                dedup.push((tok, is_ascii));
            }
        }
        let last_ascii_idx = dedup.iter().rposition(|(_, is_ascii)| *is_ascii);
        dedup
            .into_iter()
            .enumerate()
            .map(|(i, (text, _))| QueryToken {
                text,
                is_last_ascii: Some(i) == last_ascii_idx,
            })
            .collect()
    }

    /// Split an identifier into lowercase words (snake_case, camelCase, PascalCase, digits).
    pub fn split_identifier(ident: &str) -> Vec<String> {
        let mut parts = Vec::new();
        let chars: Vec<char> = ident.chars().collect();
        let mut buf = String::new();

        let flush = |b: &mut String, out: &mut Vec<String>| {
            if b.is_empty() {
                return;
            }
            let lower = b.to_lowercase();
            // Drop single-char ASCII fragments except digits.
            if lower.len() > 1 || lower.chars().all(|c| c.is_ascii_digit()) {
                out.push(lower);
            }
            b.clear();
        };

        for i in 0..chars.len() {
            let c = chars[i];
            if c == '_' || !c.is_ascii_alphanumeric() {
                flush(&mut buf, &mut parts);
                continue;
            }
            if !buf.is_empty() {
                let prev = chars[i - 1];
                let next = chars.get(i + 1).copied();
                let boundary = (prev.is_ascii_lowercase() && c.is_ascii_uppercase())
                    || (prev.is_ascii_digit() != c.is_ascii_digit())
                    || (prev.is_ascii_uppercase()
                        && c.is_ascii_uppercase()
                        && next.map(|n| n.is_ascii_lowercase()).unwrap_or(false));
                if boundary {
                    flush(&mut buf, &mut parts);
                }
            }
            buf.push(c);
        }
        flush(&mut buf, &mut parts);
        parts
    }

    /// Returns space-separated words extracted from an identifier (for `symbol_fts.words`).
    pub fn identifier_words(ident: &str) -> String {
        Self::split_identifier(ident).join(" ")
    }

    fn tokenize_internal(&self, text: &str, dedup_preserve_order: bool) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        let mut cjk_buf = String::new();
        let mut ascii_buf = String::new();

        let flush_cjk = |buf: &mut String, out: &mut Vec<(String, bool)>| {
            if buf.is_empty() {
                return;
            }
            let seg = buf.to_lowercase();
            let guard = jieba_lock().read().unwrap_or_else(|e| e.into_inner());
            for word in guard.cut_for_search(&seg, true) {
                let w = word.word.trim();
                if w.is_empty() {
                    continue;
                }
                if is_cjk_stopword(w) {
                    continue;
                }
                // Skip pure punctuation inside CJK run
                if w.chars().all(|c| !c.is_alphanumeric() && !is_cjk_char(c)) {
                    continue;
                }
                out.push((w.to_string(), false));
            }
            buf.clear();
        };

        let flush_ascii = |buf: &mut String, out: &mut Vec<(String, bool)>| {
            if buf.is_empty() {
                return;
            }
            // Emit full normalized form first, then split parts.
            let full = buf.to_lowercase();
            if full.len() > 1 || full.chars().all(|c| c.is_ascii_digit()) {
                out.push((full.clone(), true));
            }
            let parts = Self::split_identifier(buf);
            for p in parts {
                if p != full {
                    out.push((p, true));
                }
            }
            buf.clear();
        };

        for ch in text.chars() {
            // Normalize full-width ASCII/space on the fly while preserving ASCII case for camelCase splitting!
            let c = match ch as u32 {
                0xFF01..=0xFF5E => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
                0x3000 => ' ',
                _ => ch,
            };
            if is_cjk_char(c) {
                flush_ascii(&mut ascii_buf, &mut out);
                cjk_buf.push(c);
            } else if c.is_ascii_alphanumeric() || c == '_' {
                flush_cjk(&mut cjk_buf, &mut out);
                ascii_buf.push(c);
            } else {
                flush_cjk(&mut cjk_buf, &mut out);
                flush_ascii(&mut ascii_buf, &mut out);
            }
        }
        flush_cjk(&mut cjk_buf, &mut out);
        flush_ascii(&mut ascii_buf, &mut out);

        if dedup_preserve_order {
            let mut seen = HashSet::new();
            out.retain(|(t, _)| seen.insert(t.clone()));
        }
        out
    }
}

pub fn is_cjk_char(ch: char) -> bool {
    let u = ch as u32;
    matches!(
        u,
        0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FFFF | 0x3040..=0x30FF
    )
}

pub fn contains_cjk(s: &str) -> bool {
    s.chars().any(is_cjk_char)
}

fn is_cjk_stopword(word: &str) -> bool {
    CJK_STOPWORDS.contains(&word)
}

/// Compute hash of custom dictionary terms + optional user dict file contents.
pub fn compute_dict_hash(home: &Home, cjk_terms: &[String]) -> u64 {
    let mut words: Vec<String> = cjk_terms
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty() && contains_cjk(s))
        .collect();
    words.sort();
    words.dedup();

    let mut payload = words.join("\n");
    let user_dict = home.user_dict_path();
    if let Ok(content) = fs::read_to_string(&user_dict) {
        payload.push_str("\n__USER_DICT__\n");
        payload.push_str(&content);
    }
    xxh3_64(payload.as_bytes())
}

/// Reload project terms and optional `~/.contexta/dict.txt` into the global Jieba instance.
/// Returns the computed `dict_hash`.
pub fn reload_dict(home: &Home, cjk_terms: &[String]) -> u64 {
    let hash = compute_dict_hash(home, cjk_terms);
    let current = *dict_hash_lock().read().unwrap_or_else(|e| e.into_inner());
    if current == hash && hash != 0 {
        return hash;
    }

    let mut fresh = Jieba::new();

    // Load user dict if present
    let user_dict = home.user_dict_path();
    if let Ok(content) = fs::read_to_string(&user_dict) {
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            let Some(&word) = parts.first() else {
                continue;
            };
            let freq = parts.get(1).and_then(|s| s.parse::<usize>().ok());
            let tag = parts.get(2).copied();
            fresh.add_word(word, freq, tag);
        }
    }

    // Add project CJK terms
    let mut sorted: Vec<String> = cjk_terms
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty() && contains_cjk(s))
        .collect();
    sorted.sort();
    sorted.dedup();
    for term in &sorted {
        let freq = fresh.suggest_freq(term).max(500);
        fresh.add_word(term, Some(freq), None);
    }

    *jieba_lock().write().unwrap_or_else(|e| e.into_inner()) = fresh;
    *dict_hash_lock().write().unwrap_or_else(|e| e.into_inner()) = hash;
    hash
}

/// Build an FTS5 MATCH query string safely (escaping quotes and operators).
pub fn build_fts_query(tokens: &[QueryToken], use_or: bool) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    let sep = if use_or { " OR " } else { " AND " };
    let parts: Vec<String> = tokens
        .iter()
        .map(|tok| {
            let escaped = tok.text.replace('"', "\"\"");
            if tok.is_last_ascii && tok.text.len() >= 2 {
                format!("\"{escaped}\"*")
            } else {
                format!("\"{escaped}\"")
            }
        })
        .collect();
    Some(parts.join(sep))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn splits_identifiers_and_normalizes_fullwidth() {
        let tok = Tokenizer::new();
        let idx = tok.index_text("resolveCtxUri HTTPServer2 ａｂｃ");
        assert!(idx.contains("resolvectxuri"));
        assert!(idx.contains("resolve"));
        assert!(idx.contains("ctx"));
        assert!(idx.contains("uri"));
        assert!(idx.contains("http"));
        assert!(idx.contains("server"));
        assert!(idx.contains("2"));
        assert!(idx.contains("abc"));
    }

    #[test]
    fn cjk_two_char_and_custom_dict() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        std::fs::create_dir_all(&home.root).unwrap();

        let tok = Tokenizer::new();
        let before = tok.query_tokens("索引");
        assert!(before.iter().any(|t| t.text == "索引"));

        reload_dict(&home, &["知识墙".to_string()]);
        let after = tok.index_text("查看知识墙组件");
        assert!(after.contains("知识墙"), "expected 知识墙 in {after}");
    }
}
