use contexta_core::config::Config;
use serde::Serialize;
use tauri::State;

use super::CmdError;
use crate::commands::mcp::find_mcp_path;
use crate::state::AppState;
use crate::updater::UpdateInfo;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub home: String,
    pub mcp_path: String,
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> Result<AppInfo, CmdError> {
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        home: state.home.root.to_string_lossy().to_string(),
        mcp_path: find_mcp_path(),
    })
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> Result<Config, CmdError> {
    Config::load(&state.home).map_err(CmdError::from)
}

#[tauri::command]
pub async fn save_config(state: State<'_, AppState>, cfg: Config) -> Result<(), CmdError> {
    cfg.save(&state.home).map_err(CmdError::from)?;
    state.llm.sync_with_config(&cfg).await;
    Ok(())
}

#[tauri::command]
pub async fn updater_status(state: State<'_, AppState>) -> Result<UpdateInfo, CmdError> {
    Ok(state.updater.status().await)
}

#[tauri::command]
pub async fn check_for_update(state: State<'_, AppState>) -> Result<UpdateInfo, CmdError> {
    state
        .updater
        .check_and_download(true)
        .await
        .map_err(CmdError::internal)
}

#[tauri::command]
pub async fn apply_update_and_restart(state: State<'_, AppState>) -> Result<(), CmdError> {
    state.llm.force_kill_sync();
    state
        .updater
        .install_and_restart()
        .await
        .map_err(CmdError::internal)
}

#[tauri::command]
pub fn exit_app(app: tauri::AppHandle, state: State<'_, AppState>) {
    state.llm.force_kill_sync();
    app.exit(0);
}

#[tauri::command]
pub fn show_main_window(app: tauri::AppHandle) {
    crate::tray::hide_tray_window(&app);
    crate::tray::show_main_window(&app);
}

#[tauri::command]
pub fn hide_tray_window(app: tauri::AppHandle) {
    crate::tray::hide_tray_window(&app);
}
