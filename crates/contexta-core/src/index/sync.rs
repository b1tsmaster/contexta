use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::{params, OptionalExtension};

use crate::doc::now_rfc3339;
use crate::error::Result;
use crate::fsutil::normalize_path;
use crate::index::docs::reindex_all_docs;
use crate::index::{IndexHandle, IndexProgress};
use crate::paths::Home;
use crate::registry::Registry;

/// Reconcile documents (and optionally all registered repositories' code indexes).
pub fn reconcile_all<F>(
    idx: &IndexHandle,
    home: &Home,
    reg: &Registry,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(IndexProgress),
{
    if idx.is_readonly() {
        return Ok(());
    }

    // 1. Documents first (fast)
    if let Err(e) = reindex_all_docs(idx, home, reg) {
        tracing::warn!("reconcile docs failed: {e}");
    }

    // 2. Code repos
    #[cfg(feature = "code-index")]
    {
        for repo in &reg.repos {
            let root = Path::new(&repo.path);
            if !root.exists() {
                mark_repo_error(idx, &repo.id, &repo.path, "仓库路径不存在");
                continue;
            }
            if let Err(e) = crate::index::code::index_repo(
                idx,
                reg,
                &repo.id,
                root,
                None,
                &mut on_progress,
            ) {
                tracing::warn!("reconcile repo {} failed: {e}", repo.id);
                mark_repo_error(idx, &repo.id, &repo.path, &e.to_string());
            }
        }
    }
    #[cfg(not(feature = "code-index"))]
    let _ = &mut on_progress;

    // 3. Remove stale repo_state entries for removed repos
    let live_ids: std::collections::HashSet<&str> =
        reg.repos.iter().map(|r| r.id.as_str()).collect();
    let stale_ids: Vec<String> = idx
        .with_reader(|conn| {
            let mut stmt = conn.prepare("SELECT repo_id FROM repo_state")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            Ok(rows.filter_map(|r| r.ok()).collect::<Vec<String>>())
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|id| !live_ids.contains(id.as_str()))
        .collect();
    if !stale_ids.is_empty() {
        let _ = idx.with_writer(|db| {
            db.execute_immediate(|conn| {
                for id in &stale_ids {
                    delete_repo_data_tx(conn, id)?;
                }
                Ok(())
            })
        });
    }

    let _ = idx.with_writer(|db| db.set_meta("last_full_build", &now_rfc3339()));
    idx.checkpoint_truncate();
    Ok(())
}

/// Reconcile a single repository's code index.
pub fn reconcile_repo<F>(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(IndexProgress),
{
    let Some(repo) = reg.repo(repo_id) else {
        return Ok(());
    };
    let root = Path::new(&repo.path);
    if !root.exists() {
        mark_repo_error(idx, repo_id, &repo.path, "仓库路径不存在");
        return Ok(());
    }
    #[cfg(feature = "code-index")]
    {
        crate::index::code::index_repo(idx, reg, repo_id, root, None, &mut on_progress)?;
        idx.checkpoint_truncate();
    }
    #[cfg(not(feature = "code-index"))]
    let _ = &mut on_progress;
    Ok(())
}

/// Ensure a repository is indexed when an MCP query needs it (with an 8s budget per §9.8).
/// Returns an optional status note if indexing is still in progress or unavailable.
pub fn ensure_repo_ready_for_mcp(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
) -> Option<String> {
    if idx.is_readonly() {
        return Some("索引为只读模式".to_string());
    }
    #[cfg(feature = "code-index")]
    {
        let status: Option<String> = idx
            .with_reader(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT code_status FROM repo_state WHERE repo_id = ?1",
                        params![repo_id],
                        |r| r.get(0),
                    )
                    .optional()?)
            })
            .ok()
            .flatten();

        if status.as_deref() == Some("ready") {
            return None;
        }
        let Some(repo) = reg.repo(repo_id) else {
            return None;
        };
        let root = Path::new(&repo.path);
        if !root.exists() {
            return Some(format!("仓库路径不存在：{}", repo.path));
        }

        let res = crate::index::code::index_repo(
            idx,
            reg,
            repo_id,
            root,
            Some(Duration::from_secs(8)),
            &mut |_| {},
        );
        match res {
            Ok(outcome) if outcome.timed_out => Some(format!(
                "代码索引构建中（{} / {}），本次返回已索引部分结果",
                outcome.done, outcome.total
            )),
            Ok(_) => None,
            Err(e) => Some(format!("代码索引暂不可用：{e}")),
        }
    }
    #[cfg(not(feature = "code-index"))]
    {
        let _ = (reg, repo_id);
        Some("未启用代码索引".to_string())
    }
}

