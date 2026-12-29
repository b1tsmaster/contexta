pub mod discover;
pub mod imports;
pub mod lang;
pub mod parse;
pub mod qualify;

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OptionalExtension};
use xxhash_rust::xxh3::xxh3_64;

use crate::doc::now_rfc3339;
use crate::error::Result;
use crate::fsutil::normalize_path;
use crate::index::code::discover::{
    discover_repo_files, is_binary_file, is_excluded_rel_path, is_skipped_filename,
    DiscoveredFile, MAX_FILE_BYTES,
};
use crate::index::code::lang::Lang;
use crate::index::code::parse::{parse_source, ParsedFile, ParseStatus};
use crate::index::lease::try_acquire_lease_token;
use crate::index::resolve::{re_resolve_after_file_change_tx, rebuild_relations_tx, upsert_edge_tx};
use crate::index::tokenize::Tokenizer;
use crate::index::{IndexHandle, IndexProgress};
use crate::registry::Registry;

const BATCH_COMMIT_SIZE: usize = 200;

pub struct IndexRepoOutcome {
    pub done: usize,
    pub total: usize,
    pub timed_out: bool,
    pub skipped_lease: bool,
}

struct ReadyFile {
    rel_path: String,
    lang: &'static str,
    mtime_ns: i64,
    size: i64,
    hash: i64,
    parsed: ParsedFile,
}

/// Full or reconciling code index for a repository (§9.7).
pub fn index_repo<F>(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
    root: &Path,
    budget: Option<Duration>,
    on_progress: &mut F,
) -> Result<IndexRepoOutcome>
where
    F: FnMut(IndexProgress),
{
    if idx.is_readonly() {
        return Ok(IndexRepoOutcome {
            done: 0,
            total: 0,
            timed_out: false,
            skipped_lease: true,
        });
    }

    let lease_name = format!("full:{repo_id}");
    let lease = idx.with_writer(|db| try_acquire_lease_token(db, &lease_name, idx.owner_kind))?;
    let Some(lease_token) = lease else {
        return Ok(IndexRepoOutcome {
            done: 0,
            total: 0,
            timed_out: false,
            skipped_lease: true,
        });
    };

    let result = index_repo_inner(
        idx,
        reg,
        repo_id,
        root,
        budget,
        &lease_token,
        on_progress,
    );

    let _ = idx.with_writer(|db| {
        lease_token.release(db);
        Ok(())
    });

    result
}

