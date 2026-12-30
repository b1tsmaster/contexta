use std::collections::{HashMap, HashSet};

use rusqlite::{params, types::Value as SqlValue, Connection, OptionalExtension};

use crate::error::Result;
use crate::index::query::{Direction, NeighborQuery, RelatedNode, Target};
use crate::index::IndexHandle;
use crate::stats::UsageStats;
use crate::uri::Uri;

const MAX_FANOUT_PER_LAYER: usize = 200;

fn rel_weight(rel: &str) -> f32 {
    match rel {
        "code_ref" => 1.0,
        "related" | "links_to" | "replaced_by" => 0.9,
        "describes" | "extends" | "implements" => 0.8,
        "mentions" | "calls" => 0.7,
        "imports" | "references" => 0.5,
        "contains" => 0.4,
        _ => 0.5,
    }
}

/// Resolve a `Target` into starting node IDs.
/// When targeting a file (or dir), expands contained symbols (`contains` closure) so that
/// edges pointing at symbols inside the file are included (§11.2).
fn resolve_start_nodes(
    conn: &Connection,
    target: &Target,
    include_parents: bool,
) -> Result<(Vec<i64>, HashSet<i64>)> {
    let mut primary = Vec::new();
    match target {
        Target::Doc(uri) => {
            let key = uri.to_string();
            if let Some(id) = conn
                .query_row("SELECT id FROM node WHERE key = ?1", params![key], |r| r.get(0))
                .optional()?
            {
                primary.push(id);
            }
        }
        Target::Key(key) => {
            if let Some((id, kind)) = conn
                .query_row(
                    "SELECT id, kind FROM node WHERE key = ?1",
                    params![key],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
            {
                primary.push(id);
                if kind == "file" {
                    expand_file_symbols(conn, id, &mut primary)?;
                } else if kind == "dir" {
                    expand_dir_children(conn, id, &mut primary)?;
                }
            }
        }
        Target::Code {
            repo_id,
            path,
            symbol,
        } => {
            let clean = path.trim().replace('\\', "/");
            let clean = clean.strip_prefix("./").unwrap_or(&clean);
            if let Some(sym) = symbol {
                let exact_key = format!("code://{repo_id}/{clean}#{sym}");
                if let Some(id) = conn
                    .query_row(
                        "SELECT id FROM node WHERE key = ?1",
                        params![exact_key],
                        |r| r.get(0),
                    )
                    .optional()?
                {
                    primary.push(id);
                } else {
                    // Fallback: match qualname suffix or short name in that file
                    let file_id: Option<i64> = conn
                        .query_row(
                            "SELECT node_id FROM file WHERE repo_id = ?1 AND rel_path = ?2",
                            params![repo_id, clean],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(fid) = file_id {
                        let mut stmt = conn.prepare_cached(
                            "SELECT node_id, name, qualname FROM symbol WHERE file_id = ?1",
                        )?;
                        let rows = stmt.query_map(params![fid], |r| {
                            Ok((
                                r.get::<_, i64>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        })?;
                        for (id, name, qn) in rows.flatten() {
                            if crate::index::resolve::qualname_matches_suffix(&qn, sym)
                                || name == *sym
                            {
                                primary.push(id);
                            }
                        }
                    }
                }
                if include_parents && !primary.is_empty() {
                    let mut extra = Vec::new();
                    for &sid in &primary {
                        if let Some((fid, repo, rel)) = conn
                            .query_row(
                                "SELECT s.file_id, f.repo_id, f.rel_path
                                 FROM symbol s JOIN file f ON f.node_id = s.file_id
                                 WHERE s.node_id = ?1",
                                params![sid],
                                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
                            )
                            .optional()?
                        {
                            extra.push(fid);
                            let mut cur = rel.as_str();
                            while let Some((dir, _)) = cur.rsplit_once('/') {
                                let dkey = format!("code://{repo}/{dir}/");
                                if let Some(did) = conn
                                    .query_row(
                                        "SELECT id FROM node WHERE key = ?1",
                                        params![dkey],
                                        |r| r.get(0),
                                    )
                                    .optional()?
                                {
                                    extra.push(did);
                                }
                                cur = dir;
                            }
                        }
                    }
                    primary.extend(extra);
                }
            } else if clean.ends_with('/') {
                let dkey = format!("code://{repo_id}/{clean}");
                if let Some(id) = conn
                    .query_row("SELECT id FROM node WHERE key = ?1", params![dkey], |r| r.get(0))
                    .optional()?
                {
                    primary.push(id);
                    expand_dir_children(conn, id, &mut primary)?;
                }
            } else {
                let fkey = format!("code://{repo_id}/{clean}");
                if let Some(fid) = conn
                    .query_row("SELECT id FROM node WHERE key = ?1", params![fkey], |r| r.get(0))
                    .optional()?
                {
                    primary.push(fid);
                    expand_file_symbols(conn, fid, &mut primary)?;
                    if include_parents {
                        let mut cur = clean;
                        while let Some((dir, _)) = cur.rsplit_once('/') {
                            let dkey = format!("code://{repo_id}/{dir}/");
                            if let Some(did) = conn
                                .query_row(
                                    "SELECT id FROM node WHERE key = ?1",
                                    params![dkey],
                                    |r| r.get(0),
                                )
                                .optional()?
                            {
                                primary.push(did);
                            }
                            cur = dir;
                        }
                    }
                } else {
                    // Try as dir without trailing slash
                    let dkey = format!("code://{repo_id}/{clean}/");
                    if let Some(id) = conn
                        .query_row("SELECT id FROM node WHERE key = ?1", params![dkey], |r| r.get(0))
                        .optional()?
                    {
                        primary.push(id);
                        expand_dir_children(conn, id, &mut primary)?;
                    }
                }
            }
        }
    }
    primary.sort_unstable();
    primary.dedup();
    let set: HashSet<i64> = primary.iter().copied().collect();
    Ok((primary, set))
}

fn expand_file_symbols(conn: &Connection, file_id: i64, out: &mut Vec<i64>) -> Result<()> {
    let mut stmt = conn.prepare_cached("SELECT node_id FROM symbol WHERE file_id = ?1")?;
    for id in stmt.query_map(params![file_id], |r| r.get::<_, i64>(0))?.flatten() {
        out.push(id);
    }
    Ok(())
}

fn expand_dir_children(conn: &Connection, dir_id: i64, out: &mut Vec<i64>) -> Result<()> {
    let mut stmt = conn.prepare_cached(
        "SELECT dst FROM edge WHERE src = ?1 AND rel = 'contains'",
    )?;
    for id in stmt.query_map(params![dir_id], |r| r.get::<_, i64>(0))?.flatten() {
        out.push(id);
    }
    Ok(())
}

/// Iterative layer-by-layer k-hop neighbor traversal (§11.2 & §11.3).
pub fn neighbors(idx: &IndexHandle, q: &NeighborQuery) -> Result<Vec<RelatedNode>> {
    neighbors_inner(idx, q, false)
}

fn neighbors_inner(
    idx: &IndexHandle,
    q: &NeighborQuery,
    include_parents: bool,
) -> Result<Vec<RelatedNode>> {
    let depth_limit = q.depth.clamp(1, 3);
    let result_limit = q.limit.clamp(1, 200);
    let min_conf = q.min_confidence.clamp(0.0, 1.0) as f64;
    let usage = UsageStats::load(idx.home());

    idx.with_reader(|conn| {
        let (starts, start_set) = resolve_start_nodes(conn, &q.target, include_parents)?;
        if starts.is_empty() {
            return Ok(Vec::new());
        }

        // node_id -> (depth, via, best_conf_product, best_score, edge_line)
        let mut best: HashMap<i64, (u8, Vec<String>, f32, f32, Option<u32>)> = HashMap::new();
        // Frontier: (node_id, via, conf_product)
        let mut frontier: Vec<(i64, Vec<String>, f32)> = starts
            .into_iter()
            .take(MAX_FANOUT_PER_LAYER)
            .map(|id| (id, Vec::new(), 1.0))
            .collect();

        for d in 1..=depth_limit {
            if frontier.is_empty() {
                break;
            }
            let frontier_ids: Vec<i64> = frontier.iter().map(|(id, _, _)| *id).collect();
            let frontier_map: HashMap<i64, (Vec<String>, f32)> = frontier
                .iter()
                .map(|(id, via, c)| (*id, (via.clone(), *c)))
                .collect();

            let mut next_candidates: Vec<(i64, Vec<String>, f32, f32, Option<u32>)> = Vec::new();
            let edges = fetch_step_edges(conn, &frontier_ids, q.direction, q.rels.as_deref(), min_conf)?;

            for (src_id, dst_id, rel, conf, line) in edges {
                if start_set.contains(&dst_id) {
                    continue;
                }
                let Some((parent_via, parent_conf)) = frontier_map.get(&src_id) else {
                    continue;
                };
                let new_conf = parent_conf * (conf as f32);
                let mut new_via = parent_via.clone();
                new_via.push(rel.clone());
                let raw_score = new_conf * rel_weight(&rel) * (1.0 / (1.0 + d as f32));

                next_candidates.push((dst_id, new_via, new_conf, raw_score, line));
            }

            // Deduplicate this layer keeping highest score per node
            let mut layer_best: HashMap<i64, (Vec<String>, f32, f32, Option<u32>)> = HashMap::new();
            for (nid, via, conf, score, line) in next_candidates {
                let replace = match layer_best.get(&nid) {
                    Some(prev) => score > prev.2,
                    None => true,
                };
                if replace {
                    layer_best.insert(nid, (via, conf, score, line));
                }
            }

            let mut next_frontier = Vec::new();
            for (nid, (via, conf, score, line)) in layer_best {
                let should_update = match best.get(&nid) {
                    Some(prev) => score > prev.3,
                    None => true,
                };
                if should_update {
                    best.insert(nid, (d, via.clone(), conf, score, line));
                    next_frontier.push((nid, via, conf));
                }
            }

            // Bound fanout per layer (§11.2)
            next_frontier.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
            next_frontier.truncate(MAX_FANOUT_PER_LAYER);
            frontier = next_frontier;
        }

        if best.is_empty() {
            return Ok(Vec::new());
        }

        let mut out = hydrate_nodes(conn, &best, &usage)?;
        out.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.depth.cmp(&b.depth))
                .then_with(|| a.key.cmp(&b.key))
        });
        out.truncate(result_limit);
        Ok(out)
    })
}

fn fetch_step_edges(
    conn: &Connection,
    frontier_ids: &[i64],
    direction: Direction,
    rels: Option<&[String]>,
    min_conf: f64,
) -> Result<Vec<(i64, i64, String, f64, Option<u32>)>> {
    let mut out = Vec::new();
    let ph = vec!["?"; frontier_ids.len()].join(",");
    let rel_clause = match rels {
        Some(rs) if !rs.is_empty() => {
            let rph = vec!["?"; rs.len()].join(",");
            format!("AND e.rel IN ({rph})")
        }
        _ => String::new(),
    };

    if matches!(direction, Direction::Out | Direction::Both) {
        let sql = format!(
            "SELECT e.src, e.dst, e.rel, e.confidence, e.line
             FROM edge e
             WHERE e.src IN ({ph}) AND e.confidence >= ? {rel_clause}"
        );
        let mut bind: Vec<SqlValue> = frontier_ids.iter().map(|&id| SqlValue::Integer(id)).collect();
        bind.push(SqlValue::Real(min_conf));
        if let Some(rs) = rels {
            if !rs.is_empty() {
                bind.extend(rs.iter().cloned().map(SqlValue::Text));
            }
        }
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, Option<i64>>(4)?.map(|v| v.max(1) as u32),
            ))
        })?;
        for row in rows.flatten() {
            out.push(row);
        }
    }

    if matches!(direction, Direction::In | Direction::Both) {
        let sql = format!(
            "SELECT e.dst, e.src, e.rel, e.confidence, e.line
             FROM edge e
             WHERE e.dst IN ({ph}) AND e.confidence >= ? {rel_clause}"
        );
        let mut bind: Vec<SqlValue> = frontier_ids.iter().map(|&id| SqlValue::Integer(id)).collect();
        bind.push(SqlValue::Real(min_conf));
        if let Some(rs) = rels {
            if !rs.is_empty() {
                bind.extend(rs.iter().cloned().map(SqlValue::Text));
            }
        }
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, Option<i64>>(4)?.map(|v| v.max(1) as u32),
            ))
        })?;
        for row in rows.flatten() {
            out.push(row);
        }
    }

    Ok(out)
}

