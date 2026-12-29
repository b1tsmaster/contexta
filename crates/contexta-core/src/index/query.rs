use std::collections::HashSet;
use std::fs;
use std::path::Path;

use rusqlite::{params, types::Value as SqlValue, Connection};
use serde::Serialize;

use crate::error::Result;
use crate::index::tokenize::{build_fts_query, Tokenizer};
use crate::index::IndexHandle;
use crate::registry::Registry;
use crate::search::{make_snippet_for_tokens, resolve_scope_list, SearchHit};
use crate::store::Scope;
use crate::uri::Uri;

#[derive(Debug, Clone)]
pub enum Target {
    Doc(Uri),
    Code {
        repo_id: String,
        path: String,
        symbol: Option<String>,
    },
    Key(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Out,
    In,
    Both,
}

impl Direction {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "out" => Direction::Out,
            "in" => Direction::In,
            _ => Direction::Both,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NeighborQuery {
    pub target: Target,
    pub direction: Direction,
    pub rels: Option<Vec<String>>,
    pub depth: u8,
    pub min_confidence: f32,
    pub limit: usize,
}

impl Default for NeighborQuery {
    fn default() -> Self {
        Self {
            target: Target::Key(String::new()),
            direction: Direction::Both,
            rels: None,
            depth: 1,
            min_confidence: 0.4,
            limit: 50,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedNode {
    pub key: String,
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub via: Vec<String>,
    pub depth: u8,
    pub score: f32,
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolHit {
    pub key: String,
    pub name: String,
    pub qualname: String,
    pub kind: String,
    pub repo_id: String,
    pub path: String,
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_comment: Option<String>,
    pub exported: bool,
    pub doc_mentions: i64,
}

#[derive(Debug, Clone)]
pub struct SearchScope {
    pub scopes: Vec<Scope>,
}

impl SearchScope {
    pub fn all() -> Self {
        Self { scopes: Vec::new() }
    }

    pub fn from_registry(reg: &Registry, scopes: &[String], cwd: Option<&Path>) -> Self {
        Self {
            scopes: resolve_scope_list(reg, scopes, cwd),
        }
    }

    pub fn repo_ids(&self, reg: &Registry) -> Vec<String> {
        if self.scopes.is_empty() {
            return reg.repos.iter().map(|r| r.id.clone()).collect();
        }
        let mut out = Vec::new();
        for s in &self.scopes {
            match s {
                Scope::Repo(id) => {
                    if !out.contains(id) {
                        out.push(id.clone());
                    }
                }
                Scope::Project(slug) => {
                    if let Some(p) = reg.project(slug) {
                        for rid in &p.repos {
                            if !out.contains(rid) {
                                out.push(rid.clone());
                            }
                        }
                    }
                }
                Scope::Foundation => {}
            }
        }
        out
    }
}

/// FTS5 document search replacing linear scan (§7.5).
pub fn search_docs(
    idx: &IndexHandle,
    q: &str,
    scope: &SearchScope,
    limit: usize,
) -> Result<Vec<SearchHit>> {
    let limit = limit.clamp(1, 50);
    let tok = Tokenizer::new();
    let tokens = tok.query_tokens(q);
    if tokens.is_empty() {
        return Ok(Vec::new());
    }

    let snippet_terms: Vec<String> = tokens.iter().map(|t| t.text.clone()).collect();
    let and_q = build_fts_query(&tokens, false);
    let or_q = build_fts_query(&tokens, true);

    let (scope_sql, scope_params) = build_doc_scope_filter(scope);
    let mut results = Vec::new();
    let mut seen_ids = HashSet::new();

    idx.with_reader(|conn| {
        if let Some(ref fts_q) = and_q {
            run_doc_fts_query(
                conn,
                fts_q,
                &scope_sql,
                &scope_params,
                limit,
                &snippet_terms,
                &mut seen_ids,
                &mut results,
            )?;
        }
        if results.len() < limit && tokens.len() > 1 {
            if let Some(ref fts_q) = or_q {
                run_doc_fts_query(
                    conn,
                    fts_q,
                    &scope_sql,
                    &scope_params,
                    limit,
                    &snippet_terms,
                    &mut seen_ids,
                    &mut results,
                )?;
            }
        }
        Ok(())
    })?;

    results.truncate(limit);
    Ok(results)
}

fn build_doc_scope_filter(scope: &SearchScope) -> (String, Vec<SqlValue>) {
    if scope.scopes.is_empty() {
        return ("1=1".to_string(), Vec::new());
    }
    let mut clauses = Vec::new();
    let mut vals = Vec::new();
    for s in &scope.scopes {
        match s {
            Scope::Foundation => clauses.push("d.layer = 'foundation'".to_string()),
            Scope::Project(slug) => {
                clauses.push("(d.layer = 'project' AND d.scope_id = ?)".to_string());
                vals.push(SqlValue::Text(slug.clone()));
            }
            Scope::Repo(id) => {
                clauses.push("(d.layer = 'repo' AND d.scope_id = ?)".to_string());
                vals.push(SqlValue::Text(id.clone()));
            }
        }
    }
    if clauses.is_empty() {
        return ("0=1".to_string(), Vec::new());
    }
    (format!("({})", clauses.join(" OR ")), vals)
}

#[allow(clippy::too_many_arguments)]
fn run_doc_fts_query(
    conn: &Connection,
    fts_query: &str,
    scope_sql: &str,
    scope_params: &[SqlValue],
    limit: usize,
    snippet_terms: &[String],
    seen_ids: &mut HashSet<i64>,
    out: &mut Vec<SearchHit>,
) -> Result<()> {
    let sql = format!(
        "SELECT d.node_id, d.uri, d.title, d.summary, d.path,
                bm25(doc_fts, 5.0, 4.0, 3.0, 1.0) AS rank
         FROM doc_fts
         JOIN doc d ON d.node_id = doc_fts.rowid
         WHERE doc_fts MATCH ?
           AND d.status != 'deprecated'
           AND {scope_sql}
         ORDER BY rank
         LIMIT ?"
    );
    let mut bind: Vec<SqlValue> = Vec::with_capacity(scope_params.len() + 2);
    bind.push(SqlValue::Text(fts_query.to_string()));
    bind.extend(scope_params.iter().cloned());
    bind.push(SqlValue::Integer((limit * 2).min(100) as i64));

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(bind), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, f64>(5)?,
        ))
    })?;

