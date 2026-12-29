use std::path::Path;

use contexta_core::index::query::{Direction, NeighborQuery, RelatedNode, Target};
use contexta_core::index::{unavailable_status, IndexStatus};
use contexta_core::registry::Registry;
use contexta_core::uri::Uri;
use serde::Deserialize;
use tauri::State;

use super::registry::reveal_path;
use super::CmdError;
use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct GetRelatedOpts {
    pub direction: Option<String>,
    pub relations: Option<Vec<String>>,
    pub depth: Option<u8>,
    pub min_confidence: Option<f32>,
    pub limit: Option<usize>,
    pub cwd: Option<String>,
}

#[tauri::command]
pub fn index_status(state: State<'_, AppState>) -> Result<IndexStatus, CmdError> {
    let Some(idx) = state.index.handle() else {
        return Ok(unavailable_status(
            &state.home,
            "索引数据库无法打开，请尝试重建".to_string(),
        ));
    };
    idx.status().map_err(CmdError::from)
}

#[tauri::command]
pub fn rebuild_index(state: State<'_, AppState>, repo_id: Option<String>) -> Result<(), CmdError> {
    if state.index.handle().is_none() {
        return Err(CmdError::internal("索引服务不可用"));
    }
    match repo_id {
        Some(rid) if !rid.trim().is_empty() => state.index.enqueue_reconcile_repo(rid),
        _ => state.index.enqueue_rebuild_all(),
    }
    Ok(())
}

#[tauri::command]
pub fn get_related(
    state: State<'_, AppState>,
    target: String,
    opts: Option<GetRelatedOpts>,
) -> Result<Vec<RelatedNode>, CmdError> {
    let Some(idx) = state.index.handle() else {
        return Err(CmdError::internal("索引不可用，请在设置中重建索引"));
    };
    let opts = opts.unwrap_or_default();
    let reg = Registry::load(&state.home)?;

    let parsed_target = if target.starts_with("ctxa://") {
        Target::Doc(Uri::parse(&target)?)
    } else if target.starts_with("code://") || target.starts_with("ext://") {
        Target::Key(target)
    } else {
        let repo_id = if let Some(ref c) = opts.cwd {
            reg.resolve_cwd(Path::new(c))?.repo.id
        } else if reg.repos.len() == 1 {
            reg.repos[0].id.clone()
        } else {
            return Err(CmdError::internal("相对代码路径需要传入 cwd 参数"));
        };
        let (path, symbol) = match target.split_once('#') {
            Some((p, s)) => (p.to_string(), Some(s.to_string())),
            None => (target, None),
        };
        Target::Code {
            repo_id,
            path,
            symbol,
        }
    };

    let q = NeighborQuery {
        target: parsed_target,
        direction: opts
            .direction
            .as_deref()
            .map(Direction::parse)
            .unwrap_or(Direction::Both),
        rels: opts.relations,
        depth: opts.depth.unwrap_or(1).clamp(1, 3),
        min_confidence: opts.min_confidence.unwrap_or(0.4),
        limit: opts.limit.unwrap_or(50).clamp(1, 200),
    };

    idx.neighbors(&q).map_err(CmdError::from)
}

#[tauri::command]
pub fn open_contextaignore(state: State<'_, AppState>, repo_id: String) -> Result<(), CmdError> {
    let reg = Registry::load(&state.home)?;
    let repo = reg
        .repo(&repo_id)
        .ok_or_else(|| CmdError::internal(format!("仓库不存在: {repo_id}")))?;
    let path = Path::new(&repo.path).join(".contextaignore");
    if !path.exists() {
        let starter = "# Contexta 代码索引忽略规则（gitignore 语法）\n# 例如：\n# generated/\n# *.gen.ts\n";
        let _ = std::fs::write(&path, starter);
    }
    reveal_path(path.to_string_lossy().to_string())
}
