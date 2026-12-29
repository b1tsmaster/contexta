use std::collections::HashMap;

use contexta_core::inbox::{list_filtered, resolve, Todo, TodoFilter};
use contexta_core::registry::Registry;
use contexta_core::wall::invalidate_all_wall_caches;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use super::CmdError;
use crate::state::AppState;

#[tauri::command]
pub fn list_todos(
    state: State<'_, AppState>,
    filter: TodoFilter,
) -> Result<Vec<Todo>, CmdError> {
    let reg = Registry::load(&state.home)?;
    list_filtered(&state.home, &reg, &filter).map_err(CmdError::from)
}

#[tauri::command]
pub fn resolve_todo(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    action: String,
    params: Option<HashMap<String, String>>,
) -> Result<(), CmdError> {
    let map = params.unwrap_or_default();
    let outcome = resolve(&state.home, &id, &action, &map)?;

    if let Some(repo_id) = outcome.enqueue_repo_init {
        state.jobs.enqueue_repo_init(repo_id);
    }

    if !outcome.changed_uris.is_empty() {
        state
            .index
            .notify_docs_changed(outcome.changed_uris.clone());
        if let Ok(reg) = Registry::load(&state.home) {
            invalidate_all_wall_caches(&state.home, &reg);
        }
        let _ = app.emit("kb://changed", json!({ "uris": outcome.changed_uris }));
    }
    let _ = app.emit("inbox://changed", json!({}));
    Ok(())
}