fn hydrate_nodes(
    conn: &Connection,
    map: &HashMap<i64, (u8, Vec<String>, f32, f32, Option<u32>)>,
    usage: &UsageStats,
) -> Result<Vec<RelatedNode>> {
    let ids: Vec<i64> = map.keys().copied().collect();
    let ph = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT n.id, n.key, n.kind, n.name, n.repo_id,
                d.uri, d.summary, d.status, d.kind,
                f.rel_path,
                s.start_line, s.signature, sf.rel_path
         FROM node n
         LEFT JOIN doc d ON d.node_id = n.id
         LEFT JOIN file f ON f.node_id = n.id
         LEFT JOIN symbol s ON s.node_id = n.id
         LEFT JOIN file sf ON sf.node_id = s.file_id
         WHERE n.id IN ({ph})"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        rusqlite::params_from_iter(ids.into_iter().map(SqlValue::Integer)),
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, Option<i64>>(10)?,
                r.get::<_, Option<String>>(11)?,
                r.get::<_, Option<String>>(12)?,
            ))
        },
    )?;

    let mut out = Vec::new();
    for row in rows.flatten() {
        let (
            id,
            key,
            kind,
            name,
            repo_id,
            doc_uri,
            doc_summary,
            doc_status,
            doc_kind,
            file_rel,
            sym_line,
            sym_sig,
            sym_file_rel,
        ) = row;
        let Some((depth, via, conf, base_score, edge_line)) = map.get(&id) else {
            continue;
        };

        let mut boost = 1.0f32;
        if kind == "doc" {
            boost *= match doc_status.as_deref() {
                Some("draft") => 0.8,
                Some("deprecated") => 0.3,
                _ => 1.0,
            };
            if matches!(doc_kind.as_deref(), Some("decision" | "pitfall")) {
                boost *= 1.2;
            }
            if let Some(ref u) = doc_uri {
                if usage.reads_of(u) > 0 {
                    boost *= 1.1;
                }
            }
        }

        let path = file_rel.or(sym_file_rel);
        let line = sym_line.map(|v| v.max(1) as u32).or(*edge_line);
        let summary = doc_summary.or(sym_sig);

        out.push(RelatedNode {
            key,
            kind,
            name,
            repo_id,
            uri: doc_uri,
            path,
            line,
            summary,
            via: via.clone(),
            depth: *depth,
            score: base_score * boost,
            confidence: *conf,
        });
    }
    Ok(out)
}

