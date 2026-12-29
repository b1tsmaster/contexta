use std::sync::mpsc;
use std::sync::Arc;
use std::thread;

use contexta_core::index::docs::on_doc_changed;
use contexta_core::index::sync::{on_registry_changed_best_effort, reconcile_all, reconcile_repo};
use contexta_core::index::{IndexHandle, IndexProgress};
use contexta_core::paths::Home;
use contexta_core::registry::Registry;
use contexta_core::uri::Uri;
use serde_json::json;
use tauri::{AppHandle, Emitter};

enum IndexTask {
    ReconcileAll,
    ReconcileRepo(String),
    RebuildAll,
    DocsChanged(Vec<String>),
    CodeChanged {
        repo_id: String,
        rel_paths: Vec<String>,
    },
    RegistryChanged,
}

#[derive(Clone)]
pub struct IndexService {
    home: Home,
    handle: Option<Arc<IndexHandle>>,
    tx: mpsc::Sender<IndexTask>,
}

impl IndexService {
    pub fn start(home: Home, app: AppHandle) -> Self {
        let handle = match IndexHandle::open(&home, true, "app") {
            Ok(h) => Some(h),
            Err(e) => {
                tracing::error!("Failed to open relation index: {e}");
                None
            }
        };

        let (tx, rx) = mpsc::channel::<IndexTask>();
        let home_w = home.clone();
        let handle_w = handle.clone();
        let app_w = app.clone();

        thread::Builder::new()
            .name("contexta-index-worker".to_string())
            .spawn(move || {
                while let Ok(task) = rx.recv() {
                    let Some(ref idx) = handle_w else {
                        continue;
                    };
                    if idx.is_readonly() {
                        continue;
                    }
                    let reg = match Registry::load(&home_w) {
                        Ok(r) => r,
                        Err(e) => {
                            tracing::warn!("index worker failed to load registry: {e}");
                            continue;
                        }
                    };
                    match task {
                        IndexTask::ReconcileAll => {
                            let app_ev = app_w.clone();
                            let _ = reconcile_all(idx, &home_w, &reg, |prog: IndexProgress| {
                                let _ = app_ev.emit("index://progress", prog);
                            });
                            for r in &reg.repos {
                                let _ = app_w.emit("index://ready", json!({ "repoId": r.id }));
                            }
                        }
                        IndexTask::RebuildAll => {
                            if let Err(e) = idx.reset_schema() {
                                tracing::error!("reset_schema failed: {e}");
                                continue;
                            }
                            let app_ev = app_w.clone();
                            let _ = reconcile_all(idx, &home_w, &reg, |prog: IndexProgress| {
                                let _ = app_ev.emit("index://progress", prog);
                            });
                            let _ = app_w.emit("index://ready", json!({ "repoId": "*" }));
                        }
                        IndexTask::ReconcileRepo(repo_id) => {
                            let app_ev = app_w.clone();
                            if let Err(e) =
                                reconcile_repo(idx, &reg, &repo_id, |prog: IndexProgress| {
                                    let _ = app_ev.emit("index://progress", prog);
                                })
                            {
                                tracing::warn!("reconcile_repo({repo_id}) failed: {e}");
                            }
                            let _ = app_w.emit("index://ready", json!({ "repoId": repo_id }));
                        }
                        IndexTask::DocsChanged(uri_strs) => {
                            let uris: Vec<Uri> = uri_strs
                                .iter()
                                .filter_map(|s| Uri::parse(s).ok())
                                .collect();
                            if let Err(e) = on_doc_changed(idx, &home_w, &reg, &uris) {
                                tracing::warn!("index DocsChanged failed: {e}");
                            }
                        }
                        IndexTask::CodeChanged { repo_id, rel_paths } => {
                            if let Some(repo) = reg.repo(&repo_id) {
                                let root = std::path::Path::new(&repo.path);
                                if root.exists() {
                                    if let Err(e) = contexta_core::index::code::on_code_changed(
                                        idx, &reg, &repo_id, root, &rel_paths,
                                    ) {
                                        tracing::warn!(
                                            "index CodeChanged({repo_id}) failed: {e}"
                                        );
                                    } else {
                                        let _ = app_w.emit(
                                            "index://ready",
                                            json!({ "repoId": repo_id }),
                                        );
                                    }
                                }
                            }
                        }
                        IndexTask::RegistryChanged => {
                            on_registry_changed_best_effort(Some(idx.as_ref()), &home_w, &reg);
                        }
                    }
                }
            })
            .expect("failed to spawn index worker thread");

        let svc = Self { home, handle, tx };
        // Always kick off initial reconcile in the background on startup
        if svc.handle.is_some() {
            let _ = svc.tx.send(IndexTask::ReconcileAll);
        }
        svc
    }

    pub fn home(&self) -> &Home {
        &self.home
    }

    pub fn handle(&self) -> Option<Arc<IndexHandle>> {
        self.handle.clone()
    }

    pub fn notify_docs_changed(&self, uris: Vec<String>) {
        if !uris.is_empty() {
            let _ = self.tx.send(IndexTask::DocsChanged(uris));
        }
    }

    pub fn notify_code_changed(&self, repo_id: String, rel_paths: Vec<String>) {
        if !rel_paths.is_empty() {
            let _ = self.tx.send(IndexTask::CodeChanged { repo_id, rel_paths });
        }
    }

    pub fn notify_registry_changed(&self) {
        let _ = self.tx.send(IndexTask::RegistryChanged);
    }

    pub fn enqueue_reconcile_repo(&self, repo_id: String) {
        let _ = self.tx.send(IndexTask::ReconcileRepo(repo_id));
    }

    pub fn enqueue_rebuild_all(&self) {
        let _ = self.tx.send(IndexTask::RebuildAll);
    }

    pub fn optimize_sync(&self) {
        if let Some(ref h) = self.handle {
            h.optimize();
        }
    }
}
