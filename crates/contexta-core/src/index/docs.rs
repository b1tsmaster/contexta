use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use xxhash_rust::xxh3::xxh3_64;

use crate::doc::Doc;
use crate::error::Result;
use crate::index::db::TOKENIZER_VERSION;
use crate::index::tokenize::{reload_dict, Tokenizer};
use crate::index::IndexHandle;
use crate::paths::Home;
use crate::registry::Registry;
use crate::store::Store;
use crate::uri::Uri;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedMention {
    pub rel: String, // related | links_to | replaced_by | code_ref | mentions | describes
    pub target: String,
    pub repo_hint: Option<String>,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedTerm {
    pub term: String,
    pub label: String,
    pub source: String, // frontmatter | glossary | tech_stack
}

#[derive(Debug, Clone)]
pub struct ExtractedDoc {
    pub mentions: Vec<ExtractedMention>,
    pub terms: Vec<ExtractedTerm>,
    pub fts_title: String,
    pub fts_terms: String,
    pub fts_summary: String,
    pub fts_body: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocIndexStats {
    pub indexed: usize,
    pub skipped: usize,
    pub deleted: usize,
}

const CODE_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "pyi", "go", "java", "c", "h", "cc", "cpp",
    "cxx", "hpp", "hh", "hxx",
];

pub fn extract_doc(doc: &Doc, tok: &Tokenizer) -> ExtractedDoc {
    let mut mentions = Vec::new();
    let mut terms = Vec::new();
    let mut seen_terms = HashSet::new();

    // 1. frontmatter related
    for rel in &doc.meta.related {
        let t = rel.trim();
        if !t.is_empty() {
            mentions.push(ExtractedMention {
                rel: "related".to_string(),
                target: t.to_string(),
                repo_hint: None,
                line: None,
            });
        }
    }

    // 2. frontmatter replaced_by
    if let Some(ref rb) = doc.meta.replaced_by {
        let t = rb.trim();
        if !t.is_empty() {
            mentions.push(ExtractedMention {
                rel: "replaced_by".to_string(),
                target: t.to_string(),
                repo_hint: None,
                line: None,
            });
        }
    }

    // 3. frontmatter code_refs
    for cr in &doc.meta.code_refs {
        let t = cr.trim();
        if t.is_empty() {
            continue;
        }
        let (repo_hint, target) = split_repo_hint(t);
        mentions.push(ExtractedMention {
            rel: "code_ref".to_string(),
            target: target.to_string(),
            repo_hint,
            line: None,
        });
    }

    // 4. frontmatter terms
    for raw_t in &doc.meta.terms {
        push_term(&mut terms, &mut seen_terms, raw_t, "frontmatter");
    }

    // 5. Scan body line by line (track fenced code blocks)
    let mut in_fence = false;
    let mut fence_char = '`';
    let mut fence_len = 0usize;
    let mut fence_lines_kept = 0usize;
    let mut fts_body_buf = String::new();
    let mut seen_inline_mentions = HashSet::new();

    let is_structure = doc.meta.kind == "structure";
    let is_glossary = doc.meta.kind == "glossary";
    let is_tech_stack = doc.meta.kind == "tech-stack";

    for (idx, line) in doc.body.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let trimmed = line.trim_start();

        // Check fence toggle
        if let Some((fc, fl)) = parse_fence_open(trimmed) {
            if !in_fence {
                in_fence = true;
                fence_char = fc;
                fence_len = fl;
                fence_lines_kept = 0;
                continue;
            } else if fc == fence_char && fl >= fence_len && trimmed[fl..].trim().is_empty() {
                in_fence = false;
                continue;
            }
        }

        if in_fence {
            if fence_lines_kept < 20 {
                fts_body_buf.push_str(line);
                fts_body_buf.push('\n');
                fence_lines_kept += 1;
            }
            if is_structure {
                if let Some(p) = extract_structure_tree_path(line) {
                    let key = ("describes", p.clone());
                    if seen_inline_mentions.insert(key) {
                        mentions.push(ExtractedMention {
                            rel: "describes".to_string(),
                            target: p,
                            repo_hint: None,
                            line: Some(line_no),
                        });
                    }
                }
            }
            continue;
        }

        // Outside code fence: strip HTML comments for FTS body
        let cleaned_for_fts = strip_html_comments(line);
        fts_body_buf.push_str(&cleaned_for_fts);
        fts_body_buf.push('\n');

        // Extract ctxa:// links
        for uri_str in extract_ctx_uris(line) {
            mentions.push(ExtractedMention {
                rel: "links_to".to_string(),
                target: uri_str,
                repo_hint: None,
                line: Some(line_no),
            });
        }

        // Extract inline code mentions (`...`)
        for code in extract_inline_codes(line) {
            if let Some(norm) = classify_code_mention(&code) {
                let key = ("mentions", norm.clone());
                if seen_inline_mentions.insert(key) {
                    mentions.push(ExtractedMention {
                        rel: "mentions".to_string(),
                        target: norm,
                        repo_hint: None,
                        line: Some(line_no),
                    });
                }
            }
        }

        // Structure table first column
        if is_structure && trimmed.starts_with('|') {
            if let Some(col) = first_table_col(trimmed) {
                let cleaned = col.trim().trim_matches('`');
                if looks_like_code_path(cleaned) {
                    let p = strip_line_suffix(cleaned);
                    let key = ("describes", p.clone());
                    if seen_inline_mentions.insert(key) {
                        mentions.push(ExtractedMention {
                            rel: "describes".to_string(),
                            target: p,
                            repo_hint: None,
                            line: Some(line_no),
                        });
                    }
                }
            }
        }

        // Glossary H3 headings
        if is_glossary {
            if let Some(h3) = trimmed.strip_prefix("### ") {
                let label = h3.trim();
                if !label.is_empty() {
                    push_term(&mut terms, &mut seen_terms, label, "glossary");
                }
            }
        }

        // Tech-stack table first column
        if is_tech_stack && trimmed.starts_with('|') {
            if let Some(col) = first_table_col(trimmed) {
                let label = col.trim().trim_matches(['`', '*', ' ']);
                if !label.is_empty()
                    && label != "技术"
                    && !label.chars().all(|c| c == '-' || c == ':' || c == ' ')
                {
                    push_term(&mut terms, &mut seen_terms, label, "tech_stack");
                }
            }
        }
    }

    let mut terms_combined = doc.meta.terms.clone();
    terms_combined.extend(doc.meta.tags.iter().cloned());
    for t in &terms {
        if t.source != "frontmatter" {
            terms_combined.push(t.label.clone());
        }
    }

    ExtractedDoc {
        mentions,
        terms,
        fts_title: tok.index_text(&doc.meta.title),
        fts_terms: tok.index_text(&terms_combined.join(" ")),
        fts_summary: tok.index_text(doc.meta.summary.as_deref().unwrap_or("")),
        fts_body: tok.index_text(&fts_body_buf),
    }
}

