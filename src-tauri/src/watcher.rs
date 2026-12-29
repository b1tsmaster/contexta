use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use contexta_core::fsutil::normalize_path;
use contexta_core::index::code::discover::{is_excluded_rel_path, is_skipped_filename};
use contexta_core::index::code::lang::Lang;
use contexta_core::paths::Home;
use contexta_core::registry::Registry;
use contexta_core::uri::Uri;
use contexta_core::wall::invalidate_all_wall_caches;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::RecursiveMode;
use notify_debouncer_full::{new_debouncer, DebounceEventResult, Debouncer, RecommendedCache};
use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::index_worker::IndexService;
use crate::jobs::{self, JobQueue};

pub struct WatcherHandle {
    debouncer: Arc<Mutex<Option<Debouncer<notify::RecommendedWatcher, RecommendedCache>>>>,
    watched_repos: Arc<Mutex<HashSet<PathBuf>>>,
}

impl WatcherHandle {
    /// Ensure all currently registered repositories' workspaces are being watched.
    pub fn refresh_watched_repos(&self, home: &Home) {
        let mut guard = self.debouncer.lock().unwrap();
        let Some(ref mut debouncer) = *guard else {
            return;
        };
        let mut watched = self.watched_repos.lock().unwrap();
        if let Ok(reg) = Registry::load(home) {
            for r in &reg.repos {
                let root = PathBuf::from(&r.path);
                if root.exists() && watched.insert(root.clone()) {
                    let _ = debouncer.watch(&root, RecursiveMode::Recursive);
                }
                if r.storage == "in_repo" {
                    let dir = root.join(".contexta");
                    if dir.exists() && watched.insert(dir.clone()) {
                        let _ = debouncer.watch(&dir, RecursiveMode::Recursive);
                    }
                }
            }
        }
    }
}

pub fn start_watcher(
    home: Home,
    index: IndexService,
    jobs: JobQueue,
    app: AppHandle,
) -> WatcherHandle {
    let debouncer_slot: Arc<Mutex<Option<Debouncer<notify::RecommendedWatcher, RecommendedCache>>>> =
        Arc::new(Mutex::new(None));
    let watched_repos: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));
    let ignore_cache: Arc<Mutex<HashMap<String, Gitignore>>> = Arc::new(Mutex::new(HashMap::new()));

    let home_cb = home.clone();
    let index_cb = index.clone();
    let app_cb = app.clone();
    let jobs_cb = jobs.clone();
    let ignore_cb = ignore_cache.clone();

    let mut debouncer = match new_debouncer(
        Duration::from_millis(800),
        None,
        move |res: DebounceEventResult| {
            let Ok(events) = res else { return };
            handle_events(&home_cb, &index_cb, &jobs_cb, &app_cb, &ignore_cb, events);
        },
    ) {
        Ok(d) => d,
        Err(e) => {
            tracing::error!("Failed to start file watcher: {e}");
            return WatcherHandle {
                debouncer: debouncer_slot,
                watched_repos,
            };
        }
    };

    watch_all_roots(&mut debouncer, &home, &mut watched_repos.lock().unwrap());
    *debouncer_slot.lock().unwrap() = Some(debouncer);

    WatcherHandle {
        debouncer: debouncer_slot,
        watched_repos,
    }
}

fn watch_all_roots(
    debouncer: &mut Debouncer<notify::RecommendedWatcher, RecommendedCache>,
    home: &Home,
    watched: &mut HashSet<PathBuf>,
) {
    let _ = debouncer.watch(&home.root, RecursiveMode::Recursive);
    if let Ok(reg) = Registry::load(home) {
        for r in &reg.repos {
            let root = PathBuf::from(&r.path);
            if root.exists() && watched.insert(root.clone()) {
                let _ = debouncer.watch(&root, RecursiveMode::Recursive);
            }
            if r.storage == "in_repo" {
                let dir = root.join(".contexta");
                if dir.exists() && watched.insert(dir.clone()) {
                    let _ = debouncer.watch(&dir, RecursiveMode::Recursive);
                }
            }
        }
    }
}

