use std::path::Path;

use serde_json::{json, Value};

use crate::context::build_context;
use crate::error::{CoreError, Result};
use crate::inbox::propose_foundation;
use crate::paths::Home;
use crate::registry::Registry;
use crate::search::search_docs;
use crate::stats::UsageStats;
use crate::store::{Scope, Store, WriteInput};
use crate::uri::Uri;

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "get_context",
            "description": "开始任务前调用，返回分层上下文包（基石层用户偏好、当前仓库、所属项目、文档索引）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cwd": { "type": "string", "description": "当前工作目录的绝对路径" },
                    "task": { "type": "string", "description": "本次任务的简述（可选）" },
                    "max_chars": { "type": "integer", "default": 12000, "minimum": 2000, "maximum": 60000 }
                },
                "required": ["cwd"]
            }
        }),
        json!({
            "name": "list_docs",
            "description": "列出指定层（foundation / project / repo）的知识文档索引。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "enum": ["foundation", "project", "repo"] },
                    "target": { "type": "string", "description": "project slug 或 repo id；不填则根据 cwd 推断" },
                    "cwd": { "type": "string" },
                    "include_deprecated": { "type": "boolean", "default": false }
                },
                "required": ["scope"]
            }
        }),
        json!({
            "name": "read_doc",
            "description": "读取一份知识文档原文（含 frontmatter 与 updated 时间戳）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "uri": { "type": "string", "description": "文档 URI，例如 ctx://repo/contexta/repo.md" }
                },
                "required": ["uri"]
            }
        }),
        json!({
            "name": "search",
            "description": "在知识库中按关键词检索文档（支持中英文与中文 2-gram）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "cwd": { "type": "string" },
                    "scopes": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["foundation", "project", "repo", "all"] },
                        "default": ["repo", "project", "foundation"]
                    },
                    "limit": { "type": "integer", "default": 10, "maximum": 50 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "write_doc",
            "description": "创建或更新一份知识文档。禁止直接写入 ctx://foundation/knowledge/（请改用 propose_foundation）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "uri": { "type": "string" },
                    "title": { "type": "string" },
                    "content": { "type": "string", "description": "Markdown 正文，不含 frontmatter" },
                    "kind": { "type": "string" },
                    "summary": { "type": "string" },
                    "terms": { "type": "array", "items": { "type": "string" } },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "status": { "type": "string", "enum": ["draft", "active", "deprecated"] },
                    "author": { "type": "string", "description": "调用方标识，如 claude-code、codex" },
                    "base_updated": { "type": "string", "description": "read_doc 时看到的 updated，用于冲突检测" }
                },
                "required": ["uri", "title", "content", "author"]
            }
        }),
        json!({
            "name": "deprecate_doc",
            "description": "将文档标记为 deprecated（不删除）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "uri": { "type": "string" },
                    "reason": { "type": "string" },
                    "replaced_by": { "type": "string" },
                    "author": { "type": "string" }
                },
                "required": ["uri", "reason", "author"]
            }
        }),
        json!({
            "name": "propose_foundation",
            "description": "提议将某条仓库层/项目层文档移入基石层（提交给用户确认，不直接修改基石层）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "uri": { "type": "string" },
                    "reason": { "type": "string", "description": "判断结果：为什么认为它是通用的" },
                    "evidence": { "type": "string", "description": "依据" },
                    "suggested_path": { "type": "string", "description": "建议的基石层相对路径，如 knowledge/rust/error-handling.md" },
                    "author": { "type": "string" }
                },
                "required": ["uri", "reason", "author"]
            }
        }),
        json!({
            "name": "register_repo",
            "description": "注册一个 git 仓库到 Contexta 知识库。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "project": { "type": "string", "description": "加入的项目 slug（可选）" }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "list_projects",
            "description": "列出所有项目及其包含的仓库，以及未分组的仓库。",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
    ]
}

/// Handle a single JSON-RPC 2.0 MCP request. Returns `None` for notifications.
pub fn handle_jsonrpc(home: &Home, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let resp = match method {
        "initialize" => {
            let client_proto = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": client_proto,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "contexta",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_definitions() }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            tracing::info!("MCP tools/call: {name}");
            let (text, is_error) = call_tool(home, name, &args);
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "isError": is_error
                }
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        }),
    };
    Some(resp)
}

