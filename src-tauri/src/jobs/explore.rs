use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use contexta_core::config::Config;
use contexta_core::doc::now_rfc3339;
use contexta_core::explore::{
    apply_explore_plan, profile_folder, EmbeddedExploreBackend, ExploreBackend, ExploreContext,
    ExploreEvent, ExploreRunnerOptions, FolderKind,
};
use contexta_core::fsutil::write_text_atomic;
use contexta_core::inbox::{create_todo, TodoScope};
use contexta_core::index::IndexHandle;
use contexta_core::llm::LlmClient;
use contexta_core::paths::Home;
use contexta_core::registry::Registry;
use serde::Serialize;
use serde_json::json;

const MAX_EVENTS_PER_SESSION: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreSession {
    pub repo_id: String,
    pub repo_name: String,
    pub source_kind: String,
    pub status: String, // "running" | "done" | "error"
    pub phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<usize>,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    pub events: Vec<ExploreEvent>,
    pub written_uris: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct ExploreSessionStore {
    inner: Arc<Mutex<HashMap<String, ExploreSession>>>,
}

impl ExploreSessionStore {
    pub fn start_session(&self, repo_id: &str, repo_name: &str) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(
            repo_id.to_string(),
            ExploreSession {
                repo_id: repo_id.to_string(),
                repo_name: repo_name.to_string(),
                source_kind: String::new(),
                status: "running".to_string(),
                phase: "profiling".to_string(),
                step: None,
                max_steps: None,
                started_at: now_rfc3339(),
                finished_at: None,
                events: Vec::new(),
                written_uris: Vec::new(),
                error: None,
            },
        );
    }

    pub fn set_source_kind(&self, repo_id: &str, kind: &str) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = map.get_mut(repo_id) {
            s.source_kind = kind.to_string();
        }
    }

    pub fn push_event(&self, ev: &ExploreEvent) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(ev.repo_id.clone()).or_insert_with(|| ExploreSession {
            repo_id: ev.repo_id.clone(),
            repo_name: ev.repo_id.clone(),
            source_kind: String::new(),
            status: "running".to_string(),
            phase: ev.phase.clone(),
            step: ev.step,
            max_steps: ev.max_steps,
            started_at: ev.timestamp.clone(),
            finished_at: None,
            events: Vec::new(),
            written_uris: Vec::new(),
            error: None,
        });
        entry.phase = ev.phase.clone();
        if ev.step.is_some() {
            entry.step = ev.step;
        }
        if ev.max_steps.is_some() {
            entry.max_steps = ev.max_steps;
        }
        if entry.events.len() >= MAX_EVENTS_PER_SESSION {
            entry.events.remove(0);
        }
        entry.events.push(ev.clone());
    }

    pub fn finish_ok(&self, repo_id: &str, written_uris: Vec<String>) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = map.get_mut(repo_id) {
            s.status = "done".to_string();
            s.phase = "done".to_string();
            s.finished_at = Some(now_rfc3339());
            s.written_uris = written_uris;
        }
    }

    pub fn finish_err(&self, repo_id: &str, error: String) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = map.get_mut(repo_id) {
            s.status = "error".to_string();
            s.phase = "error".to_string();
            s.finished_at = Some(now_rfc3339());
            s.error = Some(error);
        }
    }

    pub fn list(&self) -> Vec<ExploreSession> {
        let map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<ExploreSession> = map.values().cloned().collect();
        list.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        list
    }
}

