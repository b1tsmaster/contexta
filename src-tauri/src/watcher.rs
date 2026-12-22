use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use contexta_core::paths::Home;
use contexta_core::registry::Registry;
use contexta_core::uri::Uri;
use contexta_core::wall::invalidate_all_wall_caches;
use notify::RecursiveMode;
use notify_debouncer_full::{new_debouncer, DebounceEventResult, Debouncer, RecommendedCache};
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::jobs::{self, JobQueue};

pub struct WatcherHandle {
    _debouncer: Arc<Mutex<Option<Debouncer<notify::RecommendedWatcher, RecommendedCache>>>>,
}

pub fn start_watcher(home: Home, jobs: JobQueue, app: AppHandle) -> WatcherHandle {
    let debouncer_slot: Arc<Mutex<Option<Debouncer<notify::RecommendedWatcher, RecommendedCache>>>> =
        Arc::new(Mutex::new(None));
    let home_cb = home.clone();
    let app_cb = app.clone();
    let jobs_cb = jobs.clone();

    let mut debouncer = match new_debouncer(
        Duration::from_millis(500),
        None,
        move |res: DebounceEventResult| {
            let Ok(events) = res else { return };
            handle_events(&home_cb, &jobs_cb, &app_cb, events);
        },
    ) {
        Ok(d) => d,
        Err(e) => {
            tracing::error!("Failed to start file watcher: {e}");
            return WatcherHandle {
                _debouncer: debouncer_slot,
            };
        }
    };

    watch_all_roots(&mut debouncer, &home);
    *debouncer_slot.lock().unwrap() = Some(debouncer);

    WatcherHandle {
        _debouncer: debouncer_slot,
    }
}

fn watch_all_roots(
    debouncer: &mut Debouncer<notify::RecommendedWatcher, RecommendedCache>,
    home: &Home,
) {
    let _ = debouncer.watch(&home.root, RecursiveMode::Recursive);
    if let Ok(reg) = Registry::load(home) {
        for r in &reg.repos {
            if r.storage == "in_repo" {
                let dir = PathBuf::from(&r.path).join(".contexta");
                if dir.exists() {
                    let _ = debouncer.watch(&dir, RecursiveMode::Recursive);
                }
            }
        }
    }
}

fn handle_events(
    home: &Home,
    jobs: &JobQueue,
    app: &AppHandle,
    events: Vec<notify_debouncer_full::DebouncedEvent>,
) {
    let reg = Registry::load(home).unwrap_or_default();
    let mut registry_changed = false;
    let mut inbox_changed = false;
    let mut changed_uris: Vec<String> = Vec::new();
    let mut needs_init_repos: Vec<String> = Vec::new();

    for ev in events {
        for path in &ev.paths {
            let p_str = path.to_string_lossy().replace('\\', "/");
            if p_str.contains("/logs/")
                || p_str.contains("/models/")
                || p_str.contains("/bin/")
                || p_str.contains(".tmp-")
                || p_str.ends_with(".lock")
                || p_str.contains("/.local/")
            {
                continue;
            }
            if p_str.ends_with("/registry.json") {
                registry_changed = true;
                continue;
            }
            if p_str.contains("/inbox/") {
                inbox_changed = true;
                continue;
            }
            if p_str.ends_with("/cache/needs_init") {
                if let Some(repo_id) = extract_repo_id_from_needs_init(&p_str) {
                    if !needs_init_repos.contains(&repo_id) {
                        needs_init_repos.push(repo_id);
                    }
                }
                continue;
            }
            if p_str.ends_with("/stats/usage.json") {
                invalidate_all_wall_caches(home, &reg);
                let _ = app.emit("kb://changed", json!({ "uris": [] }));
                continue;
            }
            if let Some(uri) = Uri::from_path(path, home, &reg) {
                let s = uri.to_string();
                if !changed_uris.contains(&s) {
                    changed_uris.push(s);
                }
            }
        }
    }

    if registry_changed {
        let _ = app.emit("registry://changed", json!({}));
    }
    if inbox_changed {
        let _ = app.emit("inbox://changed", json!({}));
    }
    if !changed_uris.is_empty() {
        invalidate_all_wall_caches(home, &reg);
        let _ = app.emit("kb://changed", json!({ "uris": changed_uris }));
        jobs::on_docs_changed(&changed_uris);
    }
    for rid in needs_init_repos {
        jobs.enqueue_repo_init(rid);
    }
}

fn extract_repo_id_from_needs_init(p_str: &str) -> Option<String> {
    let idx = p_str.find("/repos/")?;
    let rest = &p_str[idx + "/repos/".len()..];
    let (repo_id, _) = rest.split_once('/')?;
    if repo_id.is_empty() {
        None
    } else {
        Some(repo_id.to_string())
    }
}