fn push_term(
    out: &mut Vec<ExtractedTerm>,
    seen: &mut HashSet<(String, String)>,
    raw: &str,
    source: &str,
) {
    let label = raw.trim();
    if label.is_empty() {
        return;
    }
    let norm = label.to_lowercase();
    if seen.insert((norm.clone(), source.to_string())) {
        out.push(ExtractedTerm {
            term: norm,
            label: label.to_string(),
            source: source.to_string(),
        });
    }
}

/// Split optional `repo-id:<path>` prefix from a `code_refs` entry.
/// Does NOT split Windows drive letters (`C:\`) or `#symbol`.
fn split_repo_hint(entry: &str) -> (Option<String>, &str) {
    if let Some((prefix, rest)) = entry.split_once(':') {
        // Ignore Rust paths like `Foo::bar` or Windows drive letters `C:`
        if !rest.starts_with(':')
            && !prefix.is_empty()
            && prefix.len() > 1
            && !prefix.contains('/')
            && !prefix.contains('\\')
            && !prefix.contains('#')
            && prefix
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return (Some(prefix.to_string()), rest.trim());
        }
    }
    (None, entry)
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count >= 3 {
        Some((first, count))
    } else {
        None
    }
}

fn strip_html_comments(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn extract_ctx_uris(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(pos) = rest.find("ctxa://") {
        let sub = &rest[pos..];
        let end = sub
            .find(|c: char| {
                c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '`')
            })
            .unwrap_or(sub.len());
        let candidate = sub[..end].trim_end_matches(['.', ',', ';', '。', '，', '；']);
        if candidate.len() > "ctxa://".len() {
            out.push(candidate.to_string());
        }
        rest = &sub[end..];
    }
    out
}