fn handle_events(
    home: &Home,
    index: &IndexService,
    jobs: &JobQueue,
    app: &AppHandle,
    ignore_cache: &Arc<Mutex<HashMap<String, Gitignore>>>,
    events: Vec<notify_debouncer_full::DebouncedEvent>,
) {
    let reg = Registry::load(home).unwrap_or_default();
    let mut registry_changed = false;
    let mut inbox_changed = false;
    let mut changed_uris: Vec<String> = Vec::new();
    let mut needs_init_repos: Vec<String> = Vec::new();
    let mut code_changes: HashMap<String, HashSet<String>> = HashMap::new();

    for ev in events {
        for path in &ev.paths {
            let p_str = path.to_string_lossy().replace('\\', "/");
            if p_str.contains("/logs/")
                || p_str.contains("/models/")
                || p_str.contains("/bin/")
                || p_str.contains(".tmp-")
                || p_str.ends_with(".lock")
                || p_str.contains("/.local/")
                || p_str.contains("/index.db")
                || p_str.contains("/.git/")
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
                continue;
            }

            // Check whether this path belongs to a registered repo workspace
            if let Some((repo_id, repo_root, rel_path)) = match_repo_workspace(path, &reg) {
                if rel_path == ".gitignore" || rel_path == ".contextaignore" {
                    ignore_cache.lock().unwrap().remove(&repo_id);
                    continue;
                }
                if is_code_path_watched(&repo_id, &repo_root, &rel_path, path, ignore_cache) {
                    code_changes.entry(repo_id).or_default().insert(rel_path);
                }
            }
        }
    }

    if registry_changed {
        index.notify_registry_changed();
        let _ = app.emit("registry://changed", json!({}));
    }
    if inbox_changed {
        let _ = app.emit("inbox://changed", json!({}));
    }
    if !changed_uris.is_empty() {
        invalidate_all_wall_caches(home, &reg);
        index.notify_docs_changed(changed_uris.clone());
        let _ = app.emit("kb://changed", json!({ "uris": changed_uris }));
        jobs::on_docs_changed(&changed_uris);
    }
    for (repo_id, rels) in code_changes {
        if !rels.is_empty() {
            index.notify_code_changed(repo_id, rels.into_iter().collect());
        }
    }
    for rid in needs_init_repos {
        jobs.enqueue_repo_init(rid);
    }
}

fn match_repo_workspace(path: &Path, reg: &Registry) -> Option<(String, PathBuf, String)> {
    let norm = normalize_path(path).to_string_lossy().replace('\\', "/");
    let mut best: Option<(usize, String, PathBuf, String)> = None;
    for r in &reg.repos {
        let root_path = normalize_path(Path::new(&r.path));
        let root_str = root_path.to_string_lossy().replace('\\', "/");
        let prefix = if root_str.ends_with('/') {
            root_str.clone()
        } else {
            format!("{root_str}/")
        };
        #[cfg(windows)]
        let matched = norm.len() > prefix.len()
            && norm[..prefix.len()].eq_ignore_ascii_case(&prefix);
        #[cfg(not(windows))]
        let matched = norm.len() > prefix.len() && norm.starts_with(&prefix);

        if matched {
            let rel = norm[prefix.len()..].to_string();
            let len = prefix.len();
            if best.as_ref().map(|(bl, _, _, _)| len > *bl).unwrap_or(true) {
                best = Some((len, r.id.clone(), root_path, rel));
            }
        }
    }
    best.map(|(_, id, root, rel)| (id, root, rel))
}

fn is_code_path_watched(
    repo_id: &str,
    repo_root: &Path,
    rel_path: &str,
    abs_path: &Path,
    ignore_cache: &Arc<Mutex<HashMap<String, Gitignore>>>,
) -> bool {
    if is_excluded_rel_path(rel_path) || is_skipped_filename(abs_path) {
        return false;
    }
    if !Lang::is_supported_ext(abs_path) {
        return false;
    }
    let mut cache = ignore_cache.lock().unwrap();
    let gi = cache.entry(repo_id.to_string()).or_insert_with(|| {
        let mut builder = GitignoreBuilder::new(repo_root);
        let _ = builder.add(repo_root.join(".gitignore"));
        let _ = builder.add(repo_root.join(".contextaignore"));
        builder.build().unwrap_or_else(|_| Gitignore::empty())
    });
    !gi.matched_path_or_any_parents(abs_path, false).is_ignore()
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
