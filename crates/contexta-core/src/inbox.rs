use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use chrono::Local;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use serde_yml::Value as YamlValue;

use crate::doc::now_rfc3339;
use crate::error::{CoreError, Result};
use crate::fsutil::{with_lock, write_text_atomic};
use crate::paths::Home;
use crate::registry::Registry;
use crate::store::Store;
use crate::uri::Uri;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoScope {
    pub kind: String, // "repo" | "project" | "global"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoResolution {
    pub action: String,
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub id: String,
    #[serde(rename = "type")]
    pub todo_type: String,
    pub scope: TodoScope,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub payload: JsonValue,
    pub status: String, // "pending" | "resolved"
    pub created: String,
    pub created_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<TodoResolution>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TodoFilter {
    pub project: Option<String>,
    pub foundation: Option<bool>,
    pub ungrouped: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolveOutcome {
    pub todo: Todo,
    /// If non-empty, caller (desktop app) should enqueue a follow-up job (e.g., RepoInit).
    pub enqueue_repo_init: Option<String>,
    pub changed_uris: Vec<String>,
}

pub fn generate_todo_id() -> String {
    let ts = Local::now().format("%Y%m%d-%H%M%S");
    let r: u16 = rand::rng().random();
    format!("{ts}-{r:04x}")
}

pub fn create_todo(
    home: &Home,
    todo_type: &str,
    scope: TodoScope,
    title: &str,
    body: &str,
    payload: JsonValue,
    created_by: &str,
) -> Result<Todo> {
    home.ensure_layout()?;
    let todo = Todo {
        id: generate_todo_id(),
        todo_type: todo_type.to_string(),
        scope,
        title: title.to_string(),
        body: body.to_string(),
        payload,
        status: "pending".to_string(),
        created: now_rfc3339(),
        created_by: created_by.to_string(),
        resolution: None,
    };
    with_lock(home, || {
        let path = home.inbox_dir().join(format!("{}.json", todo.id));
        let json = serde_json::to_string_pretty(&todo)?;
        write_text_atomic(&path, &format!("{json}\n"))?;
        Ok(todo)
    })
}

pub fn list_pending(home: &Home) -> Result<Vec<Todo>> {
    let dir = home.inbox_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut todos = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(todo) = serde_json::from_str::<Todo>(&raw) else {
            continue;
        };
        if todo.status == "pending" {
            todos.push(todo);
        }
    }
    todos.sort_by(|a, b| b.created.cmp(&a.created));
    Ok(todos)
}

pub fn list_filtered(home: &Home, reg: &Registry, filter: &TodoFilter) -> Result<Vec<Todo>> {
    let all = list_pending(home)?;
    let out = all
        .into_iter()
        .filter(|t| matches_filter(t, reg, filter))
        .collect();
    Ok(out)
}

pub fn matches_filter(todo: &Todo, reg: &Registry, filter: &TodoFilter) -> bool {
    if filter.foundation.unwrap_or(false) {
        return todo.scope.kind == "global";
    }
    if let Some(ref slug) = filter.project {
        if todo.scope.kind == "global" {
            return true;
        }
        if todo.scope.kind == "project" && todo.scope.slug.as_deref() == Some(slug.as_str()) {
            return true;
        }
        if todo.scope.kind == "repo" {
            if let (Some(rid), Some(proj)) = (todo.scope.id.as_deref(), reg.project(slug)) {
                return proj.repos.iter().any(|r| r == rid);
            }
        }
        return false;
    }
    if filter.ungrouped.unwrap_or(false) {
        if todo.scope.kind == "repo" {
            if let Some(rid) = todo.scope.id.as_deref() {
                return reg.projects_for_repo(rid).is_empty();
            }
        }
        return false;
    }
    true
}

pub fn pending_count_for_project(todos: &[Todo], reg: &Registry, slug: &str) -> usize {
    let f = TodoFilter {
        project: Some(slug.to_string()),
        ..Default::default()
    };
    todos.iter().filter(|t| matches_filter(t, reg, &f)).count()
}

pub fn pending_count_for_repo(todos: &[Todo], repo_id: &str) -> usize {
    todos
        .iter()
        .filter(|t| t.scope.kind == "repo" && t.scope.id.as_deref() == Some(repo_id))
        .count()
}

pub fn propose_foundation(
    home: &Home,
    uri_str: &str,
    reason: &str,
    evidence: Option<&str>,
    suggested_path: Option<&str>,
    author: &str,
) -> Result<Todo> {
    let uri = Uri::parse(uri_str)?;
    if matches!(uri, Uri::Foundation { .. }) {
        return Err(CoreError::InvalidArgument(
            "该文档已经在基石层中".to_string(),
        ));
    }

    let reg = Registry::load(home)?;
    let store = Store::new(home, &reg);
    let mut doc = store.read(&uri)?;

    if doc
        .extra
        .get(YamlValue::String("foundation_rejected".into()))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Err(CoreError::Conflict("用户此前已拒绝将此文档移入基石层".to_string()));
    }
    if doc.meta.generality == "candidate" {
        return Err(CoreError::Conflict("该文档已在等待用户确认移入基石层".to_string()));
    }

    let file_name = uri.rel().rsplit('/').next().unwrap_or("doc.md");
    let default_target = format!("knowledge/{file_name}");
    let target = suggested_path
        .map(|s| s.trim().trim_start_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_target);

    // Validate suggested target URI
    let _ = Uri::parse(&format!("ctxa://foundation/{target}"))?;

    doc.meta.generality = "candidate".to_string();
    doc.meta.updated = Some(now_rfc3339());
    store.write_doc_exact(&uri, &doc)?;

    let scope = match &uri {
        Uri::Repo { id, .. } => TodoScope {
            kind: "repo".to_string(),
            id: Some(id.clone()),
            slug: None,
        },
        Uri::Project { slug, .. } => TodoScope {
            kind: "project".to_string(),
            id: None,
            slug: Some(slug.clone()),
        },
        Uri::Foundation { .. } => TodoScope {
            kind: "global".to_string(),
            id: None,
            slug: None,
        },
    };

    let mut body = format!("**判断**：{reason}");
    if let Some(ev) = evidence {
        if !ev.trim().is_empty() {
            body.push_str(&format!("\n\n**依据**：{ev}"));
        }
    }
    body.push_str(&format!("\n\n**原文档**：[{title}]({uri})", title = doc.meta.title));

    let payload = json!({
        "uri": uri.to_string(),
        "reason": reason,
        "evidence": evidence.unwrap_or(""),
        "suggested_path": target,
    });

    create_todo(
        home,
        "foundation_proposal",
        scope,
        &format!("建议将「{}」移入基石层", doc.meta.title),
        &body,
        payload,
        author,
    )
}