    for row in rows.flatten() {
        let (node_id, uri, title, summary, path, rank) = row;
        if out.len() >= limit {
            break;
        }
        if !seen_ids.insert(node_id) {
            continue;
        }
        let body = fs::read_to_string(&path).unwrap_or_default();
        let norm_body = body.replace("\r\n", "\n");
        let (_, body_only) = crate::doc::split_frontmatter(&norm_body);
        let snippet = make_snippet_for_tokens(body_only, snippet_terms);
        let score = (-rank * 100.0).round().max(0.0) as u32;
        out.push(SearchHit {
            uri,
            title,
            summary,
            snippet,
            score,
        });
    }
    Ok(())
}

/// Symbol search using FTS5 trigram (for queries ≥ 3 chars) or prefix LIKE (< 3 chars) (§7.6).
pub fn find_symbols(
    idx: &IndexHandle,
    q: &str,
    repos: &[String],
    kinds: Option<&[String]>,
    limit: usize,
) -> Result<Vec<SymbolHit>> {
    let trimmed = q.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let limit = limit.clamp(1, 50);
    let needle_lower = trimmed.to_lowercase();

    let (repo_sql, repo_params) = if repos.is_empty() {
        ("1=1".to_string(), Vec::new())
    } else {
        let ph = vec!["?"; repos.len()].join(",");
        (
            format!("f.repo_id IN ({ph})"),
            repos.iter().cloned().map(SqlValue::Text).collect(),
        )
    };
    let (kind_sql, kind_params) = match kinds {
        Some(ks) if !ks.is_empty() => {
            let ph = vec!["?"; ks.len()].join(",");
            (
                format!("s.kind IN ({ph})"),
                ks.iter().cloned().map(SqlValue::Text).collect(),
            )
        }
        _ => ("1=1".to_string(), Vec::new()),
    };

    let fetch_limit = (limit * 4).min(200) as i64;
    let use_trigram = trimmed.chars().count() >= 3;

    let mut rows_out: Vec<(f64, SymbolHit)> = idx.with_reader(|conn| {
        let mut items = Vec::new();
        if use_trigram {
            let escaped = trimmed.replace('"', "\"\"");
            let match_q = format!("\"{escaped}\"");
            let sql = format!(
                "SELECT n.key, s.name, s.qualname, s.kind, f.repo_id, f.rel_path,
                        s.start_line, s.signature, s.doc_comment, s.exported,
                        (SELECT COUNT(*) FROM edge e WHERE e.dst = s.node_id AND e.rel IN ('code_ref', 'mentions', 'describes')) AS doc_cnt,
                        bm25(symbol_fts, 10.0, 5.0, 1.0) AS rank
                 FROM symbol_fts
                 JOIN symbol s ON s.node_id = symbol_fts.rowid
                 JOIN node n ON n.id = s.node_id
                 JOIN file f ON f.node_id = s.file_id
                 WHERE symbol_fts MATCH ?
                   AND {repo_sql}
                   AND {kind_sql}
                 ORDER BY rank
                 LIMIT ?"
            );
            let mut bind = vec![SqlValue::Text(match_q)];
            bind.extend(repo_params.iter().cloned());
            bind.extend(kind_params.iter().cloned());
            bind.push(SqlValue::Integer(fetch_limit));

            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt.query_map(rusqlite::params_from_iter(bind), |r| {
                Ok((
                    r.get::<_, f64>(11)?,
                    SymbolHit {
                        key: r.get(0)?,
                        name: r.get(1)?,
                        qualname: r.get(2)?,
                        kind: r.get(3)?,
                        repo_id: r.get(4)?,
                        path: r.get(5)?,
                        line: r.get::<_, i64>(6)?.max(1) as u32,
                        signature: r.get(7)?,
                        doc_comment: r.get(8)?,
                        exported: r.get::<_, i64>(9)? != 0,
                        doc_mentions: r.get(10)?,
                    },
                ))
            })?;
            for m in mapped.flatten() {
                items.push(m);
            }
        }

        // Fallback or short query: prefix LIKE on name (and qualname for :: queries)
        if !use_trigram || items.is_empty() {
            let like_pat = format!("{trimmed}%");
            let sql = format!(
                "SELECT n.key, s.name, s.qualname, s.kind, f.repo_id, f.rel_path,
                        s.start_line, s.signature, s.doc_comment, s.exported,
                        (SELECT COUNT(*) FROM edge e WHERE e.dst = s.node_id AND e.rel IN ('code_ref', 'mentions', 'describes')) AS doc_cnt
                 FROM symbol s
                 JOIN node n ON n.id = s.node_id
                 JOIN file f ON f.node_id = s.file_id
                 WHERE (s.name LIKE ? COLLATE NOCASE OR s.qualname LIKE ? COLLATE NOCASE)
                   AND {repo_sql}
                   AND {kind_sql}
                 LIMIT ?"
            );
            let mut bind = vec![
                SqlValue::Text(like_pat.clone()),
                SqlValue::Text(format!("%{trimmed}%")),
            ];
            bind.extend(repo_params.iter().cloned());
            bind.extend(kind_params.iter().cloned());
            bind.push(SqlValue::Integer(fetch_limit));

            let mut stmt = conn.prepare(&sql)?;
            let mapped = stmt.query_map(rusqlite::params_from_iter(bind), |r| {
                Ok((
                    0.0,
                    SymbolHit {
                        key: r.get(0)?,
                        name: r.get(1)?,
                        qualname: r.get(2)?,
                        kind: r.get(3)?,
                        repo_id: r.get(4)?,
                        path: r.get(5)?,
                        line: r.get::<_, i64>(6)?.max(1) as u32,
                        signature: r.get(7)?,
                        doc_comment: r.get(8)?,
                        exported: r.get::<_, i64>(9)? != 0,
                        doc_mentions: r.get(10)?,
                    },
                ))
            })?;
            for m in mapped.flatten() {
                items.push(m);
            }
        }
        Ok(items)
    })?;

    // Deduplicate & apply ranking boost (§7.6): exact > prefix > substring; exported boosted
    let mut seen = HashSet::new();
    rows_out.retain(|(_, h)| seen.insert(h.key.clone()));

    for (score, hit) in &mut rows_out {
        let name_l = hit.name.to_lowercase();
        let base = if name_l == needle_lower {
            100.0
        } else if name_l.starts_with(&needle_lower) {
            60.0
        } else {
            20.0 + (-*score).max(0.0)
        };
        let export_boost = if hit.exported { 15.0 } else { 0.0 };
        let doc_boost = (hit.doc_mentions.min(5) as f64) * 3.0;
        *score = base + export_boost + doc_boost;
    }

    rows_out.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.qualname.cmp(&b.1.qualname))
    });
    rows_out.truncate(limit);
    Ok(rows_out.into_iter().map(|(_, h)| h).collect())
}

/// Helper to count documents mentioning a symbol node key.
pub fn doc_mention_count_for_file(idx: &IndexHandle, repo_id: &str, rel_path: &str) -> i64 {
    let key = format!("code://{repo_id}/{rel_path}");
    idx.with_reader(|conn| {
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(DISTINCT e.src)
                 FROM edge e
                 JOIN node n ON n.id = e.dst
                 WHERE e.rel IN ('code_ref', 'mentions', 'describes')
                   AND (n.key = ?1 OR n.key LIKE ?2)",
                params![key, format!("{key}#%")],
                |r| r.get(0),
            )
            .unwrap_or(0);
        Ok(cnt)
    })
    .unwrap_or(0)
}
