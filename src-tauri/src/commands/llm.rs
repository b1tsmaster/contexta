use std::path::Path;

use tauri::{AppHandle, State};

use super::CmdError;
use crate::llm::download::{import_existing_model, LocalAssetsStatus};
use crate::llm::runtime::LlmStatus;
use crate::state::AppState;

#[tauri::command]
pub async fn llm_status(state: State<'_, AppState>) -> Result<LlmStatus, CmdError> {
    Ok(state.llm.status().await)
}

#[tauri::command]
pub async fn llm_start(state: State<'_, AppState>) -> Result<(), CmdError> {
    state.llm.start().await.map_err(CmdError::internal)
}

#[tauri::command]
pub async fn llm_stop(state: State<'_, AppState>) -> Result<(), CmdError> {
    state.llm.stop().await;
    Ok(())
}

#[tauri::command]
pub async fn llm_test(state: State<'_, AppState>, prompt: String) -> Result<String, CmdError> {
    state.llm.test_chat(&prompt).await.map_err(CmdError::internal)
}

#[tauri::command]
pub fn check_local_assets(state: State<'_, AppState>) -> Result<LocalAssetsStatus, CmdError> {
    Ok(state.downloads.check_assets(&state.home))
}

#[tauri::command]
pub async fn download_local_assets(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), CmdError> {
    state
        .downloads
        .download_missing(&state.home, &app)
        .await
        .map_err(CmdError::internal)?;
    // Auto-start right after download finishes
    state.llm.start().await.map_err(CmdError::internal)
}

#[tauri::command]
pub fn cancel_download(state: State<'_, AppState>) -> Result<(), CmdError> {
    state.downloads.cancel();
    Ok(())
}

#[tauri::command]
pub fn import_model_file(state: State<'_, AppState>, path: String) -> Result<String, CmdError> {
    import_existing_model(&state.home, Path::new(&path)).map_err(CmdError::internal)
}
