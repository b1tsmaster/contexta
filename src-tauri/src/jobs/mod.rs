pub mod explore;
#[allow(dead_code)]
pub mod repo_init;

use std::fs;
use std::sync::Arc;

use chrono::{DateTime, Local};
use contexta_core::inbox::{create_todo, TodoScope};
use contexta_core::paths::Home;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;

use crate::llm::runtime::LlmRuntime;

#[derive(Debug, Clone)]
pub enum JobKind {
    RepoInit { repo_id: String },
    #[allow(dead_code)]
    ReviewDoc { uri: String },
    #[allow(dead_code)]
    WallRefresh { project: String },
    #[allow(dead_code)]
    Thought { project: String },
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: String,
    pub kind: JobKind,
    #[allow(dead_code)]
    pub created: DateTime<Local>,
    pub attempts: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub id: String,
    pub kind: String,
    pub stage: String,
    pub message: String,
}

#[derive(Clone)]
pub struct JobQueue {
    tx: mpsc::UnboundedSender<Job>,
}

impl JobQueue {
    pub fn spawn(
        home: Home,
        llm: LlmRuntime,
        index: crate::index_worker::IndexService,
        sessions: explore::ExploreSessionStore,
        app: AppHandle,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<Job>();
        let queue_tx = tx.clone();
        let home_worker = home.clone();

        tauri::async_runtime::spawn(async move {
            while let Some(mut job) = rx.recv().await {
                match job.kind.clone() {
                    JobKind::RepoInit { repo_id } => {
                        let emit = |stage: &str, msg: &str| {
                            let _ = app.emit(
                                "job://progress",
                                JobProgress {
                                    id: job.id.clone(),
                                    kind: format!("repo_init:{repo_id}"),
                                    stage: stage.to_string(),
                                    message: msg.to_string(),
                                },
                            );
                        };
                        let emit_ev = |ev: &contexta_core::explore::ExploreEvent| {
                            let _ = app.emit("explore://event", ev);
                        };
                        emit("profiling", "正在扫描文件夹...");
                        let client = llm.client().await;
                        match explore::run_explore_job(
                            &home_worker,
                            &repo_id,
                            client.as_ref(),
                            index.handle(),
                            Some(&sessions),
                            &emit,
                            &emit_ev,
                        )
                        .await
                        {
                            Ok(written_uris) => {
                                if !written_uris.is_empty() {
                                    index.notify_docs_changed(written_uris.clone());
                                }
                                emit("done", "探索完成");
                                let _ = app.emit("registry://changed", json!({}));
                                let _ = app.emit("kb://changed", json!({ "uris": written_uris }));
                                let _ = app.emit("inbox://changed", json!({}));
                            }
                            Err(e) => {
                                tracing::error!("Explore job failed for {repo_id}: {e}");
                                let err_ev = contexta_core::explore::ExploreEvent::new(
                                    &repo_id,
                                    "error",
                                    "error",
                                    "探索任务出错",
                                    &e,
                                );
                                sessions.push_event(&err_ev);
                                sessions.finish_err(&repo_id, e.clone());
                                let _ = app.emit("explore://event", &err_ev);
                                job.attempts += 1;
                                if job.attempts <= 2 {
                                    let _ = queue_tx.send(job);
                                } else {
                                    emit("error", &e);
                                    let _ = create_todo(
                                        &home_worker,
                                        "job_failed",
                                        TodoScope {
                                            kind: "repo".to_string(),
                                            id: Some(repo_id.clone()),
                                            slug: None,
                                        },
                                        &format!("文件夹「{repo_id}」探索初始化失败"),
                                        &format!("重试 2 次后仍失败：\n\n```\n{e}\n```"),
                                        json!({
                                            "job_kind": "repo_init",
                                            "repo_id": repo_id,
                                            "error": e,
                                        }),
                                        "system",
                                    );
                                    let _ = app.emit("inbox://changed", json!({}));
                                }
                            }
                        }
                    }
                    other => {
                        tracing::info!("Ignoring reserved job kind: {other:?}");
                    }
                }
            }
        });

        let jq = Self { tx };
        jq.scan_needs_init(&home);
        jq
    }

    pub fn enqueue_repo_init(&self, repo_id: String) {
        let id = format!(
            "repo-init-{}-{}",
            repo_id,
            Local::now().format("%Y%m%d%H%M%S")
        );
        let _ = self.tx.send(Job {
            id,
            kind: JobKind::RepoInit { repo_id },
            created: Local::now(),
            attempts: 0,
        });
    }

    pub fn scan_needs_init(&self, home: &Home) {
        let repos_dir = home.repos_dir();
        let Ok(entries) = fs::read_dir(&repos_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let repo_id = entry.file_name().to_string_lossy().to_string();
            let marker = home.repo_needs_init_marker(&repo_id);
            if marker.exists() {
                self.enqueue_repo_init(repo_id);
            }
        }
    }
}

/// Reserved hook for future `ReviewDoc` subconscious tasks.
pub fn on_docs_changed(uris: &[String]) {
    if !uris.is_empty() {
        tracing::debug!("jobs::on_docs_changed (reserved): {:?}", uris);
    }
}

// Keep Arc imported only if needed in future
#[allow(dead_code)]
type _ReservedArc = Arc<()>;