/// Returns `(text, is_error)`.
pub fn call_tool(home: &Home, name: &str, args: &Value) -> (String, bool) {
    let result = match name {
        "get_context" => handle_get_context(home, args),
        "list_docs" => handle_list_docs(home, args),
        "read_doc" => handle_read_doc(home, args),
        "search" => handle_search(home, args),
        "write_doc" => handle_write_doc(home, args),
        "deprecate_doc" => handle_deprecate_doc(home, args),
        "propose_foundation" => handle_propose_foundation(home, args),
        "register_repo" => handle_register_repo(home, args),
        "list_projects" => handle_list_projects(home),
        _ => Err(CoreError::InvalidArgument(format!("未知工具: {name}"))),
    };

    match result {
        Ok(text) => (text, false),
        Err(e) => (e.to_string(), true),
    }
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CoreError::InvalidArgument(format!("缺少必填参数: {key}")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

fn opt_str_vec(args: &Value, key: &str) -> Option<Vec<String>> {
    args.get(key).and_then(|v| v.as_array()).map(|arr| {
        arr.iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect()
    })
}

fn handle_get_context(home: &Home, args: &Value) -> Result<String> {
    let cwd = Path::new(req_str(args, "cwd")?);
    let task = opt_str(args, "task");
    let max_chars = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(12000) as usize;
    let reg = Registry::load(home)?;
    build_context(home, &reg, cwd, task, max_chars)
}

fn handle_list_docs(home: &Home, args: &Value) -> Result<String> {
    let scope_str = req_str(args, "scope")?;
    let target = opt_str(args, "target");
    let cwd = opt_str(args, "cwd");
    let include_deprecated = args
        .get("include_deprecated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let reg = Registry::load(home)?;
    let scope = match scope_str {
        "foundation" => Scope::Foundation,
        "repo" => {
            if let Some(t) = target {
                Scope::Repo(t.to_string())
            } else if let Some(c) = cwd {
                let ctx = reg.resolve_cwd(Path::new(c))?;
                Scope::Repo(ctx.repo.id)
            } else {
                return Err(CoreError::InvalidArgument("scope=repo 需要提供 target 或 cwd".to_string()));
            }
        }
        "project" => {
            if let Some(t) = target {
                Scope::Project(t.to_string())
            } else if let Some(c) = cwd {
                let ctx = reg.resolve_cwd(Path::new(c))?;
                let first = ctx
                    .projects
                    .first()
                    .ok_or_else(|| CoreError::NotFound("当前仓库不属于任何项目".to_string()))?;
                Scope::Project(first.slug.clone())
            } else {
                return Err(CoreError::InvalidArgument("scope=project 需要提供 target 或 cwd".to_string()));
            }
        }
        _ => return Err(CoreError::InvalidArgument(format!("无效 scope: {scope_str}"))),
    };

    let store = Store::new(home, &reg);
    let docs = store.list(scope, include_deprecated)?;

    let mut md = String::from("| URI | 标题 | 类型 | 摘要 | 状态 | 更新时间 |\n|---|---|---|---|---|---|\n");
    let mut json_rows = Vec::new();
    for d in &docs {
        let sum = d.summary.as_deref().unwrap_or("").replace('|', "\\|");
        let upd = d.updated.as_deref().unwrap_or("");
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            d.uri, d.title, d.kind, sum, d.status, upd
        ));
        json_rows.push(json!({
            "uri": d.uri,
            "title": d.title,
            "kind": d.kind,
            "summary": d.summary,
            "status": d.status,
            "updated": d.updated,
        }));
    }
    Ok(format!(
        "{md}\n```json\n{}\n```",
        serde_json::to_string_pretty(&json_rows).unwrap_or_default()
    ))
}

fn handle_read_doc(home: &Home, args: &Value) -> Result<String> {
    let uri_str = req_str(args, "uri")?;
    let uri = Uri::parse(uri_str)?;
    let reg = Registry::load(home)?;
    let store = Store::new(home, &reg);
    let (doc, raw) = store.read_raw(&uri)?;

    if let Err(e) = UsageStats::record_read(home, uri_str) {
        tracing::warn!("record_read failed for {uri_str}: {e}");
    }

    let updated = doc.meta.updated.as_deref().unwrap_or("");
    Ok(format!("<!-- uri: {uri_str} | updated: {updated} -->\n{raw}"))
}

fn handle_search(home: &Home, args: &Value) -> Result<String> {
    let query = req_str(args, "query")?;
    let cwd = opt_str(args, "cwd").map(Path::new);
    let scopes = opt_str_vec(args, "scopes").unwrap_or_else(|| {
        vec!["repo".to_string(), "project".to_string(), "foundation".to_string()]
    });
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
    let reg = Registry::load(home)?;
    let hits = search_docs(home, &reg, query, &scopes, cwd, limit)?;

    if hits.is_empty() {
        return Ok(format!("未找到与「{query}」匹配的文档。"));
    }

    let mut md = format!("找到 {} 条结果：\n\n", hits.len());
    for h in &hits {
        md.push_str(&format!(
            "- **{}** (`{}` · 分数 {})\n  {}\n",
            h.title, h.uri, h.score, h.snippet
        ));
    }
    Ok(format!(
        "{md}\n```json\n{}\n```",
        serde_json::to_string_pretty(&hits).unwrap_or_default()
    ))
}

fn handle_write_doc(home: &Home, args: &Value) -> Result<String> {
    let uri = Uri::parse(req_str(args, "uri")?)?;
    let title = req_str(args, "title")?.to_string();
    let content = args
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| CoreError::InvalidArgument("缺少必填参数: content".to_string()))?
        .to_string();
    let author = req_str(args, "author")?.to_string();

    let input = WriteInput {
        title,
        content,
        kind: opt_str(args, "kind").map(|s| s.to_string()),
        summary: opt_str(args, "summary").map(|s| s.to_string()),
        terms: opt_str_vec(args, "terms"),
        tags: opt_str_vec(args, "tags"),
        status: opt_str(args, "status").map(|s| s.to_string()),
        author,
        base_updated: opt_str(args, "base_updated").map(|s| s.to_string()),
    };

    let reg = Registry::load(home)?;
    let store = Store::new(home, &reg);
    let res = store.write(&uri, input)?;
    Ok(format!(
        "已{} `{}`（updated: {}）\n\n```json\n{}\n```",
        if res.created { "创建" } else { "更新" },
        res.uri,
        res.updated,
        serde_json::to_string_pretty(&res).unwrap_or_default()
    ))
}