/// Quick freshness check for up to 50 files involved in a query (budget 500ms per §9.8).
pub fn refresh_stale_files_for_query(
    idx: &IndexHandle,
    reg: &Registry,
    repo_id: &str,
    rel_paths: &[String],
) {
    if idx.is_readonly() || rel_paths.is_empty() {
        return;
    }
    #[cfg(feature = "code-index")]
    {
        let Some(repo) = reg.repo(repo_id) else {
            return;
        };
        let root = Path::new(&repo.path);
        if !root.exists() {
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        let limited: Vec<String> = rel_paths.iter().take(50).cloned().collect();
        let _ = crate::index::code::refresh_if_stale(idx, reg, repo_id, root, &limited, deadline);
    }
    #[cfg(not(feature = "code-index"))]
    let _ = (reg, repo_id, rel_paths);
}

/// Called after registry mutations (add/remove repo, move storage, project attach/detach).
pub fn on_registry_changed_best_effort(idx: Option<&IndexHandle>, home: &Home, reg: &Registry) {
    let Some(h) = idx else { return };
    if h.is_readonly() {
        return;
    }
    if let Err(e) = reindex_all_docs(h, home, reg) {
        tracing::warn!("on_registry_changed doc sync failed: {e}");
    }
    let live_ids: std::collections::HashSet<&str> =
        reg.repos.iter().map(|r| r.id.as_str()).collect();
    let _ = h.with_writer(|db| {
        db.execute_immediate(|conn| {
            let stale: Vec<String> = {
                let mut stmt = conn.prepare("SELECT repo_id FROM repo_state")?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                rows.filter_map(|r| r.ok())
                    .filter(|id| !live_ids.contains(id.as_str()))
                    .collect()
            };
            for id in stale {
                delete_repo_data_tx(conn, &id)?;
            }
            Ok(())
        })
    });
}

pub fn mark_repo_error(idx: &IndexHandle, repo_id: &str, root_path: &str, msg: &str) {
    let norm = normalize_path(Path::new(root_path))
        .to_string_lossy()
        .replace('\\', "/");
    let _ = idx.with_writer(|db| {
        db.execute_immediate(|conn| {
            conn.execute(
                "INSERT INTO repo_state(repo_id, root_path, code_status, error)
                 VALUES(?1, ?2, 'error', ?3)
                 ON CONFLICT(repo_id) DO UPDATE SET
                   root_path = excluded.root_path,
                   code_status = 'error',
                   error = excluded.error",
                params![repo_id, norm, msg],
            )?;
            Ok(())
        })
    });
}

pub fn delete_repo_data_tx(conn: &rusqlite::Connection, repo_id: &str) -> Result<()> {
    // Delete symbol_fts rows first
    conn.execute(
        "DELETE FROM symbol_fts WHERE rowid IN (SELECT id FROM node WHERE repo_id = ?1 AND kind = 'symbol')",
        params![repo_id],
    )?;
    // Delete doc_fts rows for repo docs
    conn.execute(
        "DELETE FROM doc_fts WHERE rowid IN (SELECT id FROM node WHERE repo_id = ?1 AND kind = 'doc')",
        params![repo_id],
    )?;
    conn.execute("DELETE FROM node WHERE repo_id = ?1", params![repo_id])?;
    conn.execute("DELETE FROM repo_state WHERE repo_id = ?1", params![repo_id])?;
    Ok(())
}