/// Incoming docs referencing a code target (code_ref / mentions / describes), including parent file & dirs.
pub fn docs_for_code(idx: &IndexHandle, target: &Target, limit: usize) -> Result<Vec<RelatedNode>> {
    let q = NeighborQuery {
        target: target.clone(),
        direction: Direction::In,
        rels: Some(vec![
            "code_ref".to_string(),
            "mentions".to_string(),
            "describes".to_string(),
        ]),
        depth: 1,
        min_confidence: 0.4,
        limit,
    };
    let mut nodes = neighbors_inner(idx, &q, true)?;
    nodes.retain(|n| n.kind == "doc");
    Ok(nodes)
}

/// Outgoing code targets referenced by a document.
pub fn code_for_doc(idx: &IndexHandle, uri: &Uri, limit: usize) -> Result<Vec<RelatedNode>> {
    let q = NeighborQuery {
        target: Target::Doc(uri.clone()),
        direction: Direction::Out,
        rels: Some(vec![
            "code_ref".to_string(),
            "mentions".to_string(),
            "describes".to_string(),
        ]),
        depth: 1,
        min_confidence: 0.4,
        limit,
    };
    let mut nodes = neighbors(idx, &q)?;
    nodes.retain(|n| matches!(n.kind.as_str(), "file" | "dir" | "symbol"));
    Ok(nodes)
}