fn handle_deprecate_doc(home: &Home, args: &Value) -> Result<String> {
    let uri = Uri::parse(req_str(args, "uri")?)?;
    let reason = req_str(args, "reason")?;
    let replaced_by = match opt_str(args, "replaced_by") {
        Some(s) if !s.is_empty() => Some(Uri::parse(s)?),
        _ => None,
    };
    let author = req_str(args, "author")?;
    let reg = Registry::load(home)?;
    let store = Store::new(home, &reg);
    store.deprecate(&uri, reason, replaced_by.as_ref(), author)?;
    Ok(format!("已将 `{uri}` 标记为 deprecated。"))
}

fn handle_propose_foundation(home: &Home, args: &Value) -> Result<String> {
    let uri = req_str(args, "uri")?;
    let reason = req_str(args, "reason")?;
    let evidence = opt_str(args, "evidence");
    let suggested_path = opt_str(args, "suggested_path");
    let author = req_str(args, "author")?;
    let todo = propose_foundation(home, uri, reason, evidence, suggested_path, author)?;
    Ok(format!(
        "已提交给用户确认（待办 ID: `{}`）。\n\n```json\n{}\n```",
        todo.id,
        serde_json::to_string_pretty(&todo).unwrap_or_default()
    ))
}

fn handle_register_repo(home: &Home, args: &Value) -> Result<String> {
    let path = Path::new(req_str(args, "path")?);
    let project = opt_str(args, "project");
    let outcome = Registry::add_repo(home, path, project)?;
    let msg = if outcome.already_registered {
        format!("仓库 `{}` 已注册（知识根目录：`{}`）。", outcome.repo.id, outcome.knowledge_root)
    } else if outcome.needs_init {
        format!(
            "已注册仓库 `{}`（知识根目录：`{}`）。已创建初始化标记，桌面应用下次运行时将由本地小模型初始化。",
            outcome.repo.id, outcome.knowledge_root
        )
    } else {
        format!("已注册仓库 `{}`（知识根目录：`{}`）。", outcome.repo.id, outcome.knowledge_root)
    };
    Ok(format!(
        "{msg}\n\n```json\n{}\n```",
        serde_json::to_string_pretty(&outcome).unwrap_or_default()
    ))
}

fn handle_list_projects(home: &Home) -> Result<String> {
    let reg = Registry::load(home)?;
    let mut projects_json = Vec::new();
    for p in &reg.projects {
        let repos: Vec<Value> = p
            .repos
            .iter()
            .filter_map(|id| reg.repo(id))
            .map(|r| {
                json!({
                    "id": r.id,
                    "name": r.name,
                    "path": r.path,
                    "storage": r.storage,
                })
            })
            .collect();
        projects_json.push(json!({
            "slug": p.slug,
            "name": p.name,
            "repos": repos,
        }));
    }
    let ungrouped: Vec<Value> = reg
        .ungrouped_repos()
        .into_iter()
        .map(|r| {
            json!({
                "id": r.id,
                "name": r.name,
                "path": r.path,
                "storage": r.storage,
            })
        })
        .collect();
    let out = json!({
        "projects": projects_json,
        "ungrouped": ungrouped,
    });
    Ok(format!(
        "共 {} 个项目，{} 个未分组仓库。\n\n```json\n{}\n```",
        projects_json.len(),
        ungrouped.len(),
        serde_json::to_string_pretty(&out).unwrap_or_default()
    ))
}
