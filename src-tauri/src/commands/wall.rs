use contexta_core::registry::Registry;
use contexta_core::wall::{build_wall, mark_project_viewed, WallData, WallScope};
use tauri::State;

use super::CmdError;
use crate::state::AppState;

#[tauri::command]
pub fn get_wall(state: State<'_, AppState>, scope: WallScope) -> Result<WallData, CmdError> {
    let reg = Registry::load(&state.home)?;
    build_wall(&state.home, &reg, scope).map_err(CmdError::from)
}

#[tauri::command]
pub fn mark_wall_viewed(state: State<'_, AppState>, slug: String) -> Result<(), CmdError> {
    mark_project_viewed(&state.home, &slug).map_err(CmdError::from)
}
