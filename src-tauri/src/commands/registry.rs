use std::path::Path;
use std::process::Command;

use contexta_core::inbox::{list_pending, pending_count_for_project, pending_count_for_repo};
use contexta_core::registry::{Registry, RepoEntry};
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use super::CmdError;
use crate::state::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub storage: String,
    pub knowledge_root: String,
    pub exists: bool,
    pub pending_todos: usize,
    pub source_kind: String,
    pub is_git: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_init: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub slug: String,
    pub name: String,
    pub repos: Vec<RepoView>,
    pub pending_todos: usize,
}

#[derive(Serialize)]
pub struct ListProjectsResponse {
    pub projects: Vec<ProjectView>,
    pub ungrouped: Vec<RepoView>,
}

fn to_repo_view(
    state: &AppState,
    r: &RepoEntry,
    todos: &[contexta_core::inbox::Todo],
) -> RepoView {
    RepoView {
        id: r.id.clone(),
        name: r.name.clone(),
        path: r.path.clone(),
        storage: r.storage.clone(),
        knowledge_root: r.knowledge_root(&state.home).to_string_lossy().to_string(),
        exists: Path::new(&r.path).exists(),
        pending_todos: pending_count_for_repo(todos, &r.id),
        source_kind: r.source_kind.clone(),
        is_git: r.is_git,
        needs_init: None,
    }
}

#[tauri::command]
pub fn list_projects(state: State<'_, AppState>) -> Result<ListProjectsResponse, CmdError> {
    let reg = Registry::load(&state.home)?;
    let todos = list_pending(&state.home).unwrap_or_default();

    let projects = reg
        .projects
        .iter()
        .map(|p| {
            let repos = p
                .repos
                .iter()
                .filter_map(|id| reg.repo(id))
                .map(|r| to_repo_view(&state, r, &todos))
                .collect();
            ProjectView {
                slug: p.slug.clone(),
                name: p.name.clone(),
                repos,
                pending_todos: pending_count_for_project(&todos, &reg, &p.slug),
            }
        })
        .collect();

    let ungrouped = reg
        .ungrouped_repos()
        .into_iter()
        .map(|r| to_repo_view(&state, r, &todos))
        .collect();

    Ok(ListProjectsResponse {
        projects,
        ungrouped,
    })
}

#[tauri::command]
pub fn create_project(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<ProjectView, CmdError> {
    let proj = Registry::create_project(&state.home, &name)?;
    let _ = app.emit("registry://changed", json!({}));
    Ok(ProjectView {
        slug: proj.slug,
        name: proj.name,
        repos: Vec::new(),
        pending_todos: 0,
    })
}

#[tauri::command]
pub fn rename_project(
    app: AppHandle,
    state: State<'_, AppState>,
    slug: String,
    name: String,
) -> Result<(), CmdError> {
    Registry::rename_project(&state.home, &slug, &name)?;
    let _ = app.emit("registry://changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn delete_project(
    app: AppHandle,
    state: State<'_, AppState>,
    slug: String,
) -> Result<(), CmdError> {
    Registry::delete_project(&state.home, &slug)?;
    state.index.notify_registry_changed();
    let _ = app.emit("registry://changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn add_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    watcher: State<'_, crate::watcher::WatcherHandle>,
    path: String,
    project: Option<String>,
    detect_git_root: Option<bool>,
) -> Result<RepoView, CmdError> {
    let outcome = Registry::add_folder(
        &state.home,
        Path::new(&path),
        project.as_deref(),
        detect_git_root.unwrap_or(false),
    )?;
    if outcome.needs_init {
        state.jobs.enqueue_repo_init(outcome.repo.id.clone());
    }
    watcher.refresh_watched_repos(&state.home);
    state.index.notify_registry_changed();
    if outcome.repo.is_git || outcome.repo.source_kind == "code" || outcome.repo.source_kind == "mixed" {
        state.index.enqueue_reconcile_repo(outcome.repo.id.clone());
    }
    let todos = list_pending(&state.home).unwrap_or_default();
    let _ = app.emit("registry://changed", json!({}));
    let mut view = to_repo_view(&state, &outcome.repo, &todos);
    view.needs_init = Some(outcome.needs_init);
    Ok(view)
}

#[tauri::command]
pub fn get_explore_sessions(
    state: State<'_, AppState>,
) -> Vec<crate::jobs::explore::ExploreSession> {
    state.explore_sessions.list()
}

#[tauri::command]
pub fn remove_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    delete_local: bool,
) -> Result<(), CmdError> {
    Registry::remove_repo(&state.home, &id, delete_local)?;
    state.index.notify_registry_changed();
    let _ = app.emit("registry://changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn attach_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    project: String,
    repo_id: String,
) -> Result<(), CmdError> {
    Registry::attach_repo(&state.home, &project, &repo_id)?;
    state.index.notify_registry_changed();
    let _ = app.emit("registry://changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn detach_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    project: String,
    repo_id: String,
) -> Result<(), CmdError> {
    Registry::detach_repo(&state.home, &project, &repo_id)?;
    state.index.notify_registry_changed();
    let _ = app.emit("registry://changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn move_repo_storage(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    to: String,
) -> Result<(), CmdError> {
    Registry::move_storage(&state.home, &id, &to)?;
    state.index.notify_registry_changed();
    let _ = app.emit("registry://changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), CmdError> {
    let p = Path::new(&path);
    if !p.exists() {
        return Err(CmdError {
            code: "NOT_FOUND".to_string(),
            message: format!("路径不存在: {path}"),
        });
    }
    #[cfg(windows)]
    {
        if p.is_file() {
            Command::new("explorer")
                .args(["/select,", &path])
                .spawn()
                .map_err(|e| CmdError::internal(e.to_string()))?;
        } else {
            Command::new("explorer")
                .arg(&path)
                .spawn()
                .map_err(|e| CmdError::internal(e.to_string()))?;
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        if p.is_file() {
            Command::new("open")
                .args(["-R", &path])
                .spawn()
                .map_err(|e| CmdError::internal(e.to_string()))?;
        } else {
            Command::new("open")
                .arg(&path)
                .spawn()
                .map_err(|e| CmdError::internal(e.to_string()))?;
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let target = if p.is_file() {
            p.parent().unwrap_or(p)
        } else {
            p
        };
        Command::new("xdg-open")
            .arg(target)
            .spawn()
            .map_err(|e| CmdError::internal(e.to_string()))?;
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Ok(())
    }
}