/// End-to-end folder/repo exploration job:
/// 0. Deterministic FolderProfile -> cached in `facts.json` & persisted to `registry.json`
/// 1. If the folder contains code and `index` is available, reconcile its CodeGraph (bounded budget)
/// 2. Run `EmbeddedExploreBackend` (Cloud Native Tool Calling OR Local Guided Prompt-JSON)
/// 3. Apply dynamic draft plan (`can_overwrite()` safe), notify IndexService, create `repo_init_review` todo
pub async fn run_explore_job<F, E>(
    home: &Home,
    repo_id: &str,
    client: Option<&LlmClient>,
    index: Option<Arc<IndexHandle>>,
    sessions: Option<&ExploreSessionStore>,
    progress: F,
    on_event: E,
) -> Result<Vec<String>, String>
where
    F: Fn(&str, &str) + Send + Sync,
    E: Fn(&ExploreEvent) + Send + Sync,
{
    let reg = Registry::load(home).map_err(|e| e.to_string())?;
    let repo = reg
        .repo(repo_id)
        .ok_or_else(|| format!("资料源/仓库不存在: {repo_id}"))?
        .clone();

    if let Some(s) = sessions {
        s.start_session(repo_id, &repo.name);
    }

    let root = Path::new(&repo.path);
    if !root.exists() {
        return Err(format!("路径不存在: {}", repo.path));
    }

    let emit_ev = |ev: &ExploreEvent| {
        if let Some(s) = sessions {
            s.push_event(ev);
        }
        on_event(ev);
    };

    // Phase 0: Deterministic folder profiling
    progress("profiling", "正在扫描文件夹画像...");
    emit_ev(&ExploreEvent::new(
        repo_id,
        "profiling",
        "stage",
        "扫描文件夹画像",
        format!("正在分析目录 {} 的文件类型分布、标签与入口文件。", repo.path),
    ));
    let profile = profile_folder(root).map_err(|e| e.to_string())?;
    let facts_json = serde_json::to_string_pretty(&profile).map_err(|e| e.to_string())?;
    write_text_atomic(&home.repo_facts_cache(repo_id), &format!("{facts_json}\n"))
        .map_err(|e| e.to_string())?;

    if let Some(s) = sessions {
        s.set_source_kind(repo_id, profile.primary_kind.as_str());
    }
    let _ = Registry::update_repo_meta(home, repo_id, profile.primary_kind.as_str(), profile.is_git);

    emit_ev(&ExploreEvent::new(
        repo_id,
        "profiling",
        "tool_result",
        format!("画像识别完成：{}", profile.primary_kind.as_str()),
        format!(
            "共扫描 {} 个文件 | 代码 {} / 文档 {} / 3D {} / 媒体 {}\n标签：{}",
            profile.total_files,
            profile.stats.code.files,
            profile.stats.docs.files,
            profile.stats.creative_3d.files,
            profile.stats.media.files,
            if profile.tags.is_empty() {
                "无".to_string()
            } else {
                profile.tags.join(", ")
            }
        ),
    ));

    // Optional Phase 0.5: Build CodeGraph index for code/mixed sources (bounded budget)
    if profile.has_code() {
        if let Some(ref idx) = index {
            if !idx.is_readonly() {
                progress("indexing", "正在建立 CodeGraph 代码索引...");
                emit_ev(&ExploreEvent::new(
                    repo_id,
                    "indexing",
                    "stage",
                    "构建 CodeGraph 代码索引",
                    "正在使用 tree-sitter 解析符号定义、导入与调用关系，便于后续精准探索。",
                ));
                let idx_c = idx.clone();
                let reg_c = reg.clone();
                let rid = repo_id.to_string();
                let _ = tokio::time::timeout(
                    Duration::from_secs(20),
                    tokio::task::spawn_blocking(move || {
                        let _ = contexta_core::index::sync::reconcile_repo(&idx_c, &reg_c, &rid, |_| {});
                    }),
                )
                .await;
            }
        }
    }

    let cfg = Config::load(home).unwrap_or_default();
    let is_cloud = cfg.llm.is_cloud();
    let ctx_size = cfg.llm.effective_ctx_size();
    let doc_author = if client.is_some() {
        if is_cloud { "cloud" } else { "minicpm" }
    } else {
        "explore"
    };

    let mut opts = if is_cloud {
        ExploreRunnerOptions::for_cloud(ctx_size)
    } else {
        ExploreRunnerOptions::for_local(ctx_size)
    };
    opts.tool_call_mode = if cfg.llm.prefers_prompt_json_tools() {
        contexta_core::llm::ToolCallMode::PromptJson
    } else {
        contexta_core::llm::ToolCallMode::Native
    };

    let vision_client = LlmClient::from_vision_config(&cfg.llm, home)
        .ok()
        .flatten();

    let ctx = ExploreContext {
        home,
        repo_id,
        root,
        profile: &profile,
        index: index.clone(),
        llm: client,
        vision_client,
        blender_path: cfg.llm.blender_path.clone(),
        doc_author,
        opts,
    };

    // Phase 1 & 2: Run embedded explore backend
    let backend = EmbeddedExploreBackend;
    let output = backend
        .explore_with_events(&ctx, &progress, &emit_ev)
        .await
        .map_err(|e| e.to_string())?;

    // Phase 3: Persist draft documents
    progress("writing", "正在写入知识草稿...");
    emit_ev(&ExploreEvent::new(
        repo_id,
        "writing",
        "stage",
        "写入知识草稿",
        format!("正在保存 {} 篇草稿文档到知识库并更新检索索引。", output.plan.docs.len()),
    ));
    let reg_fresh = Registry::load(home).map_err(|e| e.to_string())?;
    let written_uris = apply_explore_plan(home, &reg_fresh, repo_id, &output.plan, doc_author)
        .map_err(|e| e.to_string())?;

    emit_ev(&ExploreEvent::new(
        repo_id,
        "done",
        "done",
        format!("探索完成 · 已生成 {} 篇草稿", written_uris.len()),
        written_uris.join("\n"),
    ));
    if let Some(s) = sessions {
        s.finish_ok(repo_id, written_uris.clone());
    }

    // Remove needs_init marker
    let marker = home.repo_needs_init_marker(repo_id);
    if marker.exists() {
        let _ = fs::remove_file(marker);
    }

    // Create review todo in TodoBell
    let kind_label = match profile.primary_kind {
        FolderKind::Code => "代码仓库",
        FolderKind::Docs => "文档文件夹",
        FolderKind::Creative3D => "3D / 创意资产目录",
        FolderKind::Media => "媒体素材目录",
        FolderKind::Mixed => "混合文件夹",
        FolderKind::Unknown => "文件夹",
    };

    let note = if output.llm_used && !output.fallback_synthesis {
        if is_cloud {
            format!(
                "云端大模型 Explore Agent 已完成「{kind_label}」探索（{} 步），生成以下草稿文档，请抽查确认：",
                output.steps_taken
            )
        } else {
            format!(
                "本地小模型 Explore Agent 已完成「{kind_label}」引导探索（{} 步），生成以下草稿文档，请抽查确认：",
                output.steps_taken
            )
        }
    } else if output.llm_used {
        format!(
            "模型未返回有效结构化计划，已回退使用确定性线索为「{kind_label}」生成以下草稿文档，可抽查或点击「重新生成」："
        )
    } else {
        format!(
            "模型当前未启动/不可用，已先为「{kind_label}」生成确定性扫描草稿，待模型就绪后可点击「重新生成」："
        )
    };

    let tags_line = if profile.tags.is_empty() {
        String::new()
    } else {
        format!("\n\n识别标签：{}", profile.tags.iter().map(|t| format!("`{t}`")).collect::<Vec<_>>().join(" "))
    };
    let list_md = written_uris
        .iter()
        .map(|u| format!("- [{u}]({u})"))
        .collect::<Vec<_>>()
        .join("\n");
    let body = format!("{note}{tags_line}\n\n{list_md}\n\n（生成时间：{}）", now_rfc3339());

    create_todo(
        home,
        "repo_init_review",
        TodoScope {
            kind: "repo".to_string(),
            id: Some(repo_id.to_string()),
            slug: None,
        },
        &format!("请确认{kind_label}「{}」的探索草稿", repo.name),
        &body,
        json!({
            "repo_id": repo_id,
            "source_kind": profile.primary_kind.as_str(),
            "tags": profile.tags,
            "docs": written_uris,
            "llm_used": output.llm_used,
            "fallback_synthesis": output.fallback_synthesis,
            "steps_taken": output.steps_taken,
        }),
        doc_author,
    )
    .map_err(|e| e.to_string())?;

    Ok(written_uris)
}