pub fn resolve(
    home: &Home,
    id: &str,
    action: &str,
    params: &HashMap<String, String>,
) -> Result<ResolveOutcome> {
    let todo_path = home.inbox_dir().join(format!("{id}.json"));
    if !todo_path.exists() {
        return Err(CoreError::NotFound(format!("待办不存在: {id}")));
    }

    let raw = fs::read_to_string(&todo_path)?;
    let mut todo: Todo = serde_json::from_str(&raw)?;
    let reg = Registry::load(home)?;
    let store = Store::new(home, &reg);

    let note: Option<String>;
    let mut enqueue_repo_init: Option<String> = None;
    let mut changed_uris = Vec::new();

    match (todo.todo_type.as_str(), action) {
        (_, "dismiss") => {
            if todo.todo_type == "foundation_proposal" {
                if let Some(u_str) = todo.payload.get("uri").and_then(|v| v.as_str()) {
                    if let Ok(u) = Uri::parse(u_str) {
                        if let Ok(mut doc) = store.read(&u) {
                            doc.meta.generality = "project".to_string();
                            doc.meta.updated = Some(now_rfc3339());
                            let _ = store.write_doc_exact(&u, &doc);
                            changed_uris.push(u_str.to_string());
                        }
                    }
                }
            }
            note = Some("已忽略".to_string());
        }
        ("foundation_proposal", "accept") => {
            let old_uri_str = todo
                .payload
                .get("uri")
                .and_then(|v| v.as_str())
                .ok_or_else(|| CoreError::InvalidArgument("payload 缺少 uri".to_string()))?;
            let old_uri = Uri::parse(old_uri_str)?;
            let mut doc = store.read(&old_uri)?;

            let raw_target = params
                .get("target_path")
                .map(|s| s.as_str())
                .or_else(|| todo.payload.get("suggested_path").and_then(|v| v.as_str()))
                .unwrap_or("")
                .trim()
                .trim_start_matches('/');
            let file_name = old_uri.rel().rsplit('/').next().unwrap_or("doc.md");
            let base_rel = if raw_target.is_empty() {
                format!("knowledge/{file_name}")
            } else {
                raw_target.to_string()
            };

            let target_rel = pick_non_colliding_foundation_rel(home, &reg, &base_rel)?;
            let new_uri = Uri::parse(&format!("ctxa://foundation/{target_rel}"))?;
            let new_uri_str = new_uri.to_string();

            doc.meta.generality = "foundation".to_string();
            doc.meta.status = "active".to_string();
            doc.meta.updated = Some(now_rfc3339());
            doc.extra.remove(YamlValue::String("foundation_rejected".into()));
            store.write_doc_exact(&new_uri, &doc)?;

            // Delete original file cleanly — no redirect stub left behind
            let old_path = old_uri.to_path(home, &reg)?;
            if old_path.exists() {
                fs::remove_file(&old_path)?;
            }

            // Rewrite all references across the entire KB
            let rewritten_uris = store.rewrite_uri_references_with_uris(old_uri_str, &new_uri_str)?;
            let rewritten = rewritten_uris.len();
            changed_uris.push(old_uri_str.to_string());
            changed_uris.push(new_uri_str.clone());
            changed_uris.extend(rewritten_uris);
            note = Some(format!("已移入 {new_uri_str}，改写 {rewritten} 处引用文档"));
        }
        ("foundation_proposal", "reject") => {
            let uri_str = todo
                .payload
                .get("uri")
                .and_then(|v| v.as_str())
                .ok_or_else(|| CoreError::InvalidArgument("payload 缺少 uri".to_string()))?;
            let uri = Uri::parse(uri_str)?;
            let mut doc = store.read(&uri)?;
            doc.meta.generality = "project".to_string();
            doc.extra
                .insert(YamlValue::String("foundation_rejected".into()), YamlValue::Bool(true));
            doc.meta.updated = Some(now_rfc3339());
            store.write_doc_exact(&uri, &doc)?;
            changed_uris.push(uri_str.to_string());
            note = Some("保留在项目层".to_string());
        }
        ("repo_init_review", "accept") => {
            if let Some(docs) = todo.payload.get("docs").and_then(|v| v.as_array()) {
                for item in docs {
                    if let Some(u_str) = item.as_str() {
                        if let Ok(u) = Uri::parse(u_str) {
                            if let Ok(mut doc) = store.read(&u) {
                                if doc.meta.status == "draft"
                                    && matches!(
                                        doc.meta.author.as_deref(),
                                        Some("minicpm") | Some("cloud")
                                    )
                                {
                                    doc.meta.status = "active".to_string();
                                    doc.meta.updated = Some(now_rfc3339());
                                    let _ = store.write_doc_exact(&u, &doc);
                                    changed_uris.push(u_str.to_string());
                                }
                            }
                        }
                    }
                }
            }
            note = Some("已确认初始化草稿".to_string());
        }
        ("repo_init_review", "regenerate") => {
            let repo_id = todo
                .payload
                .get("repo_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            enqueue_repo_init = repo_id;
            note = Some("已触发重新生成".to_string());
        }
        ("job_failed", "retry") => {
            if let Some(repo_id) = todo.payload.get("repo_id").and_then(|v| v.as_str()) {
                enqueue_repo_init = Some(repo_id.to_string());
            }
            note = Some("已重新入队".to_string());
        }
        (_, "ack") => {
            note = Some("已阅".to_string());
        }
        _ => {
            return Err(CoreError::InvalidArgument(format!(
                "不支持的操作: type={}, action={action}",
                todo.todo_type
            )));
        }
    }

    todo.status = "resolved".to_string();
    todo.resolution = Some(TodoResolution {
        action: action.to_string(),
        at: now_rfc3339(),
        note,
    });

    archive_todo(home, &todo_path, &todo)?;
    Ok(ResolveOutcome {
        todo,
        enqueue_repo_init,
        changed_uris,
    })
}

fn archive_todo(home: &Home, old_path: &PathBuf, todo: &Todo) -> Result<()> {
    with_lock(home, || {
        let month = Local::now().format("%Y-%m").to_string();
        let archive_dir = home.inbox_archive_dir().join(month);
        fs::create_dir_all(&archive_dir)?;
        let dst = archive_dir.join(format!("{}.json", todo.id));
        let json = serde_json::to_string_pretty(todo)?;
        write_text_atomic(&dst, &format!("{json}\n"))?;
        if old_path.exists() {
            let _ = fs::remove_file(old_path);
        }
        Ok(())
    })
}

fn pick_non_colliding_foundation_rel(home: &Home, reg: &Registry, rel: &str) -> Result<String> {
    let base_uri = Uri::parse(&format!("ctxa://foundation/{rel}"))?;
    if !base_uri.to_path(home, reg)?.exists() {
        return Ok(rel.to_string());
    }
    let stem = rel.strip_suffix(".md").unwrap_or(rel);
    for n in 2..1000 {
        let candidate = format!("{stem}-{n}.md");
        let u = Uri::parse(&format!("ctxa://foundation/{candidate}"))?;
        if !u.to_path(home, reg)?.exists() {
            return Ok(candidate);
        }
    }
    Ok(format!("{stem}-x.md"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::WriteInput;
    use tempfile::TempDir;

    #[test]
    fn foundation_proposal_accept_deletes_old_and_rewrites_refs() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();
        let proj = Registry::create_project(&home, "Suite").unwrap();
        let rdir = tmp.path().join("repo-a");
        fs::create_dir_all(rdir.join(".git")).unwrap();
        Registry::add_repo(&home, &rdir, Some(&proj.slug)).unwrap();

        let reg = Registry::load(&home).unwrap();
        let store = Store::new(&home, &reg);

        let src_uri = Uri::parse("ctxa://repo/repo-a/knowledge/rust-err.md").unwrap();
        store
            .write(
                &src_uri,
                WriteInput {
                    title: "Rust 错误处理".into(),
                    content: "通用经验内容。".into(),
                    author: "codex".into(),
                    ..Default::default()
                },
            )
            .unwrap();

        // Another doc referencing src_uri in both related and body
        let ref_uri = Uri::parse("ctxa://repo/repo-a/knowledge/other.md").unwrap();
        let mut ref_doc = store
            .write(
                &ref_uri,
                WriteInput {
                    title: "引用文档".into(),
                    content: format!("参考 [错误处理]({src_uri})。"),
                    author: "codex".into(),
                    ..Default::default()
                },
            )
            .map(|_| store.read(&ref_uri).unwrap())
            .unwrap();
        ref_doc.meta.related.push(src_uri.to_string());
        store.write_doc_exact(&ref_uri, &ref_doc).unwrap();

        let todo = propose_foundation(
            &home,
            &src_uri.to_string(),
            "跨项目通用",
            Some("所有 Rust 项目都适用"),
            Some("knowledge/rust/error-handling.md"),
            "codex",
        )
        .unwrap();

        let outcome = resolve(&home, &todo.id, "accept", &HashMap::new()).unwrap();
        assert_eq!(outcome.todo.status, "resolved");

        // Old file MUST be deleted
        assert!(!src_uri.to_path(&home, &reg).unwrap().exists());

        // New file MUST exist in foundation
        let new_uri = Uri::parse("ctxa://foundation/knowledge/rust/error-handling.md").unwrap();
        let moved = store.read(&new_uri).unwrap();
        assert_eq!(moved.meta.generality, "foundation");
        assert_eq!(moved.meta.status, "active");

        // Reference MUST be rewritten
        let updated_ref = store.read(&ref_uri).unwrap();
        assert!(updated_ref.body.contains("ctxa://foundation/knowledge/rust/error-handling.md"));
        assert!(!updated_ref.body.contains(&src_uri.to_string()));
        assert_eq!(
            updated_ref.meta.related,
            vec!["ctxa://foundation/knowledge/rust/error-handling.md".to_string()]
        );
    }

    #[test]
    fn foundation_proposal_reject_and_dismiss() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();
        let rdir = tmp.path().join("repo-b");
        fs::create_dir_all(rdir.join(".git")).unwrap();
        Registry::add_repo(&home, &rdir, None).unwrap();
        let reg = Registry::load(&home).unwrap();
        let store = Store::new(&home, &reg);

        let u = Uri::parse("ctxa://repo/repo-b/knowledge/tip.md").unwrap();
        store
            .write(
                &u,
                WriteInput {
                    title: "Tip".into(),
                    content: "body".into(),
                    author: "codex".into(),
                    ..Default::default()
                },
            )
            .unwrap();

        // Dismiss allows re-proposing
        let t1 = propose_foundation(&home, &u.to_string(), "r", None, None, "codex").unwrap();
        resolve(&home, &t1.id, "dismiss", &HashMap::new()).unwrap();
        assert_eq!(store.read(&u).unwrap().meta.generality, "project");

        // Reject blocks re-proposing
        let t2 = propose_foundation(&home, &u.to_string(), "r", None, None, "codex").unwrap();
        resolve(&home, &t2.id, "reject", &HashMap::new()).unwrap();
        let err = propose_foundation(&home, &u.to_string(), "r", None, None, "codex").unwrap_err();
        assert_eq!(err.code(), "CONFLICT");
    }
}