fn index_repo_inner<F>(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
    root: &Path,
    budget: Option<Duration>,
    lease: &crate::index::lease::LeaseToken,
    on_progress: &mut F,
) -> Result<IndexRepoOutcome>
where
    F: FnMut(IndexProgress),
{
    let start = Instant::now();
    let deadline = budget.map(|b| start + b);
    let norm_root = normalize_path(root).to_string_lossy().replace('\\', "/");

    idx.with_writer(|db| {
        db.execute_immediate(|conn| {
            conn.execute(
                "INSERT INTO repo_state(repo_id, root_path, code_status)
                 VALUES(?1, ?2, 'building')
                 ON CONFLICT(repo_id) DO UPDATE SET
                   root_path = excluded.root_path,
                   code_status = 'building',
                   error = NULL",
                params![repo_id, norm_root],
            )?;
            Ok(())
        })
    })?;

    on_progress(IndexProgress {
        repo_id: repo_id.to_string(),
        phase: "discover".to_string(),
        done: 0,
        total: 0,
    });

    let disc = discover_repo_files(root);
    let live_rels: HashSet<String> = disc.files.iter().map(|f| f.rel_path.clone()).collect();

    // Load existing (rel_path -> (node_id, mtime_ns, size, hash))
    let existing: std::collections::HashMap<String, (i64, i64, i64, i64)> = idx.with_reader(|conn| {
        let mut stmt = conn.prepare(
            "SELECT rel_path, node_id, mtime_ns, size, hash FROM file WHERE repo_id = ?1",
        )?;
        let rows = stmt.query_map(params![repo_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?),
            ))
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    })?;

    // Delete files no longer on disk
    let deleted: Vec<i64> = existing
        .iter()
        .filter(|(rel, _)| !live_rels.contains(*rel))
        .map(|(_, (nid, _, _, _))| *nid)
        .collect();
    if !deleted.is_empty() {
        idx.with_writer(|db| {
            db.execute_immediate(|conn| {
                for fid in &deleted {
                    delete_file_node_tx(conn, *fid)?;
                }
                Ok(())
            })
        })?;
    }

    // Filter files that need parsing
    let to_parse: Vec<DiscoveredFile> = disc
        .files
        .into_iter()
        .filter(|f| match existing.get(&f.rel_path) {
            Some(&(_, cm, cs, _)) => cm != f.mtime_ns || cs != f.size,
            None => true,
        })
        .collect();

    let total = to_parse.len();
    let mut done = 0usize;
    let mut timed_out = false;
    let mut any_changed = !deleted.is_empty();

    if total > 0 {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).clamp(1, 8))
            .unwrap_or(2);
        let chunk_size = (total / workers).max(1);

        let (tx, rx) = mpsc::sync_channel::<ReadyFile>(256);
        let mut batch: Vec<ReadyFile> = Vec::with_capacity(BATCH_COMMIT_SIZE);

        std::thread::scope(|s| {
            for chunk in to_parse.chunks(chunk_size) {
                let tx_w = tx.clone();
                let ex_ref = &existing;
                s.spawn(move || {
                    for f in chunk {
                        if let Some(dl) = deadline {
                            if Instant::now() >= dl {
                                break;
                            }
                        }
                        if is_binary_file(&f.abs_path) {
                            continue;
                        }
                        let Ok(bytes) = fs::read(&f.abs_path) else {
                            continue;
                        };
                        let hash = xxh3_64(&bytes) as i64;
                        if let Some(&(_, _, _, ch)) = ex_ref.get(&f.rel_path) {
                            if ch == hash {
                                continue;
                            }
                        }
                        let source = String::from_utf8_lossy(&bytes);
                        let parsed = parse_source(f.lang, &f.rel_path, &source);
                        let item = ReadyFile {
                            rel_path: f.rel_path.clone(),
                            lang: f.lang.as_str(),
                            mtime_ns: f.mtime_ns,
                            size: f.size,
                            hash,
                            parsed,
                        };
                        if tx_w.send(item).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);

            for item in rx {
                batch.push(item);
                done += 1;
                if batch.len() >= BATCH_COMMIT_SIZE {
                    let _ = flush_code_batch(idx, repo_id, &mut batch);
                    any_changed = true;
                    let _ = idx.with_writer(|db| lease.heartbeat(db));
                    on_progress(IndexProgress {
                        repo_id: repo_id.to_string(),
                        phase: "parse".to_string(),
                        done,
                        total,
                    });
                }
                if let Some(dl) = deadline {
                    if Instant::now() >= dl {
                        timed_out = true;
                        break;
                    }
                }
            }
        });

        if !batch.is_empty() {
            flush_code_batch(idx, repo_id, &mut batch)?;
            any_changed = true;
        }
    }

    on_progress(IndexProgress {
        repo_id: repo_id.to_string(),
        phase: "resolve".to_string(),
        done,
        total,
    });

    if any_changed && !timed_out {
        idx.with_writer(|db| {
            db.execute_immediate(|conn| rebuild_relations_tx(conn, reg, repo_id))
        })?;
    }

    let (file_count, symbol_count) = idx.with_reader(|conn| {
        let fc: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM file WHERE repo_id = ?1",
                params![repo_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let sc: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM symbol s JOIN file f ON f.node_id = s.file_id WHERE f.repo_id = ?1",
                params![repo_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        Ok((fc, sc))
    })?;

    let final_status = if timed_out { "building" } else { "ready" };
    let warn_msg = if disc.truncated {
        Some(format!("仓库文件数超过上限 50000，仅索引前 50000 个"))
    } else {
        None
    };
    let indexed_at = if timed_out {
        None
    } else {
        Some(now_rfc3339())
    };

    idx.with_writer(|db| {
        db.execute_immediate(|conn| {
            conn.execute(
                "UPDATE repo_state
                 SET code_status = ?1,
                     code_indexed = COALESCE(?2, code_indexed),
                     file_count = ?3,
                     symbol_count = ?4,
                     error = ?5
                 WHERE repo_id = ?6",
                params![final_status, indexed_at, file_count, symbol_count, warn_msg, repo_id],
            )?;
            Ok(())
        })
    })?;

    Ok(IndexRepoOutcome {
        done,
        total,
        timed_out,
        skipped_lease: false,
    })
}

/// Incrementally update specific source files inside a repo (watcher / query freshness).
pub fn on_code_changed(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
    root: &Path,
    rel_paths: &[String],
) -> Result<()> {
    refresh_if_stale_internal(idx, reg, repo_id, root, rel_paths, None)
}

pub fn refresh_if_stale(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
    root: &Path,
    rel_paths: &[String],
    deadline: Instant,
) -> Result<()> {
    refresh_if_stale_internal(idx, reg, repo_id, root, rel_paths, Some(deadline))
}

fn refresh_if_stale_internal(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
    root: &Path,
    rel_paths: &[String],
    deadline: Option<Instant>,
) -> Result<()> {
    if idx.is_readonly() || rel_paths.is_empty() {
        return Ok(());
    }

    for raw_rel in rel_paths {
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                break;
            }
        }
        let rel_path = raw_rel.trim().replace('\\', "/");
        if rel_path.is_empty() || is_excluded_rel_path(&rel_path) {
            continue;
        }
        let abs = root.join(&rel_path);
        if is_skipped_filename(&abs) {
            continue;
        }
        let Some(lang) = Lang::from_path(&abs) else {
            continue;
        };

        if !abs.exists() {
            // File deleted -> capture symbol names before deletion so callers/docs re-resolve
            let removed_info: Option<(i64, HashSet<String>)> = idx.with_reader(|conn| {
                let fid: Option<i64> = conn
                    .query_row(
                        "SELECT node_id FROM file WHERE repo_id = ?1 AND rel_path = ?2",
                        params![repo_id, rel_path],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(fid) = fid else {
                    return Ok(None);
                };
                let mut stmt = conn.prepare("SELECT name FROM symbol WHERE file_id = ?1")?;
                let names: HashSet<String> = stmt
                    .query_map(params![fid], |r| r.get::<_, String>(0))?
                    .filter_map(|r| r.ok())
                    .collect();
                Ok(Some((fid, names)))
            })?;
            if let Some((fid, names)) = removed_info {
                idx.with_writer(|db| {
                    db.execute_immediate(|conn| {
                        delete_file_node_tx(conn, fid)?;
                        re_resolve_after_file_change_tx(conn, reg, repo_id, fid, &rel_path, &names)
                    })
                })?;
            }
            continue;
        }

        let Ok(meta) = fs::metadata(&abs) else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        let size = meta.len() as i64;

        let cached: Option<(i64, i64, i64, i64)> = idx.with_reader(|conn| {
            Ok(conn
                .query_row(
                    "SELECT node_id, mtime_ns, size, hash FROM file WHERE repo_id = ?1 AND rel_path = ?2",
                    params![repo_id, rel_path],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?)
        })?;
        if let Some((_, cm, cs, _)) = cached {
            if cm == mtime_ns && cs == size {
                continue;
            }
        }
        if is_binary_file(&abs) {
            continue;
        }
        let Ok(bytes) = fs::read(&abs) else {
            continue;
        };
        let hash = xxh3_64(&bytes) as i64;
        if let Some((fid, _, _, ch)) = cached {
            if ch == hash {
                let _ = idx.with_writer(|db| {
                    db.execute_immediate(|conn| {
                        conn.execute(
                            "UPDATE file SET mtime_ns = ?1, size = ?2 WHERE node_id = ?3",
                            params![mtime_ns, size, fid],
                        )?;
                        Ok(())
                    })
                });
                continue;
            }
        }

        let source = String::from_utf8_lossy(&bytes);
        let parsed = parse_source(lang, &rel_path, &source);
        let ready = ReadyFile {
            rel_path: rel_path.clone(),
            lang: lang.as_str(),
            mtime_ns,
            size,
            hash,
            parsed,
        };

        idx.with_writer(|db| {
            db.execute_immediate(|conn| {
                let (file_id, changed_names) = upsert_file_tx(conn, repo_id, &ready)?;
                re_resolve_after_file_change_tx(
                    conn,
                    reg,
                    repo_id,
                    file_id,
                    &rel_path,
                    &changed_names,
                )?;
                Ok(())
            })
        })?;
    }

    Ok(())
}

fn flush_code_batch(
    idx: &IndexHandle,
    repo_id: &str,
    batch: &mut Vec<ReadyFile>,
) -> Result<()> {
    idx.with_writer(|db| {
        db.execute_immediate(|conn| {
            for item in batch.iter() {
                let _ = upsert_file_tx(conn, repo_id, item)?;
            }
            Ok(())
        })
    })?;
    batch.clear();
    Ok(())
}

/// Upsert a parsed file and its symbols (preserving `node.id` for existing symbols!).
/// Returns `(file_node_id, symmetric_diff_of_symbol_names)`.
fn upsert_file_tx(
    conn: &Connection,
    repo_id: &str,
    item: &ReadyFile,
) -> Result<(i64, HashSet<String>)> {
    let file_key = format!("code://{repo_id}/{}", item.rel_path);
    let file_name = item
        .rel_path
        .rsplit('/')
        .next()
        .unwrap_or(&item.rel_path);
    let updated = item.mtime_ns.to_string();

    conn.execute(
        "INSERT INTO node(key, kind, repo_id, name, updated)
         VALUES(?1, 'file', ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           name = excluded.name,
           updated = excluded.updated",
        params![file_key, repo_id, file_name, updated],
    )?;
    let file_id: i64 =
        conn.query_row("SELECT id FROM node WHERE key = ?1", params![file_key], |r| {
            r.get(0)
        })?;

    conn.execute(
        "INSERT INTO file(
           node_id, repo_id, rel_path, lang, mtime_ns, size, hash, parse_status, parse_ms, package
         ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(node_id) DO UPDATE SET
           lang = excluded.lang,
           mtime_ns = excluded.mtime_ns,
           size = excluded.size,
           hash = excluded.hash,
           parse_status = excluded.parse_status,
           parse_ms = excluded.parse_ms,
           package = excluded.package",
        params![
            file_id,
            repo_id,
            item.rel_path,
            item.lang,
            item.mtime_ns,
            item.size,
            item.hash,
            item.parsed.status.as_str(),
            item.parsed.parse_ms,
            item.parsed.package
        ],
    )?;

    // Gather existing symbols for this file so we can delete stale ones and track name diff
    let existing_syms: Vec<(i64, String, String)> = {
        let mut stmt = conn.prepare_cached(
            "SELECT s.node_id, n.key, s.name
             FROM symbol s JOIN node n ON n.id = s.node_id
             WHERE s.file_id = ?1",
        )?;
        let rows = stmt.query_map(params![file_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.filter_map(|r| r.ok()).collect()
    };
    let old_names: HashSet<String> = existing_syms.iter().map(|(_, _, n)| n.clone()).collect();

    // Upsert symbols preserving node.id!
    let mut new_keys: HashSet<String> = HashSet::with_capacity(item.parsed.symbols.len());
    let mut new_names: HashSet<String> = HashSet::with_capacity(item.parsed.symbols.len());
    let mut sym_node_ids: Vec<i64> = Vec::with_capacity(item.parsed.symbols.len());

    for sym in &item.parsed.symbols {
        let sym_key = format!("code://{repo_id}/{}#{}", item.rel_path, sym.local_key);
        new_keys.insert(sym_key.clone());
        new_names.insert(sym.name.clone());

        conn.execute(
            "INSERT INTO node(key, kind, repo_id, name, updated)
             VALUES(?1, 'symbol', ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
               name = excluded.name,
               updated = excluded.updated",
            params![sym_key, repo_id, sym.name, updated],
        )?;
        let nid: i64 =
            conn.query_row("SELECT id FROM node WHERE key = ?1", params![sym_key], |r| {
                r.get(0)
            })?;
        sym_node_ids.push(nid);
    }

    // Write symbol rows + contains edges + symbol_fts
    conn.execute(
        "DELETE FROM edge WHERE src = ?1 AND rel = 'contains'",
        params![file_id],
    )?;
    for (idx, sym) in item.parsed.symbols.iter().enumerate() {
        let nid = sym_node_ids[idx];
        let parent_nid = sym.parent.map(|p| sym_node_ids[p]);

        conn.execute(
            "INSERT INTO symbol(
               node_id, file_id, parent_id, kind, name, qualname,
               start_line, end_line, signature, doc_comment, exported
             ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(node_id) DO UPDATE SET
               file_id = excluded.file_id,
               parent_id = excluded.parent_id,
               kind = excluded.kind,
               name = excluded.name,
               qualname = excluded.qualname,
               start_line = excluded.start_line,
               end_line = excluded.end_line,
               signature = excluded.signature,
               doc_comment = excluded.doc_comment,
               exported = excluded.exported",
            params![
                nid,
                file_id,
                parent_nid,
                sym.kind,
                sym.name,
                sym.qualname,
                sym.start_line as i64,
                sym.end_line as i64,
                sym.signature,
                sym.doc_comment,
                if sym.exported { 1i64 } else { 0i64 }
            ],
        )?;

        // Direct contains edge: file -> top-level symbol, or parent symbol -> child symbol
        let container = parent_nid.unwrap_or(file_id);
        upsert_edge_tx(
            conn,
            container,
            nid,
            "contains",
            "syntax",
            1.0,
            None,
            Some(sym.start_line as i64),
        )?;

        // Update symbol_fts
        let words = Tokenizer::identifier_words(&sym.qualname);
        conn.execute("DELETE FROM symbol_fts WHERE rowid = ?1", params![nid])?;
        conn.execute(
            "INSERT INTO symbol_fts(rowid, name, qualname, words) VALUES(?1, ?2, ?3, ?4)",
            params![nid, sym.name, sym.qualname, words],
        )?;
    }

    // Delete symbols removed from this file
    for (old_nid, old_key, _) in &existing_syms {
        if !new_keys.contains(old_key) {
            conn.execute("DELETE FROM symbol_fts WHERE rowid = ?1", params![old_nid])?;
            conn.execute("DELETE FROM node WHERE id = ?1", params![old_nid])?;
        }
    }

    // Replace code_ref rows for this file
    conn.execute("DELETE FROM code_ref WHERE file_id = ?1", params![file_id])?;
    {
        let mut stmt = conn.prepare_cached(
            "INSERT INTO code_ref(file_id, from_id, rel, name, qual_hint, import_path, line)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for r in &item.parsed.refs {
            let from_id = r.from_symbol.and_then(|i| sym_node_ids.get(i).copied());
            stmt.execute(params![
                file_id,
                from_id,
                r.rel,
                r.name,
                r.qual_hint,
                r.import_path,
                r.line as i64
            ])?;
        }
    }

    // Ensure ParseStatus import is used
    let _ = ParseStatus::Ok;

    let mut diff: HashSet<String> = HashSet::new();
    for n in old_names.symmetric_difference(&new_names) {
        diff.insert(n.clone());
    }
    Ok((file_id, diff))
}

fn delete_file_node_tx(conn: &Connection, file_id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM symbol_fts WHERE rowid IN (SELECT node_id FROM symbol WHERE file_id = ?1)",
        params![file_id],
    )?;
    conn.execute("DELETE FROM node WHERE id = ?1", params![file_id])?;
    Ok(())
}