fn extract_inline_codes(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            // Skip multi-backtick spans or handle single backtick
            let mut ticks = 0;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            if ticks == 1 {
                let start = i + 1;
                if let Some(rel_end) = line[start..].find('`') {
                    let content = line[start..start + rel_end].trim();
                    if !content.is_empty() {
                        out.push(content.to_string());
                    }
                    i = start + rel_end + 1;
                    continue;
                }
            }
            i += ticks;
        } else {
            i += 1;
        }
    }
    out
}

fn looks_like_code_path(s: &str) -> bool {
    if s.is_empty() || s.contains(char::is_whitespace) || s.starts_with("ctxa://") || s.starts_with("http") {
        return false;
    }
    let clean = strip_line_suffix(s);
    if clean.contains('/') && clean.ends_with('/') {
        return clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'));
    }
    let valid_chars = clean
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'));
    if !valid_chars {
        return false;
    }
    if let Some((_, ext)) = clean.rsplit_once('.') {
        return CODE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str());
    }
    false
}

fn strip_line_suffix(s: &str) -> String {
    if let Some((path, suffix)) = s.rsplit_once(':') {
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) && !path.is_empty() {
            return path.to_string();
        }
    }
    s.to_string()
}

fn classify_code_mention(code: &str) -> Option<String> {
    if code.is_empty() || code.contains(char::is_whitespace) || code.starts_with("ctxa://") || code.starts_with("http") {
        return None;
    }
    if looks_like_code_path(code) {
        return Some(strip_line_suffix(code));
    }

    // Symbol patterns
    let sym = code.strip_suffix("()").unwrap_or(code);
    if sym.is_empty() {
        return None;
    }

    // Qualified name: A::b, A.b, A#b (at least 2 segments, valid identifier chars)
    if sym.contains("::") || sym.contains('.') || sym.contains('#') {
        let valid = sym
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '#' | '/'));
        if !valid {
            return None;
        }
        // Ignore version numbers like 1.2.3
        if sym.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return None;
        }
        // Reject leading/trailing separators
        if sym.starts_with(['.', ':', '#']) || sym.ends_with(['.', ':', '#']) {
            return None;
        }
        return Some(sym.to_string());
    }

    // Single identifier patterns
    if !sym.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    if sym.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }

    // snake_case identifier containing '_' with len >= 5
    if sym.contains('_') && sym.len() >= 5 {
        return Some(sym.to_string());
    }

    // camelCase or PascalCase identifier with len >= 4
    if sym.len() >= 4 {
        let has_upper = sym.chars().any(|c| c.is_ascii_uppercase());
        let has_lower = sym.chars().any(|c| c.is_ascii_lowercase());
        if has_upper && has_lower {
            return Some(sym.to_string());
        }
    }

    // Function call form like foo()
    if code.ends_with("()") && sym.len() >= 3 {
        return Some(sym.to_string());
    }

    None
}

fn extract_structure_tree_path(line: &str) -> Option<String> {
    let trimmed = line
        .trim()
        .trim_start_matches(|c: char| matches!(c, '├' | '│' | '└' | '─' | ' ' | '\t' | '|' | '`'));
    if trimmed.is_empty() {
        return None;
    }
    let token = trimmed.split_whitespace().next()?;
    let clean = token.trim_matches('`');
    if clean.ends_with('/') || looks_like_code_path(clean) {
        if clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
        {
            return Some(clean.to_string());
        }
    }
    None
}

fn first_table_col(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('|')?;
    let (first, _) = rest.split_once('|')?;
    let t = first.trim();
    if t.is_empty() || t.chars().all(|c| c == '-' || c == ':' || c == ' ') {
        return None;
    }
    Some(t)
}