/// Impact analysis: symbols/files that call, reference, extend, or implement `target`.
pub fn callers(
    idx: &IndexHandle,
    target: &Target,
    depth: u8,
    limit: usize,
) -> Result<Vec<RelatedNode>> {
    let q = NeighborQuery {
        target: target.clone(),
        direction: Direction::In,
        rels: Some(vec![
            "calls".to_string(),
            "references".to_string(),
            "extends".to_string(),
            "implements".to_string(),
        ]),
        depth: depth.clamp(1, 3),
        min_confidence: 0.4,
        limit,
    };
    neighbors(idx, &q)
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreSymbolInfo {
    pub key: String,
    pub name: String,
    pub qualname: String,
    pub kind: String,
    pub path: String,
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub in_degree: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoCodeOverview {
    pub repo_id: String,
    pub file_count: i64,
    pub symbol_count: i64,
    pub languages: Vec<(String, i64)>,
    pub top_dirs: Vec<(String, i64)>,
    pub entry_files: Vec<String>,
    pub core_symbols: Vec<CoreSymbolInfo>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSymbolOutline {
    pub name: String,
    pub qualname: String,
    pub kind: String,
    pub start_line: u32,
    pub end_line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub exported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_comment: Option<String>,
}

/// High-level CodeGraph overview for a single repository: directories, languages, entry files,
/// and highest in-degree core symbols.
pub fn repo_code_overview(
    idx: &IndexHandle,
    repo_id: &str,
    top_n: usize,
) -> Result<RepoCodeOverview> {
    let top_n = top_n.clamp(1, 50) as i64;
    idx.with_reader(|conn| {
        let file_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM file WHERE repo_id = ?1",
                params![repo_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let symbol_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM symbol s JOIN file f ON f.node_id = s.file_id WHERE f.repo_id = ?1",
                params![repo_id],
                |r| r.get(0),
            )
            .unwrap_or(0);

        let mut lang_stmt = conn.prepare(
            "SELECT lang, COUNT(*) AS cnt FROM file WHERE repo_id = ?1 GROUP BY lang ORDER BY cnt DESC LIMIT 12",
        )?;
        let languages: Vec<(String, i64)> = lang_stmt
            .query_map(params![repo_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(|r| r.ok())
            .collect();

        // Aggregate top-level directory counts and spot likely entry files
        let mut dir_counts: HashMap<String, i64> = HashMap::new();
        let mut entry_files: Vec<String> = Vec::new();
        let mut file_stmt = conn.prepare("SELECT rel_path FROM file WHERE repo_id = ?1 ORDER BY rel_path")?;
        for rel in file_stmt
            .query_map(params![repo_id], |r| r.get::<_, String>(0))?
            .flatten()
        {
            let top = rel
                .split_once('/')
                .map(|(d, _)| format!("{d}/"))
                .unwrap_or_else(|| ".".to_string());
            *dir_counts.entry(top).or_insert(0) += 1;

            let fname = rel.rsplit('/').next().unwrap_or(&rel).to_ascii_lowercase();
            let depth = rel.matches('/').count();
            if depth <= 2
                && entry_files.len() < 16
                && matches!(
                    fname.as_str(),
                    "main.rs"
                        | "lib.rs"
                        | "main.cpp"
                        | "main.cc"
                        | "main.c"
                        | "main.go"
                        | "main.py"
                        | "app.py"
                        | "__main__.py"
                        | "index.ts"
                        | "index.tsx"
                        | "main.ts"
                        | "main.tsx"
                        | "app.tsx"
                        | "app.ts"
                        | "index.js"
                        | "main.js"
                        | "main.java"
                        | "application.java"
                )
            {
                entry_files.push(rel);
            }
        }
        let mut top_dirs: Vec<(String, i64)> = dir_counts.into_iter().collect();
        top_dirs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top_dirs.truncate(20);

        let mut sym_stmt = conn.prepare(
            "SELECT n.key, s.name, s.qualname, s.kind, f.rel_path, s.start_line, s.signature,
                    (SELECT COUNT(*) FROM edge e WHERE e.dst = s.node_id AND e.rel IN ('calls','references','extends','implements','code_ref','mentions')) AS deg
             FROM symbol s
             JOIN node n ON n.id = s.node_id
             JOIN file f ON f.node_id = s.file_id
             WHERE f.repo_id = ?1
             ORDER BY deg DESC, s.exported DESC, s.name ASC
             LIMIT ?2",
        )?;
        let core_symbols: Vec<CoreSymbolInfo> = sym_stmt
            .query_map(params![repo_id, top_n], |r| {
                Ok(CoreSymbolInfo {
                    key: r.get(0)?,
                    name: r.get(1)?,
                    qualname: r.get(2)?,
                    kind: r.get(3)?,
                    path: r.get(4)?,
                    line: r.get::<_, i64>(5)?.max(1) as u32,
                    signature: r.get(6)?,
                    in_degree: r.get(7)?,
                })
            })?
            .filter_map(|r| r.ok())
            .collect();

        Ok(RepoCodeOverview {
            repo_id: repo_id.to_string(),
            file_count,
            symbol_count,
            languages,
            top_dirs,
            entry_files,
            core_symbols,
        })
    })
}

/// Ordered symbol outline for a single indexed file (without loading the full source file).
pub fn file_symbols(
    idx: &IndexHandle,
    repo_id: &str,
    rel_path: &str,
) -> Result<Vec<FileSymbolOutline>> {
    let clean = rel_path.trim().replace('\\', "/");
    let clean = clean.strip_prefix("./").unwrap_or(&clean).to_string();
    idx.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT s.name, s.qualname, s.kind, s.start_line, s.end_line,
                    s.signature, s.exported, s.doc_comment
             FROM symbol s
             JOIN file f ON f.node_id = s.file_id
             WHERE f.repo_id = ?1 AND f.rel_path = ?2
             ORDER BY s.start_line ASC, s.name ASC
             LIMIT 300",
        )?;
        let out: Vec<FileSymbolOutline> = stmt
            .query_map(params![repo_id, clean], |r| {
                Ok(FileSymbolOutline {
                    name: r.get(0)?,
                    qualname: r.get(1)?,
                    kind: r.get(2)?,
                    start_line: r.get::<_, i64>(3)?.max(1) as u32,
                    end_line: r.get::<_, i64>(4)?.max(1) as u32,
                    signature: r.get(5)?,
                    exported: r.get::<_, i64>(6)? != 0,
                    doc_comment: r.get(7)?,
                })
            })?
            .filter_map(|r| r.ok())
            .collect();
        Ok(out)
    })
}
