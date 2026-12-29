use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;
use crate::registry::Registry;
use crate::uri::Uri;

/// Common method/identifier names excluded from fuzzy repo-wide resolution (levels 5–7, §10.3).
const NOISE_NAMES: &[&str] = &[
    "new", "get", "set", "init", "len", "map", "push", "pop", "add", "put", "run", "call",
    "next", "prev", "read", "write", "open", "close", "load", "save", "find", "list", "drop",
    "fmt", "clone", "copy", "default", "from", "into", "try_from", "try_into", "as_ref",
    "as_str", "to_string", "toString", "valueOf", "equals", "hashCode", "compareTo",
    "format", "parse", "start", "stop", "send", "recv", "handle", "update", "delete",
    "remove", "insert", "clear", "reset", "check", "test", "main", "ok", "err", "unwrap",
    "expect", "collect", "iter", "filter", "append", "extend", "contains", "replace",
    "split", "join", "trim", "sort", "keys", "values", "items", "size", "empty", "is_empty",
    "__init__", "__str__", "__repr__", "__len__", "__eq__", "__hash__", "__call__",
];

fn is_noise_name(name: &str) -> bool {
    name.len() <= 2 || NOISE_NAMES.contains(&name)
}

#[derive(Debug, Clone)]
struct DocMentionRow {
    id: i64,
    rel: String,
    target: String,
    repo_hint: Option<String>,
    line: Option<i64>,
}