fn file_mtime_ns_and_size(path: &Path) -> (i64, i64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let size = meta.len() as i64;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    (mtime_ns, size)
}

fn uri_layer_scope(uri: &Uri) -> (&'static str, Option<&str>, Option<&str>) {
    match uri {
        Uri::Foundation { .. } => ("foundation", None, None),
        Uri::Project { slug, .. } => ("project", Some(slug.as_str()), None),
        Uri::Repo { id, .. } => ("repo", Some(id.as_str()), Some(id.as_str())),
    }
}

/// Incrementally update index entries for the specified document URIs.
pub fn on_doc_changed(idx: &IndexHandle, home: &Home, reg: &Registry, uris: &[Uri]) -> Result<()> {
    if idx.is_readonly() || uris.is_empty() {
        return Ok(());
    }
    let tok = Tokenizer::new();
    let mut dict_possibly_changed = false;

    for uri in uris {
        let uri_str = uri.to_string();
        let path_res = uri.to_path(home, reg);
        let path = match path_res {
            Ok(p) => p,
            Err(_) => {
                // Scope no longer exists -> remove node
                idx.with_writer(|db| {
                    db.execute_immediate(|conn| delete_doc_node(conn, &uri_str))
                })?;
                continue;
            }
        };

        if !path.exists() {
            idx.with_writer(|db| {
                db.execute_immediate(|conn| delete_doc_node(conn, &uri_str))
            })?;
            continue;
        }

        let (mtime_ns, size) = file_mtime_ns_and_size(&path);

        // Quick stat check
        let cached: Option<(i64, i64, i64, i64)> = idx.with_reader(|conn| {
            let row = conn
                .query_row(
                    "SELECT node_id, mtime_ns, size, hash FROM doc WHERE uri = ?1",
                    params![uri_str],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            Ok(row)
        })?;

        if let Some((_, c_mtime, c_size, _)) = cached {
            if c_mtime == mtime_ns && c_size == size {
                continue;
            }
        }

        let raw = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let hash = xxh3_64(raw.as_bytes()) as i64;

        if let Some((node_id, _, _, c_hash)) = cached {
            if c_hash == hash {
                idx.with_writer(|db| {
                    db.execute_immediate(|conn| {
                        conn.execute(
                            "UPDATE doc SET mtime_ns = ?1, size = ?2 WHERE node_id = ?3",
                            params![mtime_ns, size, node_id],
                        )?;
                        Ok(())
                    })
                })?;
                continue;
            }
        }

        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc");
        let default_gen = if matches!(uri, Uri::Foundation { .. }) {
            "foundation"
        } else {
            "project"
        };
        let mut doc = Doc::parse(&raw, fallback, default_gen);
        doc.meta.uri = uri_str.clone();
        doc.meta.path = path.to_string_lossy().to_string();

        let extracted = extract_doc(&doc, &tok);
        if extracted.terms.iter().any(|t| crate::index::tokenize::contains_cjk(&t.label)) {
            dict_possibly_changed = true;
        }
        let (layer, scope_id, repo_id) = uri_layer_scope(uri);

        idx.with_writer(|db| {
            db.execute_immediate(|conn| {
                let node_id = upsert_doc_tx(
                    conn,
                    &uri_str,
                    layer,
                    scope_id,
                    repo_id,
                    &doc,
                    mtime_ns,
                    size,
                    hash,
                    &extracted,
                )?;
                crate::index::resolve::resolve_doc_mentions_tx(conn, reg, node_id)?;
                // Also resolve any other doc's mention pointing to this URI
                crate::index::resolve::resolve_incoming_doc_mentions_tx(conn, reg, &uri_str)?;
                Ok(())
            })
        })?;
    }

    if dict_possibly_changed {
        let _ = sync_project_dict(idx, home, reg);
    }

    Ok(())
}

/// Best-effort hook that never fails the caller (e.g. `write_doc`, `resolve_todo`).
pub fn on_doc_changed_best_effort(
    idx: Option<&IndexHandle>,
    home: &Home,
    reg: &Registry,
    uris: &[Uri],
) {
    let Some(h) = idx else { return };
    if let Err(e) = on_doc_changed(h, home, reg, uris) {
        tracing::warn!("on_doc_changed failed (will reconcile later): {e}");
    }
}

/// Full document reindex across all scopes.
pub fn reindex_all_docs(
    idx: &IndexHandle,
    home: &Home,
    reg: &Registry,
) -> Result<DocIndexStats> {
    if idx.is_readonly() {
        return Ok(DocIndexStats::default());
    }
    let store = Store::new(home, reg);
    let all_uris = store.all_doc_uris();
    let live_set: HashSet<String> = all_uris.iter().map(|u| u.to_string()).collect();
    let tok = Tokenizer::new();

    let mut stats = DocIndexStats::default();

    // Remove deleted docs
    let existing_uris: Vec<String> = idx.with_reader(|conn| {
        let mut stmt = conn.prepare("SELECT uri FROM doc")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    })?;
    let to_delete: Vec<String> = existing_uris
        .into_iter()
        .filter(|u| !live_set.contains(u))
        .collect();
    if !to_delete.is_empty() {
        idx.with_writer(|db| {
            db.execute_immediate(|conn| {
                for u in &to_delete {
                    delete_doc_node(conn, u)?;
                }
                Ok(())
            })
        })?;
        stats.deleted = to_delete.len();
    }

    // Batch process docs (≤ 50 per transaction per §6.4)
    let mut batch = Vec::with_capacity(50);
    for uri in &all_uris {
        let Ok(path) = uri.to_path(home, reg) else {
            continue;
        };
        if !path.exists() {
            continue;
        }
        let uri_str = uri.to_string();
        let (mtime_ns, size) = file_mtime_ns_and_size(&path);

        let cached: Option<(i64, i64, i64, i64)> = idx.with_reader(|conn| {
            Ok(conn
                .query_row(
                    "SELECT node_id, mtime_ns, size, hash FROM doc WHERE uri = ?1",
                    params![uri_str],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?)
        })?;

        if let Some((_, cm, cs, _)) = cached {
            if cm == mtime_ns && cs == size {
                stats.skipped += 1;
                continue;
            }
        }

        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let hash = xxh3_64(raw.as_bytes()) as i64;
        if let Some((node_id, _, _, ch)) = cached {
            if ch == hash {
                let _ = idx.with_writer(|db| {
                    db.execute_immediate(|conn| {
                        conn.execute(
                            "UPDATE doc SET mtime_ns = ?1, size = ?2 WHERE node_id = ?3",
                            params![mtime_ns, size, node_id],
                        )?;
                        Ok(())
                    })
                });
                stats.skipped += 1;
                continue;
            }
        }

        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc");
        let default_gen = if matches!(uri, Uri::Foundation { .. }) {
            "foundation"
        } else {
            "project"
        };
        let mut doc = Doc::parse(&raw, fallback, default_gen);
        doc.meta.uri = uri_str.clone();
        doc.meta.path = path.to_string_lossy().to_string();
        let extracted = extract_doc(&doc, &tok);
        let (layer, scope_id, repo_id) = uri_layer_scope(uri);
        batch.push((
            uri_str,
            layer,
            scope_id.map(|s| s.to_string()),
            repo_id.map(|s| s.to_string()),
            doc,
            mtime_ns,
            size,
            hash,
            extracted,
        ));

        if batch.len() >= 50 {
            flush_doc_batch(idx, &mut batch)?;
            stats.indexed += 50;
        }
    }
    if !batch.is_empty() {
        let count = batch.len();
        flush_doc_batch(idx, &mut batch)?;
        stats.indexed += count;
    }

    // Resolve all doc mentions so forward links resolve cleanly
    if stats.indexed > 0 || stats.deleted > 0 {
        idx.with_writer(|db| {
            db.execute_immediate(|conn| {
                let doc_ids: Vec<i64> = {
                    let mut stmt = conn.prepare("SELECT node_id FROM doc")?;
                    let rows = stmt.query_map([], |r| r.get(0))?;
                    rows.filter_map(|r| r.ok()).collect()
                };
                for id in doc_ids {
                    crate::index::resolve::resolve_doc_mentions_tx(conn, reg, id)?;
                }
                Ok(())
            })
        })?;
    }

    // Sync project dictionary (rebuild FTS if custom dict hash changed)
    let _ = sync_project_dict(idx, home, reg);

    Ok(stats)
}

#[allow(clippy::type_complexity)]
fn flush_doc_batch(
    idx: &IndexHandle,
    batch: &mut Vec<(
        String,
        &'static str,
        Option<String>,
        Option<String>,
        Doc,
        i64,
        i64,
        i64,
        ExtractedDoc,
    )>,
) -> Result<()> {
    idx.with_writer(|db| {
        db.execute_immediate(|conn| {
            for (uri_str, layer, scope_id, repo_id, doc, mtime_ns, size, hash, extracted) in
                batch.iter()
            {
                upsert_doc_tx(
                    conn,
                    uri_str,
                    layer,
                    scope_id.as_deref(),
                    repo_id.as_deref(),
                    doc,
                    *mtime_ns,
                    *size,
                    *hash,
                    extracted,
                )?;
            }
            Ok(())
        })
    })?;
    batch.clear();
    Ok(())
}

/// Sync project CJK dictionary from `doc_term` and rebuild `doc_fts` if `dict_hash` or `tokenizer_version` changed.
pub fn sync_project_dict(idx: &IndexHandle, home: &Home, reg: &Registry) -> Result<bool> {
    if idx.is_readonly() {
        return Ok(false);
    }
    let terms: Vec<String> = idx.with_reader(|conn| {
        let mut stmt = conn.prepare("SELECT DISTINCT label FROM doc_term")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    })?;

    let new_hash = reload_dict(home, &terms);
    let new_hash_str = new_hash.to_string();
    let (old_hash, old_tok_ver): (Option<String>, Option<u32>) = idx.with_reader(|conn| {
        let h = conn
            .query_row("SELECT value FROM meta WHERE key = 'dict_hash'", [], |r| r.get(0))
            .optional()?;
        let tv = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'tokenizer_version'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| s.parse().ok());
        Ok((h, tv))
    })?;

    if old_hash.as_deref() == Some(&new_hash_str) && old_tok_ver == Some(TOKENIZER_VERSION) {
        return Ok(false);
    }

    rebuild_doc_fts(idx, home, reg, &new_hash_str)?;
    Ok(true)
}

pub fn rebuild_doc_fts(
    idx: &IndexHandle,
    home: &Home,
    reg: &Registry,
    dict_hash: &str,
) -> Result<()> {
    let docs: Vec<(i64, String, String)> = idx.with_reader(|conn| {
        let mut stmt = conn.prepare("SELECT node_id, uri, path FROM doc")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    })?;
    let tok = Tokenizer::new();
    let mut updates = Vec::with_capacity(docs.len());
    for (node_id, uri_str, path_str) in docs {
        let Ok(uri) = Uri::parse(&uri_str) else {
            continue;
        };
        let path = Path::new(&path_str);
        let Ok(raw) = fs::read_to_string(path) else {
            continue;
        };
        let fallback = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("doc");
        let default_gen = if matches!(uri, Uri::Foundation { .. }) {
            "foundation"
        } else {
            "project"
        };
        let mut doc = Doc::parse(&raw, fallback, default_gen);
        doc.meta.uri = uri_str;
        doc.meta.path = path_str;
        let extracted = extract_doc(&doc, &tok);
        updates.push((
            node_id,
            extracted.fts_title,
            extracted.fts_terms,
            extracted.fts_summary,
            extracted.fts_body,
        ));
    }

    let _ = (home, reg);
    idx.with_writer(|db| {
        db.execute_immediate(|conn| {
            conn.execute_batch("DELETE FROM doc_fts;")?;
            for (node_id, t, tm, s, b) in &updates {
                conn.execute(
                    "INSERT INTO doc_fts(rowid, title, terms, summary, body) VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![node_id, t, tm, s, b],
                )?;
            }
            conn.execute(
                "INSERT INTO meta(key, value) VALUES('dict_hash', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![dict_hash],
            )?;
            conn.execute(
                "INSERT INTO meta(key, value) VALUES('tokenizer_version', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![TOKENIZER_VERSION.to_string()],
            )?;
            Ok(())
        })
    })?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn upsert_doc_tx(
    conn: &Connection,
    uri_str: &str,
    layer: &str,
    scope_id: Option<&str>,
    repo_id: Option<&str>,
    doc: &Doc,
    mtime_ns: i64,
    size: i64,
    hash: i64,
    extracted: &ExtractedDoc,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO node(key, kind, repo_id, name, updated)
         VALUES(?1, 'doc', ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           repo_id = excluded.repo_id,
           name = excluded.name,
           updated = excluded.updated",
        params![uri_str, repo_id, doc.meta.title, doc.meta.updated],
    )?;
    let node_id: i64 =
        conn.query_row("SELECT id FROM node WHERE key = ?1", params![uri_str], |r| {
            r.get(0)
        })?;

    conn.execute(
        "INSERT INTO doc(
           node_id, uri, layer, scope_id, path, title, kind, summary, status,
           generality, author, created, updated, mtime_ns, size, hash
         ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT(node_id) DO UPDATE SET
           layer = excluded.layer,
           scope_id = excluded.scope_id,
           path = excluded.path,
           title = excluded.title,
           kind = excluded.kind,
           summary = excluded.summary,
           status = excluded.status,
           generality = excluded.generality,
           author = excluded.author,
           created = excluded.created,
           updated = excluded.updated,
           mtime_ns = excluded.mtime_ns,
           size = excluded.size,
           hash = excluded.hash",
        params![
            node_id,
            uri_str,
            layer,
            scope_id,
            doc.meta.path,
            doc.meta.title,
            doc.meta.kind,
            doc.meta.summary,
            doc.meta.status,
            doc.meta.generality,
            doc.meta.author,
            doc.meta.created,
            doc.meta.updated,
            mtime_ns,
            size,
            hash
        ],
    )?;

    // Replace doc_term
    conn.execute("DELETE FROM doc_term WHERE doc_id = ?1", params![node_id])?;
    {
        let mut stmt = conn.prepare_cached(
            "INSERT OR IGNORE INTO doc_term(doc_id, term, label, source) VALUES(?1, ?2, ?3, ?4)",
        )?;
        for t in &extracted.terms {
            stmt.execute(params![node_id, t.term, t.label, t.source])?;
        }
    }

    // Replace doc_mention (and delete old outgoing doc edges)
    conn.execute("DELETE FROM doc_mention WHERE doc_id = ?1", params![node_id])?;
    conn.execute(
        "DELETE FROM edge WHERE src = ?1 AND rel IN ('related', 'links_to', 'replaced_by', 'code_ref', 'mentions', 'describes')",
        params![node_id],
    )?;
    {
        let mut stmt = conn.prepare_cached(
            "INSERT INTO doc_mention(doc_id, rel, target, repo_hint, line) VALUES(?1, ?2, ?3, ?4, ?5)",
        )?;
        for m in &extracted.mentions {
            stmt.execute(params![node_id, m.rel, m.target, m.repo_hint, m.line])?;
        }
    }

    // Update FTS5 contentless row (delete then insert for safety across versions)
    conn.execute("DELETE FROM doc_fts WHERE rowid = ?1", params![node_id])?;
    conn.execute(
        "INSERT INTO doc_fts(rowid, title, terms, summary, body) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![
            node_id,
            extracted.fts_title,
            extracted.fts_terms,
            extracted.fts_summary,
            extracted.fts_body
        ],
    )?;

    Ok(node_id)
}

fn delete_doc_node(conn: &Connection, uri_str: &str) -> Result<()> {
    let node_id: Option<i64> = conn
        .query_row(
            "SELECT id FROM node WHERE key = ?1 AND kind = 'doc'",
            params![uri_str],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = node_id {
        conn.execute("DELETE FROM doc_fts WHERE rowid = ?1", params![id])?;
        conn.execute("DELETE FROM node WHERE id = ?1", params![id])?;
    }
    Ok(())
}
