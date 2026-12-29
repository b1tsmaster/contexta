use std::collections::HashSet;
use std::path::Path;

use serde::Serialize;

use crate::error::Result;
use crate::paths::Home;
use crate::registry::Registry;
use crate::store::{Scope, Store};
use crate::uri::Uri;

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub uri: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub snippet: String,
    pub score: u32,
}

/// Tokenize query by whitespace/punctuation + 2-grams for contiguous CJK runs.
pub fn tokenize(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut seen = HashSet::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        if !buf.is_empty() {
            let tok = buf.to_lowercase();
            if seen.insert(tok.clone()) {
                out.push(tok);
            }
            buf.clear();
        }
    };

    let flush_cjk = |buf: &mut Vec<char>, out: &mut Vec<String>, seen: &mut HashSet<String>| {
        if buf.len() == 1 {
            let s: String = buf.iter().collect();
            if seen.insert(s.clone()) {
                out.push(s);
            }
        } else if buf.len() >= 2 {
            // Also keep full run if short
            if buf.len() <= 4 {
                let full: String = buf.iter().collect();
                if seen.insert(full.clone()) {
                    out.push(full);
                }
            }
            for w in buf.windows(2) {
                let bg: String = w.iter().collect();
                if seen.insert(bg.clone()) {
                    out.push(bg);
                }
            }
        }
        buf.clear();
    };

    for ch in query.chars() {
        if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut tokens, &mut seen);
            cjk_buf.push(ch);
        } else if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            flush_cjk(&mut cjk_buf, &mut tokens, &mut seen);
            ascii_buf.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens, &mut seen);
            flush_cjk(&mut cjk_buf, &mut tokens, &mut seen);
        }
    }
    flush_ascii(&mut ascii_buf, &mut tokens, &mut seen);
    flush_cjk(&mut cjk_buf, &mut tokens, &mut seen);
    tokens
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

pub fn search_docs(
    home: &Home,
    reg: &Registry,
    query: &str,
    scopes: &[String],
    cwd: Option<&Path>,
    limit: usize,
) -> Result<Vec<SearchHit>> {
    let tokens = tokenize(query);
    if tokens.is_empty() {
        return Ok(Vec::new());
    }

    let store = Store::new(home, reg);
    let target_scopes = resolve_scopes(reg, scopes, cwd);
    let mut visited_uris = HashSet::new();
    let mut hits = Vec::new();

    for scope in target_scopes {
        let Ok(metas) = store.list(scope, false) else {
            continue;
        };
        for meta in metas {
            if !visited_uris.insert(meta.uri.clone()) {
                continue;
            }
            let Ok(uri) = Uri::parse(&meta.uri) else {
                continue;
            };
            let Ok(doc) = store.read(&uri) else {
                continue;
            };

            let title_l = doc.meta.title.to_lowercase();
            let terms_l = doc.meta.terms.join(" ").to_lowercase();
            let tags_l = doc.meta.tags.join(" ").to_lowercase();
            let summary_l = doc.meta.summary.as_deref().unwrap_or("").to_lowercase();
            let body_l = doc.body.to_lowercase();

            let mut score = 0u32;
            let mut first_match: Option<usize> = None;

            for tok in &tokens {
                if title_l.contains(tok) {
                    score += 5;
                }
                if terms_l.contains(tok) || tags_l.contains(tok) {
                    score += 4;
                }
                if summary_l.contains(tok) {
                    score += 3;
                }
                let mut count = 0u32;
                let mut start = 0usize;
                while let Some(pos) = body_l[start..].find(tok) {
                    let abs = start + pos;
                    if first_match.is_none() {
                        first_match = Some(abs);
                    }
                    count += 1;
                    if count >= 5 {
                        break;
                    }
                    start = abs + tok.len();
                }
                score += count;
            }

            if score > 0 {
                let snippet = build_snippet(&doc.body, first_match);
                hits.push(SearchHit {
                    uri: doc.meta.uri,
                    title: doc.meta.title,
                    summary: doc.meta.summary,
                    snippet,
                    score,
                });
            }
        }
    }

    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.uri.cmp(&b.uri)));
    hits.truncate(limit.min(50));
    Ok(hits)
}

fn resolve_scopes(reg: &Registry, scopes: &[String], cwd: Option<&Path>) -> Vec<Scope> {
    let want_all = scopes.iter().any(|s| s == "all");
    let mut out = Vec::new();
    let cwd_ctx = cwd.and_then(|p| reg.resolve_cwd(p).ok());

    if want_all {
        out.push(Scope::Foundation);
        for p in &reg.projects {
            out.push(Scope::Project(p.slug.clone()));
        }
        for r in &reg.repos {
            out.push(Scope::Repo(r.id.clone()));
        }
        return out;
    }

    let list = if scopes.is_empty() {
        vec!["repo".to_string(), "project".to_string(), "foundation".to_string()]
    } else {
        scopes.to_vec()
    };

    for s in list {
        match s.as_str() {
            "foundation" => out.push(Scope::Foundation),
            "repo" => {
                if let Some(ref ctx) = cwd_ctx {
                    out.push(Scope::Repo(ctx.repo.id.clone()));
                }
            }
            "project" => {
                if let Some(ref ctx) = cwd_ctx {
                    for p in &ctx.projects {
                        out.push(Scope::Project(p.slug.clone()));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

pub fn make_snippet(body: &str, match_byte_pos: Option<usize>) -> String {
    let chars: Vec<char> = body.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    let center = match match_byte_pos {
        Some(b) => body[..b.min(body.len())].chars().count(),
        None => 0,
    };
    let start = center.saturating_sub(80);
    let end = (center + 80).min(chars.len());
    let s: String = chars[start..end].iter().collect();
    s.replace('\n', " ").trim().to_string()
}

pub fn make_snippet_for_tokens(body: &str, tokens: &[String]) -> String {
    let body_l = body.to_lowercase();
    let mut first_match: Option<usize> = None;
    for tok in tokens {
        if tok.is_empty() {
            continue;
        }
        if let Some(pos) = body_l.find(&tok.to_lowercase()) {
            first_match = Some(match first_match {
                Some(prev) => prev.min(pos),
                None => pos,
            });
        }
    }
    make_snippet(body, first_match)
}

fn build_snippet(body: &str, match_byte_pos: Option<usize>) -> String {
    make_snippet(body, match_byte_pos)
}

pub fn resolve_scope_list(reg: &Registry, scopes: &[String], cwd: Option<&Path>) -> Vec<Scope> {
    resolve_scopes(reg, scopes, cwd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::WriteInput;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn title_ranks_above_body_and_cjk_matches() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();
        let repo_dir = tmp.path().join("demo");
        fs::create_dir_all(repo_dir.join(".git")).unwrap();
        Registry::add_repo(&home, &repo_dir, None).unwrap();
        let reg = Registry::load(&home).unwrap();
        let store = Store::new(&home, &reg);

        store
            .write(
                &Uri::parse("ctxa://repo/demo/knowledge/a.md").unwrap(),
                WriteInput {
                    title: "其他文档".into(),
                    content: "这里提到一次进程管理机制。".into(),
                    author: "test".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .write(
                &Uri::parse("ctxa://repo/demo/knowledge/b.md").unwrap(),
                WriteInput {
                    title: "进程管理设计".into(),
                    content: "说明细节。".into(),
                    author: "test".into(),
                    ..Default::default()
                },
            )
            .unwrap();

        let hits = search_docs(&home, &reg, "进程管理", &["all".into()], None, 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].uri, "ctxa://repo/demo/knowledge/b.md");
    }
}