/// Ensure a directory node exists in `node` and attach direct child file `contains` edges.
pub fn ensure_dir_node_tx(conn: &Connection, repo_id: &str, rel_dir: &str) -> Result<i64> {
    let clean = rel_dir.trim_matches('/');
    let norm = if clean.is_empty() {
        String::new()
    } else {
        format!("{clean}/")
    };
    let key = format!("code://{repo_id}/{norm}");
    let display = if clean.is_empty() {
        repo_id.to_string()
    } else {
        clean.rsplit('/').next().unwrap_or(clean).to_string()
    };

    conn.execute(
        "INSERT INTO node(key, kind, repo_id, name, updated)
         VALUES(?1, 'dir', ?2, ?3, NULL)
         ON CONFLICT(key) DO NOTHING",
        params![key, repo_id, display],
    )?;
    let dir_id: i64 =
        conn.query_row("SELECT id FROM node WHERE key = ?1", params![key], |r| r.get(0))?;

    // Link direct child files with `contains`
    let prefix = &norm;
    let mut stmt = conn.prepare_cached(
        "SELECT node_id, rel_path FROM file WHERE repo_id = ?1 AND rel_path LIKE ?2",
    )?;
    let like_pat = format!("{prefix}%");
    let rows = stmt.query_map(params![repo_id, like_pat], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows.flatten() {
        let (file_id, rel_path) = row;
        let rest = if prefix.is_empty() {
            rel_path.as_str()
        } else {
            match rel_path.strip_prefix(prefix) {
                Some(r) => r,
                None => continue,
            }
        };
        if !rest.contains('/') {
            upsert_edge_tx(conn, dir_id, file_id, "contains", "resolver", 1.0, None, None)?;
        }
    }

    Ok(dir_id)
}

pub fn ensure_module_node_tx(conn: &Connection, lang: &str, module_name: &str) -> Result<i64> {
    let norm_lang = match lang {
        "tsx" | "js" => "ts",
        "cpp" => "c",
        other => other,
    };
    let key = format!("ext://{norm_lang}/{module_name}");
    conn.execute(
        "INSERT INTO node(key, kind, repo_id, name, updated)
         VALUES(?1, 'module', NULL, ?2, NULL)
         ON CONFLICT(key) DO NOTHING",
        params![key, module_name],
    )?;
    let id: i64 =
        conn.query_row("SELECT id FROM node WHERE key = ?1", params![key], |r| r.get(0))?;
    Ok(id)
}

pub fn upsert_edge_tx(
    conn: &Connection,
    src: i64,
    dst: i64,
    rel: &str,
    origin: &str,
    confidence: f64,
    ref_id: Option<i64>,
    line: Option<i64>,
) -> Result<()> {
    if src == dst {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO edge(src, dst, rel, origin, confidence, ref_id, line)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(src, dst, rel) DO UPDATE SET
           confidence = MAX(edge.confidence, excluded.confidence),
           line = CASE
             WHEN edge.line IS NULL THEN excluded.line
             WHEN excluded.line IS NULL THEN edge.line
             ELSE MIN(edge.line, excluded.line)
           END,
           origin = CASE
             WHEN excluded.confidence > edge.confidence THEN excluded.origin
             ELSE edge.origin
           END,
           ref_id = CASE
             WHEN excluded.confidence > edge.confidence THEN excluded.ref_id
             ELSE edge.ref_id
           END",
        params![src, dst, rel, origin, confidence, ref_id, line],
    )?;
    Ok(())
}

/// Resolve all outgoing `doc_mention` entries for a single document node.
pub fn resolve_doc_mentions_tx(conn: &Connection, reg: &Registry, doc_id: i64) -> Result<()> {
    let doc_info: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT layer, scope_id FROM doc WHERE node_id = ?1",
            params![doc_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((layer, scope_id)) = doc_info else {
        return Ok(());
    };

    // Clear old derived doc edges
    conn.execute(
        "DELETE FROM edge WHERE src = ?1 AND rel IN ('related', 'links_to', 'replaced_by', 'code_ref', 'mentions', 'describes')",
        params![doc_id],
    )?;

    let mentions: Vec<DocMentionRow> = {
        let mut stmt = conn.prepare_cached(
            "SELECT id, rel, target, repo_hint, line FROM doc_mention WHERE doc_id = ?1",
        )?;
        let rows = stmt.query_map(params![doc_id], |r| {
            Ok(DocMentionRow {
                id: r.get(0)?,
                rel: r.get(1)?,
                target: r.get(2)?,
                repo_hint: r.get(3)?,
                line: r.get(4)?,
            })
        })?;
        rows.filter_map(|r| r.ok()).collect()
    };

    let default_repos: Vec<String> = match (layer.as_str(), scope_id.as_deref()) {
        ("repo", Some(rid)) => vec![rid.to_string()],
        ("project", Some(slug)) => reg
            .project(slug)
            .map(|p| p.repos.clone())
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    for m in mentions {
        match m.rel.as_str() {
            "related" | "links_to" | "replaced_by" => {
                if let Ok(u) = Uri::parse(&m.target) {
                    let uri_str = u.to_string();
                    if let Some(dst) = conn
                        .query_row(
                            "SELECT node_id FROM doc WHERE uri = ?1",
                            params![uri_str],
                            |r| r.get::<_, i64>(0),
                        )
                        .optional()?
                    {
                        let origin = if m.rel == "links_to" {
                            "body"
                        } else {
                            "frontmatter"
                        };
                        upsert_edge_tx(conn, doc_id, dst, &m.rel, origin, 1.0, Some(m.id), m.line)?;
                    }
                }
            }
            "code_ref" => {
                let repos: Vec<String> = if let Some(ref rh) = m.repo_hint {
                    vec![rh.clone()]
                } else if layer == "foundation" {
                    continue;
                } else {
                    default_repos.clone()
                };
                for repo_id in &repos {
                    if let Some((dst, conf)) =
                        resolve_code_ref_target(conn, repo_id, &m.target, true)?
                    {
                        upsert_edge_tx(
                            conn,
                            doc_id,
                            dst,
                            "code_ref",
                            "frontmatter",
                            conf,
                            Some(m.id),
                            m.line,
                        )?;
                        break;
                    }
                }
            }
            "describes" => {
                if layer == "foundation" || default_repos.is_empty() {
                    continue;
                }
                for repo_id in &default_repos {
                    if let Some((dst, _)) =
                        resolve_code_ref_target(conn, repo_id, &m.target, false)?
                    {
                        upsert_edge_tx(
                            conn,
                            doc_id,
                            dst,
                            "describes",
                            "structure",
                            0.9,
                            Some(m.id),
                            m.line,
                        )?;
                        break;
                    }
                }
            }
            "mentions" => {
                // Foundation docs do not resolve heuristic mentions (§8.5)
                if layer == "foundation" || default_repos.is_empty() {
                    continue;
                }
                resolve_heuristic_mention(conn, doc_id, &default_repos, &m)?;
            }
            _ => {}
        }
    }

    Ok(())
}

/// Re-resolve other documents' mentions targeting a newly created/updated document URI.
pub fn resolve_incoming_doc_mentions_tx(
    conn: &Connection,
    reg: &Registry,
    uri_str: &str,
) -> Result<()> {
    let doc_ids: Vec<i64> = {
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT doc_id FROM doc_mention
             WHERE rel IN ('related', 'links_to', 'replaced_by') AND target = ?1",
        )?;
        let rows = stmt.query_map(params![uri_str], |r| r.get(0))?;
        rows.filter_map(|r| r.ok()).collect()
    };
    for id in doc_ids {
        resolve_doc_mentions_tx(conn, reg, id)?;
    }
    Ok(())
}

fn resolve_code_ref_target(
    conn: &Connection,
    repo_id: &str,
    raw_target: &str,
    allow_symbol: bool,
) -> Result<Option<(i64, f64)>> {
    let target = raw_target.trim().replace('\\', "/");
    let target = target.strip_prefix("./").unwrap_or(&target);
    if target.is_empty() {
        return Ok(None);
    }

    // Split optional `#symbol`
    let (path_part, sym_part) = if allow_symbol {
        match target.split_once('#') {
            Some((p, s)) => (p.trim(), Some(s.trim())),
            None => (target, None),
        }
    } else {
        (target, None)
    };

    // Directory target
    if path_part.ends_with('/') {
        let dir_prefix = path_part.trim_matches('/');
        let has_files: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM file WHERE repo_id = ?1 AND rel_path LIKE ?2",
                params![repo_id, format!("{dir_prefix}/%")],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_files > 0 {
            let id = ensure_dir_node_tx(conn, repo_id, dir_prefix)?;
            return Ok(Some((id, 1.0)));
        }
        return Ok(None);
    }

    // File lookup
    let file_id: Option<i64> = conn
        .query_row(
            "SELECT node_id FROM file WHERE repo_id = ?1 AND rel_path = ?2",
            params![repo_id, path_part],
            |r| r.get(0),
        )
        .optional()?;

    let Some(file_id) = file_id else {
        // Maybe path_part is a directory without trailing slash
        let has_files: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM file WHERE repo_id = ?1 AND rel_path LIKE ?2",
                params![repo_id, format!("{path_part}/%")],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_files > 0 {
            let id = ensure_dir_node_tx(conn, repo_id, path_part)?;
            return Ok(Some((id, 1.0)));
        }
        return Ok(None);
    };

    let Some(sym) = sym_part else {
        return Ok(Some((file_id, 1.0)));
    };
    if sym.is_empty() {
        return Ok(Some((file_id, 1.0)));
    }

    // 1. Exact node key match: code://<repo>/<path>#<sym>
    let exact_key = format!("code://{repo_id}/{path_part}#{sym}");
    if let Some(id) = conn
        .query_row(
            "SELECT id FROM node WHERE key = ?1",
            params![exact_key],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        return Ok(Some((id, 1.0)));
    }

    // 2. Qualname exact or suffix match in that file
    let suffix_matches: Vec<i64> = {
        let mut stmt = conn.prepare_cached(
            "SELECT node_id, qualname FROM symbol WHERE file_id = ?1",
        )?;
        let rows = stmt.query_map(params![file_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.filter_map(|r| r.ok())
            .filter(|(_, q)| qualname_matches_suffix(q, sym))
            .map(|(id, _)| id)
            .collect()
    };
    if suffix_matches.len() == 1 {
        return Ok(Some((suffix_matches[0], 1.0)));
    }

    // 3. Fallback by short name
    let short = sym
        .rsplit(&[':', '.', '#'][..])
        .find(|s| !s.is_empty())
        .unwrap_or(sym);
    if let Some(id) = conn
        .query_row(
            "SELECT node_id FROM symbol WHERE file_id = ?1 AND name = ?2 LIMIT 1",
            params![file_id, short],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        return Ok(Some((id, 0.8)));
    }

    Ok(None)
}

fn resolve_heuristic_mention(
    conn: &Connection,
    doc_id: i64,
    repos: &[String],
    m: &DocMentionRow,
) -> Result<()> {
    let target = m.target.replace('\\', "/");
    let target = target.strip_prefix("./").unwrap_or(&target);

    // Path mention (has `/` or file extension)
    if target.ends_with('/') {
        for repo_id in repos {
            if let Some((dst, _)) = resolve_code_ref_target(conn, repo_id, target, false)? {
                upsert_edge_tx(conn, doc_id, dst, "mentions", "body", 0.9, Some(m.id), m.line)?;
                return Ok(());
            }
        }
        return Ok(());
    }

    if is_path_like(target) {
        if target.contains('/') {
            for repo_id in repos {
                let fid: Option<i64> = conn
                    .query_row(
                        "SELECT node_id FROM file WHERE repo_id = ?1 AND rel_path = ?2",
                        params![repo_id, target],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(dst) = fid {
                    upsert_edge_tx(conn, doc_id, dst, "mentions", "body", 0.9, Some(m.id), m.line)?;
                    return Ok(());
                }
            }
            // Suffix match on rel_path
            let mut candidates = Vec::new();
            let pat = format!("%/{target}");
            for repo_id in repos {
                let mut stmt = conn.prepare_cached(
                    "SELECT node_id FROM file WHERE repo_id = ?1 AND rel_path LIKE ?2",
                )?;
                for id in stmt.query_map(params![repo_id, pat], |r| r.get::<_, i64>(0))?.flatten() {
                    candidates.push(id);
                }
            }
            if candidates.len() == 1 {
                upsert_edge_tx(
                    conn,
                    doc_id,
                    candidates[0],
                    "mentions",
                    "body",
                    0.9,
                    Some(m.id),
                    m.line,
                )?;
            }
        } else {
            // Filename only -> unique match only, conf 0.6
            let mut candidates = Vec::new();
            let pat = format!("%/{target}");
            for repo_id in repos {
                let mut stmt = conn.prepare_cached(
                    "SELECT node_id FROM file WHERE repo_id = ?1 AND (rel_path = ?2 OR rel_path LIKE ?3)",
                )?;
                for id in stmt
                    .query_map(params![repo_id, target, pat], |r| r.get::<_, i64>(0))?
                    .flatten()
                {
                    candidates.push(id);
                }
            }
            if candidates.len() == 1 {
                upsert_edge_tx(
                    conn,
                    doc_id,
                    candidates[0],
                    "mentions",
                    "body",
                    0.6,
                    Some(m.id),
                    m.line,
                )?;
            }
        }
        return Ok(());
    }

    // Symbol mention: qualname suffix match first, then exact short name
    let short_name = target
        .rsplit(&[':', '.', '#'][..])
        .find(|s| !s.is_empty())
        .unwrap_or(target);

    let mut suffix_hits = Vec::new();
    let mut exact_name_hits = Vec::new();
    for repo_id in repos {
        let mut stmt = conn.prepare_cached(
            "SELECT s.node_id, s.qualname
             FROM symbol s
             JOIN file f ON f.node_id = s.file_id
             WHERE f.repo_id = ?1 AND s.name = ?2",
        )?;
        let rows = stmt.query_map(params![repo_id, short_name], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows.flatten() {
            let (id, qn) = row;
            if target != short_name && qualname_matches_suffix(&qn, target) {
                suffix_hits.push(id);
            }
            exact_name_hits.push(id);
        }
    }

    let chosen = if !suffix_hits.is_empty() {
        suffix_hits
    } else if target == short_name {
        exact_name_hits
    } else {
        Vec::new()
    };

    if chosen.len() == 1 {
        upsert_edge_tx(
            conn,
            doc_id,
            chosen[0],
            "mentions",
            "body",
            0.8,
            Some(m.id),
            m.line,
        )?;
    } else if (2..=3).contains(&chosen.len()) {
        for dst in chosen {
            upsert_edge_tx(
                conn,
                doc_id,
                dst,
                "mentions",
                "body",
                0.4,
                Some(m.id),
                m.line,
            )?;
        }
    }

    Ok(())
}

fn is_path_like(s: &str) -> bool {
    if s.contains('/') && !s.contains("::") && !s.contains('#') {
        return true;
    }
    if let Some((_, ext)) = s.rsplit_once('.') {
        return matches!(
            ext.to_ascii_lowercase().as_str(),
            "rs" | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "py"
                | "pyi"
                | "go"
                | "java"
                | "c"
                | "h"
                | "cc"
                | "cpp"
                | "cxx"
                | "hpp"
                | "hh"
                | "hxx"
        );
    }
    false
}

pub fn qualname_matches_suffix(qualname: &str, needle: &str) -> bool {
    if qualname == needle {
        return true;
    }
    if let Some(prefix) = qualname.strip_suffix(needle) {
        return prefix.ends_with("::") || prefix.ends_with('.') || prefix.ends_with('#');
    }
    // Also support Rust `Store::list` matching `crate::store::Store::list` or `store::Store::list`
    // and normalized separator comparison (`.` vs `::` vs `#`)
    let norm_q = qualname.replace("::", ".").replace('#', ".");
    let norm_n = needle.replace("::", ".").replace('#', ".");
    if norm_q == norm_n {
        return true;
    }
    if let Some(prefix) = norm_q.strip_suffix(&norm_n) {
        return prefix.ends_with('.');
    }
    false
}

#[derive(Debug, Clone)]
struct CodeRefRow {
    id: i64,
    from_id: Option<i64>,
    rel: String,
    name: String,
    qual_hint: Option<String>,
    import_path: Option<String>,
    line: i64,
}

/// Resolve all `code_ref` entries for a single file node (§10.3).
pub fn resolve_file_refs_tx(conn: &Connection, file_id: i64, repo_id: &str) -> Result<()> {
    let file_info: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT rel_path, lang, package FROM file WHERE node_id = ?1",
            params![file_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((rel_path, lang, package)) = file_info else {
        return Ok(());
    };

    // Collect all source node ids belonging to this file (file itself + its symbols)
    let mut src_ids: Vec<i64> = vec![file_id];
    let mut local_symbols: Vec<(i64, String, String, Option<i64>)> = Vec::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT node_id, name, qualname, parent_id FROM symbol WHERE file_id = ?1",
        )?;
        let rows = stmt.query_map(params![file_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        for row in rows.flatten() {
            src_ids.push(row.0);
            local_symbols.push(row);
        }
    }

    // Delete old derived code edges from this file & its symbols
    {
        let mut stmt = conn.prepare_cached(
            "DELETE FROM edge WHERE src = ?1 AND rel IN ('calls', 'references', 'imports', 'extends', 'implements')",
        )?;
        for sid in &src_ids {
            stmt.execute(params![sid])?;
        }
    }

    // Load code refs for this file
    let refs: Vec<CodeRefRow> = {
        let mut stmt = conn.prepare_cached(
            "SELECT id, from_id, rel, name, qual_hint, import_path, line FROM code_ref WHERE file_id = ?1",
        )?;
        let rows = stmt.query_map(params![file_id], |r| {
            Ok(CodeRefRow {
                id: r.get(0)?,
                from_id: r.get(1)?,
                rel: r.get(2)?,
                name: r.get(3)?,
                qual_hint: r.get(4)?,
                import_path: r.get(5)?,
                line: r.get(6)?,
            })
        })?;
        rows.filter_map(|r| r.ok()).collect()
    };

    // Pass 1: resolve `imports`
    let mut imported_files: Vec<i64> = Vec::new();

    // Load repo files for import resolution
    let repo_files: HashMap<String, i64> = {
        let mut stmt =
            conn.prepare_cached("SELECT rel_path, node_id FROM file WHERE repo_id = ?1")?;
        let rows = stmt.query_map(params![repo_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.filter_map(|r| r.ok()).collect()
    };
    let repo_root: Option<String> = conn
        .query_row(
            "SELECT root_path FROM repo_state WHERE repo_id = ?1",
            params![repo_id],
            |r| r.get(0),
        )
        .optional()?;

    for r in refs.iter().filter(|x| x.rel == "imports") {
        let Some(ref raw_path) = r.import_path else {
            continue;
        };
        #[cfg(feature = "code-index")]
        let resolved = crate::index::code::imports::resolve_import_path(
            repo_root.as_deref(),
            &rel_path,
            &lang,
            raw_path,
            &repo_files,
        );
        #[cfg(not(feature = "code-index"))]
        let resolved = None;

        if let Some(res) = resolved {
            match res {
                ImportTarget::File { node_id, conf } => {
                    upsert_edge_tx(
                        conn,
                        file_id,
                        node_id,
                        "imports",
                        "syntax",
                        conf,
                        Some(r.id),
                        Some(r.line),
                    )?;
                    imported_files.push(node_id);
                }
                ImportTarget::Dir { rel_dir, conf } => {
                    let dir_id = ensure_dir_node_tx(conn, repo_id, &rel_dir)?;
                    upsert_edge_tx(
                        conn,
                        file_id,
                        dir_id,
                        "imports",
                        "syntax",
                        conf,
                        Some(r.id),
                        Some(r.line),
                    )?;
                }
                ImportTarget::External { module_name } => {
                    let mod_id = ensure_module_node_tx(conn, &lang, &module_name)?;
                    upsert_edge_tx(
                        conn,
                        file_id,
                        mod_id,
                        "imports",
                        "syntax",
                        1.0,
                        Some(r.id),
                        Some(r.line),
                    )?;
                }
            }
        }
    }

    // Build quick maps for local symbols
    let mut local_by_name: HashMap<&str, Vec<i64>> = HashMap::new();
    let mut local_parent: HashMap<i64, Option<i64>> = HashMap::new();
    for (nid, name, _, parent) in &local_symbols {
        local_by_name.entry(name.as_str()).or_default().push(*nid);
        local_parent.insert(*nid, *parent);
    }

    // Cache exported symbols inside imported files
    let mut imported_sym_cache: HashMap<String, Vec<i64>> = HashMap::new();
    let mut unique_imported_files: Vec<i64> = imported_files;
    unique_imported_files.sort_unstable();
    unique_imported_files.dedup();
    for fid in &unique_imported_files {
        let mut stmt =
            conn.prepare_cached("SELECT node_id, name FROM symbol WHERE file_id = ?1")?;
        let rows = stmt.query_map(params![fid], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows.flatten() {
            imported_sym_cache.entry(row.1).or_default().push(row.0);
        }
    }

    // File's dir / package scope for level 5
    let file_dir = rel_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let rust_crate_prefix = if lang == "rust" {
        package.as_deref().and_then(|p| p.split("::").next())
    } else {
        None
    };

    // Pass 2: resolve calls / references / extends / implements
    for r in refs.iter().filter(|x| x.rel != "imports") {
        if r.name.is_empty() {
            continue;
        }
        let src = r.from_id.unwrap_or(file_id);

        // Level 1: self / this / Self -> sibling methods/fields on enclosing type (0.95)
        if matches!(r.qual_hint.as_deref(), Some("self" | "this" | "Self")) {
            if let Some(enclosing_parent) = r.from_id.and_then(|fid| local_parent.get(&fid).copied().flatten()) {
                let mut found = false;
                for (nid, name, _, parent) in &local_symbols {
                    if *parent == Some(enclosing_parent) && name == &r.name {
                        upsert_edge_tx(
                            conn,
                            src,
                            *nid,
                            &r.rel,
                            "resolver",
                            0.95,
                            Some(r.id),
                            Some(r.line),
                        )?;
                        found = true;
                    }
                }
                if found {
                    continue;
                }
            }
            // Fallback: same-file symbol matching name (e.g. impl block methods)
            if let Some(ids) = local_by_name.get(r.name.as_str()) {
                if ids.len() <= 3 {
                    for dst in ids {
                        upsert_edge_tx(
                            conn,
                            src,
                            *dst,
                            &r.rel,
                            "resolver",
                            0.95,
                            Some(r.id),
                            Some(r.line),
                        )?;
                    }
                    continue;
                }
            }
        }

        // Level 2: same file symbol (0.9)
        if let Some(ids) = local_by_name.get(r.name.as_str()) {
            // If qual_hint matches a local symbol's qualname, prefer it
            let filtered: Vec<i64> = if let Some(ref qh) = r.qual_hint {
                let exact: Vec<i64> = local_symbols
                    .iter()
                    .filter(|(nid, name, qn, _)| {
                        ids.contains(nid)
                            && name == &r.name
                            && qualname_matches_suffix(qn, &format!("{qh}.{}", r.name))
                    })
                    .map(|(nid, _, _, _)| *nid)
                    .collect();
                if exact.is_empty() {
                    ids.clone()
                } else {
                    exact
                }
            } else {
                ids.clone()
            };
            if !filtered.is_empty() && filtered.len() <= 3 {
                for dst in filtered {
                    upsert_edge_tx(
                        conn,
                        src,
                        dst,
                        &r.rel,
                        "resolver",
                        0.9,
                        Some(r.id),
                        Some(r.line),
                    )?;
                }
                continue;
            }
        }

        // Level 3: symbols in explicitly imported files (0.85)
        if let Some(ids) = imported_sym_cache.get(&r.name) {
            if !ids.is_empty() && ids.len() <= 3 {
                for dst in ids {
                    upsert_edge_tx(
                        conn,
                        src,
                        *dst,
                        &r.rel,
                        "resolver",
                        0.85,
                        Some(r.id),
                        Some(r.line),
                    )?;
                }
                continue;
            }
        }

        // Level 4: qual_hint suffix matches symbol qualname in repo (0.8)
        if let Some(ref qh) = r.qual_hint {
            if !matches!(qh.as_str(), "self" | "this" | "Self" | "super") {
                let combined_dot = format!("{qh}.{}", r.name);
                let mut stmt = conn.prepare_cached(
                    "SELECT s.node_id, s.qualname
                     FROM symbol s
                     JOIN file f ON f.node_id = s.file_id
                     WHERE f.repo_id = ?1 AND s.name = ?2",
                )?;
                let hits: Vec<i64> = stmt
                    .query_map(params![repo_id, r.name], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                    })?
                    .filter_map(|row| row.ok())
                    .filter(|(_, qn)| qualname_matches_suffix(qn, &combined_dot))
                    .map(|(id, _)| id)
                    .collect();
                if !hits.is_empty() && hits.len() <= 3 {
                    for dst in hits {
                        upsert_edge_tx(
                            conn,
                            src,
                            dst,
                            &r.rel,
                            "resolver",
                            0.8,
                            Some(r.id),
                            Some(r.line),
                        )?;
                    }
                    continue;
                }
            }
        }

        // Levels 5–7 skip short names and common method names (§10.3)
        if is_noise_name(&r.name) {
            continue;
        }

        // Level 5: same package / directory (0.6)
        {
            let mut stmt = conn.prepare_cached(
                "SELECT s.node_id, f.rel_path, f.package
                 FROM symbol s
                 JOIN file f ON f.node_id = s.file_id
                 WHERE f.repo_id = ?1 AND s.name = ?2 AND f.node_id != ?3",
            )?;
            let same_pkg: Vec<i64> = stmt
                .query_map(params![repo_id, r.name, file_id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                })?
                .filter_map(|row| row.ok())
                .filter(|(_, other_rel, other_pkg)| {
                    if let Some(cp) = rust_crate_prefix {
                        if let Some(op) = other_pkg.as_deref() {
                            return op == cp || op.starts_with(&format!("{cp}::"));
                        }
                    }
                    if let (Some(p1), Some(p2)) = (package.as_deref(), other_pkg.as_deref()) {
                        if p1 == p2 && !p1.is_empty() {
                            return true;
                        }
                    }
                    let other_dir = other_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                    other_dir == file_dir
                })
                .map(|(id, _, _)| id)
                .collect();
            if !same_pkg.is_empty() && same_pkg.len() <= 3 {
                for dst in same_pkg {
                    upsert_edge_tx(
                        conn,
                        src,
                        dst,
                        &r.rel,
                        "resolver",
                        0.6,
                        Some(r.id),
                        Some(r.line),
                    )?;
                }
                continue;
            }
        }

        // Levels 6 & 7: exported symbols across whole repo (unique=0.4, 2-3=0.2)
        {
            let mut stmt = conn.prepare_cached(
                "SELECT s.node_id
                 FROM symbol s
                 JOIN file f ON f.node_id = s.file_id
                 WHERE f.repo_id = ?1 AND s.name = ?2 AND s.exported = 1 AND f.node_id != ?3
                 LIMIT 4",
            )?;
            let exported: Vec<i64> = stmt
                .query_map(params![repo_id, r.name, file_id], |row| row.get(0))?
                .filter_map(|row| row.ok())
                .collect();
            if exported.len() == 1 {
                upsert_edge_tx(
                    conn,
                    src,
                    exported[0],
                    &r.rel,
                    "resolver",
                    0.4,
                    Some(r.id),
                    Some(r.line),
                )?;
            } else if (2..=3).contains(&exported.len()) {
                for dst in exported {
                    upsert_edge_tx(
                        conn,
                        src,
                        dst,
                        &r.rel,
                        "resolver",
                        0.2,
                        Some(r.id),
                        Some(r.line),
                    )?;
                }
            }
        }
    }

    Ok(())
}

#[derive(Debug, Clone)]
pub enum ImportTarget {
    File { node_id: i64, conf: f64 },
    Dir { rel_dir: String, conf: f64 },
    External { module_name: String },
}

/// Incremental re-resolution after file `file_id` changed (§10.4).
pub fn re_resolve_after_file_change_tx(
    conn: &Connection,
    reg: &Registry,
    repo_id: &str,
    file_id: i64,
    rel_path: &str,
    changed_symbol_names: &HashSet<String>,
) -> Result<()> {
    // 1 & 2. Re-resolve changed file's own refs
    resolve_file_refs_tx(conn, file_id, repo_id)?;

    // 3. Find other files in same repo whose code_ref.name is in changed_symbol_names
    if !changed_symbol_names.is_empty() {
        let mut affected_files: HashSet<i64> = HashSet::new();
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT cr.file_id
             FROM code_ref cr
             JOIN file f ON f.node_id = cr.file_id
             WHERE f.repo_id = ?1 AND cr.name = ?2 AND cr.file_id != ?3",
        )?;
        for name in changed_symbol_names {
            for fid in stmt.query_map(params![repo_id, name, file_id], |r| r.get::<_, i64>(0))?.flatten() {
                affected_files.insert(fid);
            }
        }
        for afid in affected_files {
            resolve_file_refs_tx(conn, afid, repo_id)?;
        }
    }

    // 4. Re-resolve doc_mentions whose target mentions this file's name or any changed symbol name
    let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let mut affected_docs: HashSet<i64> = HashSet::new();
    {
        let pat = format!("%{file_name}%");
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT doc_id FROM doc_mention
             WHERE rel IN ('code_ref', 'mentions', 'describes') AND target LIKE ?1",
        )?;
        for did in stmt.query_map(params![pat], |r| r.get::<_, i64>(0))?.flatten() {
            affected_docs.insert(did);
        }
    }
    if !changed_symbol_names.is_empty() {
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT doc_id FROM doc_mention
             WHERE rel IN ('code_ref', 'mentions') AND (target = ?1 OR target LIKE ?2)",
        )?;
        for name in changed_symbol_names {
            let suffix = format!("%{name}");
            for did in stmt.query_map(params![name, suffix], |r| r.get::<_, i64>(0))?.flatten() {
                affected_docs.insert(did);
            }
        }
    }
    for did in affected_docs {
        resolve_doc_mentions_tx(conn, reg, did)?;
    }

    Ok(())
}

/// Rebuild all derived relations for a repository (§10.5).
pub fn rebuild_relations_tx(conn: &Connection, reg: &Registry, repo_id: &str) -> Result<()> {
    // Delete all derived code edges originating from this repo's files/symbols
    conn.execute(
        "DELETE FROM edge
         WHERE rel IN ('calls', 'references', 'imports', 'extends', 'implements')
           AND src IN (SELECT id FROM node WHERE repo_id = ?1)",
        params![repo_id],
    )?;

    let file_ids: Vec<i64> = {
        let mut stmt = conn.prepare_cached("SELECT node_id FROM file WHERE repo_id = ?1")?;
        let rows = stmt.query_map(params![repo_id], |r| r.get(0))?;
        rows.filter_map(|r| r.ok()).collect()
    };

    for fid in file_ids {
        resolve_file_refs_tx(conn, fid, repo_id)?;
    }

    // Re-resolve documents belonging to this repo or any project containing this repo
    let mut doc_ids: HashSet<i64> = HashSet::new();
    {
        let mut stmt = conn.prepare_cached(
            "SELECT node_id FROM doc WHERE layer = 'repo' AND scope_id = ?1",
        )?;
        for did in stmt.query_map(params![repo_id], |r| r.get::<_, i64>(0))?.flatten() {
            doc_ids.insert(did);
        }
    }
    for proj in reg.projects_for_repo(repo_id) {
        let mut stmt = conn.prepare_cached(
            "SELECT node_id FROM doc WHERE layer = 'project' AND scope_id = ?1",
        )?;
        for did in stmt.query_map(params![proj.slug], |r| r.get::<_, i64>(0))?.flatten() {
            doc_ids.insert(did);
        }
    }
    // Also include foundation docs that explicitly reference this repo via repo_hint
    {
        let mut stmt = conn.prepare_cached(
            "SELECT DISTINCT doc_id FROM doc_mention WHERE repo_hint = ?1",
        )?;
        for did in stmt.query_map(params![repo_id], |r| r.get::<_, i64>(0))?.flatten() {
            doc_ids.insert(did);
        }
    }

    for did in doc_ids {
        resolve_doc_mentions_tx(conn, reg, did)?;
    }

    Ok(())
}
