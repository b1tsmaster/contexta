use std::path::Path;

use contexta_core::doc::DocMeta;
use contexta_core::registry::Registry;
use contexta_core::search::{search_docs, SearchHit};
use contexta_core::store::{Scope, Store};
use contexta_core::uri::Uri;
use contexta_core::wall::invalidate_all_wall_caches;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use super::registry::reveal_path;
use super::CmdError;
use crate::state::AppState;

#[derive(Serialize)]
pub struct ReadDocResponse {
    pub meta: DocMeta,
    pub raw: String,
    pub body: String,
}

#[tauri::command]
pub fn list_docs(
    state: State<'_, AppState>,
    scope: String,
    target: Option<String>,
) -> Result<Vec<DocMeta>, CmdError> {
    let reg = Registry::load(&state.home)?;
    let s = match scope.as_str() {
        "foundation" => Scope::Foundation,
        "project" => Scope::Project(
            target.ok_or_else(|| CmdError::internal("缺少 project slug"))?,
        ),
        "repo" => Scope::Repo(
            target.ok_or_else(|| CmdError::internal("缺少 repo id"))?,
        ),
        _ => return Err(CmdError::internal(format!("未知 scope: {scope}"))),
    };
    let store = Store::new(&state.home, &reg);
    store.list(s, true).map_err(CmdError::from)
}

#[tauri::command]
pub fn read_doc(state: State<'_, AppState>, uri: String) -> Result<ReadDocResponse, CmdError> {
    let reg = Registry::load(&state.home)?;
    let store = Store::new(&state.home, &reg);
    let parsed = Uri::parse(&uri)?;
    let (doc, raw) = store.read_raw(&parsed)?;
    Ok(ReadDocResponse {
        meta: doc.meta,
        raw,
        body: doc.body,
    })
}

#[tauri::command]
pub fn write_doc_raw(
    app: AppHandle,
    state: State<'_, AppState>,
    uri: String,
    raw: String,
) -> Result<DocMeta, CmdError> {
    let reg = Registry::load(&state.home)?;
    let store = Store::new(&state.home, &reg);
    let parsed = Uri::parse(&uri)?;
    let meta = store.write_raw(&parsed, &raw, "user")?;
    invalidate_all_wall_caches(&state.home, &reg);
    let _ = app.emit("kb://changed", json!({ "uris": [uri] }));
    Ok(meta)
}

#[tauri::command]
pub fn reveal_doc(state: State<'_, AppState>, uri: String) -> Result<(), CmdError> {
    let reg = Registry::load(&state.home)?;
    let parsed = Uri::parse(&uri)?;
    let path = parsed.to_path(&state.home, &reg)?;
    reveal_path(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn search(
    state: State<'_, AppState>,
    query: String,
    scopes: Vec<String>,
    cwd: Option<String>,
) -> Result<Vec<SearchHit>, CmdError> {
    let reg = Registry::load(&state.home)?;
    let cwd_path = cwd.as_deref().map(Path::new);
    search_docs(&state.home, &reg, &query, &scopes, cwd_path, 30).map_err(CmdError::from)
}
