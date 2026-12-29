use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::context::build_context_with_index;
use crate::error::{CoreError, Result};
use crate::inbox::propose_foundation;
use crate::index::docs::on_doc_changed_best_effort;
use crate::index::query::{Direction, NeighborQuery, SearchScope, Target};
use crate::index::sync::{
    ensure_repo_ready_for_mcp, on_registry_changed_best_effort, refresh_stale_files_for_query,
};
use crate::index::IndexHandle;
use crate::paths::Home;
use crate::registry::Registry;
use crate::search::search_docs as linear_search_docs;
use crate::stats::UsageStats;
use crate::store::{Scope, Store, WriteInput};
use crate::uri::Uri;

#[derive(Clone)]
pub struct ToolCtx {
    pub home: Home,
    pub index: Option<Arc<IndexHandle>>,
}

impl ToolCtx {
    pub fn new(home: Home, index: Option<Arc<IndexHandle>>) -> Self {
        Self { home, index }
    }

    pub fn without_index(home: Home) -> Self {
        Self { home, index: None }
    }
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "get_context",
            "description": "开始任务前调用，返回分层上下文包（基石层用户偏好、当前仓库、所属项目、文档索引，传入 task 时附带相关文档与代码）。",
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
                    "uri": { "type": "string", "description": "文档 URI，例如 ctxa://repo/contexta/repo.md" }
                },
                "required": ["uri"]
            }
        }),
        json!({
            "name": "search",
            "description": "在知识库中按关键词检索文档或代码符号（FTS5 + jieba 中文分词）。",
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
                    "kinds": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["doc", "symbol"] },
                        "default": ["doc"]
                    },
                    "limit": { "type": "integer", "default": 10, "maximum": 50 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "get_related",
            "description": "查询与某份文档、代码文件、目录或符号相关的知识文档、调用方和依赖。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "文档 URI（ctxa://...）、代码路径（相对仓库根，可带 #符号，目录以 / 结尾）、或节点 key（code://...）" },
                    "cwd": { "type": "string", "description": "target 为代码路径时用于确定仓库" },
                    "direction": { "type": "string", "enum": ["out", "in", "both"], "default": "both" },
                    "relations": { "type": "array", "items": { "type": "string" }, "description": "限定关系类型；不填为全部" },
                    "depth": { "type": "integer", "default": 1, "minimum": 1, "maximum": 3 },
                    "limit": { "type": "integer", "default": 30, "maximum": 100 }
                },
                "required": ["target"]
            }
        }),
        json!({
            "name": "find_symbol",
            "description": "在代码索引中按符号名或片段查找定义（返回位置、签名、文档注释及提及文档数）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "符号名或其片段，可带限定前缀，如 Store::write" },
                    "cwd": { "type": "string" },
                    "repo": { "type": "string", "description": "repo id；不填则根据 cwd 推断，再不行就搜索全部仓库" },
                    "kinds": { "type": "array", "items": { "type": "string" } },
                    "limit": { "type": "integer", "default": 20, "maximum": 50 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "write_doc",
            "description": "创建或更新一份知识文档。禁止直接写入 ctxa://foundation/knowledge/（请改用 propose_foundation）。",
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
                    "code_refs": { "type": "array", "items": { "type": "string" }, "description": "关联的代码文件、目录或符号（如 src/store.rs#Store::write）" },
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

/// Handle a single JSON-RPC 2.0 MCP request with a `ToolCtx`. Returns `None` for notifications.
pub fn handle_jsonrpc(ctx: &ToolCtx, req: &Value) -> Option<Value> {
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
            let (text, is_error) = call_tool(ctx, name, &args);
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
pub fn call_tool(ctx: &ToolCtx, name: &str, args: &Value) -> (String, bool) {
    let result = match name {
        "get_context" => handle_get_context(ctx, args),
        "list_docs" => handle_list_docs(&ctx.home, args),
        "read_doc" => handle_read_doc(&ctx.home, args),
        "search" => handle_search(ctx, args),
        "get_related" => handle_get_related(ctx, args),
        "find_symbol" => handle_find_symbol(ctx, args),
        "write_doc" => handle_write_doc(ctx, args),
        "deprecate_doc" => handle_deprecate_doc(ctx, args),
        "propose_foundation" => handle_propose_foundation(ctx, args),
        "register_repo" => handle_register_repo(ctx, args),
        "list_projects" => handle_list_projects(&ctx.home),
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

fn handle_get_context(ctx: &ToolCtx, args: &Value) -> Result<String> {
    let cwd = Path::new(req_str(args, "cwd")?);
    let task = opt_str(args, "task");
    let max_chars = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(12000) as usize;
    let reg = Registry::load(&ctx.home)?;
    build_context_with_index(&ctx.home, &reg, cwd, task, max_chars, ctx.index.as_deref())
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
                let cctx = reg.resolve_cwd(Path::new(c))?;
                Scope::Repo(cctx.repo.id)
            } else {
                return Err(CoreError::InvalidArgument(
                    "scope=repo 需要提供 target 或 cwd".to_string(),
                ));
            }
        }
        "project" => {
            if let Some(t) = target {
                Scope::Project(t.to_string())
            } else if let Some(c) = cwd {
                let cctx = reg.resolve_cwd(Path::new(c))?;
                let first = cctx
                    .projects
                    .first()
                    .ok_or_else(|| CoreError::NotFound("当前仓库不属于任何项目".to_string()))?;
                Scope::Project(first.slug.clone())
            } else {
                return Err(CoreError::InvalidArgument(
                    "scope=project 需要提供 target 或 cwd".to_string(),
                ));
            }
        }
        _ => return Err(CoreError::InvalidArgument(format!("无效 scope: {scope_str}"))),
    };

    let store = Store::new(home, &reg);
    let docs = store.list(scope, include_deprecated)?;

    let mut md =
        String::from("| URI | 标题 | 类型 | 摘要 | 状态 | 更新时间 |\n|---|---|---|---|---|---|\n");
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

fn handle_search(ctx: &ToolCtx, args: &Value) -> Result<String> {
    let query = req_str(args, "query")?;
    let cwd = opt_str(args, "cwd").map(Path::new);
    let scopes = opt_str_vec(args, "scopes").unwrap_or_else(|| {
        vec![
            "repo".to_string(),
            "project".to_string(),
            "foundation".to_string(),
        ]
    });
    let kinds = opt_str_vec(args, "kinds").unwrap_or_else(|| vec!["doc".to_string()]);
    let want_doc = kinds.iter().any(|k| k == "doc");
    let want_symbol = kinds.iter().any(|k| k == "symbol");
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
    let reg = Registry::load(&ctx.home)?;

    let mut md = String::new();
    let mut fallback_used = false;
    let mut doc_hits = Vec::new();
    let mut sym_hits = Vec::new();

    if want_doc {
        let search_scope = SearchScope::from_registry(&reg, &scopes, cwd);
        match ctx.index.as_deref() {
            Some(idx) => match idx.search_docs(query, &search_scope, limit) {
                Ok(hits) => doc_hits = hits,
                Err(e) => {
                    tracing::warn!("FTS search failed, falling back to linear scan: {e}");
                    fallback_used = true;
                    doc_hits = linear_search_docs(&ctx.home, &reg, query, &scopes, cwd, limit)?;
                }
            },
            None => {
                fallback_used = true;
                doc_hits = linear_search_docs(&ctx.home, &reg, query, &scopes, cwd, limit)?;
            }
        }
    }

    if want_symbol {
        if let Some(idx) = ctx.index.as_deref() {
            let search_scope = SearchScope::from_registry(&reg, &scopes, cwd);
            let repos = search_scope.repo_ids(&reg);
            for rid in &repos {
                if let Some(note) = ensure_repo_ready_for_mcp(idx, &reg, rid) {
                    md.push_str(&format!("> {note}\n\n"));
                }
            }
            sym_hits = idx.find_symbols(query, &repos, None, limit)?;
        } else {
            return Err(CoreError::Internal(
                "索引不可用：请在桌面应用中重建索引".to_string(),
            ));
        }
    }

    if fallback_used {
        md.push_str("（索引不可用，已使用慢速检索）\n\n");
    }

    if doc_hits.is_empty() && sym_hits.is_empty() {
        md.push_str(&format!("未找到与「{query}」匹配的结果。"));
        return Ok(md);
    }

    if !doc_hits.is_empty() {
        md.push_str(&format!("找到 {} 条文档结果：\n\n", doc_hits.len()));
        for h in &doc_hits {
            md.push_str(&format!(
                "- **{}** (`{}` · 分数 {})\n  {}\n",
                h.title, h.uri, h.score, h.snippet
            ));
        }
        md.push('\n');
    }

    if !sym_hits.is_empty() {
        md.push_str(&format!("找到 {} 条符号结果：\n\n", sym_hits.len()));
        for s in &sym_hits {
            let sig = s.signature.as_deref().unwrap_or("");
            md.push_str(&format!(
                "- `{}` ({}) — `{}:{}`  {}\n",
                s.qualname, s.kind, s.path, s.line, sig
            ));
        }
        md.push('\n');
    }

    let json_payload = if want_doc && !want_symbol {
        serde_json::to_value(&doc_hits).unwrap_or_default()
    } else if want_symbol && !want_doc {
        serde_json::to_value(&sym_hits).unwrap_or_default()
    } else {
        json!({ "docs": doc_hits, "symbols": sym_hits })
    };

    Ok(format!(
        "{md}```json\n{}\n```",
        serde_json::to_string_pretty(&json_payload).unwrap_or_default()
    ))
}

fn handle_get_related(ctx: &ToolCtx, args: &Value) -> Result<String> {
    let idx = ctx.index.as_deref().ok_or_else(|| {
        CoreError::Internal("索引不可用：请在桌面应用中重建索引".to_string())
    })?;
    let target_str = req_str(args, "target")?;
    let cwd = opt_str(args, "cwd").map(Path::new);
    let direction = opt_str(args, "direction")
        .map(Direction::parse)
        .unwrap_or(Direction::Both);
    let relations = opt_str_vec(args, "relations");
    let depth = args.get("depth").and_then(|v| v.as_u64()).unwrap_or(1).clamp(1, 3) as u8;
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(30).clamp(1, 100) as usize;

    let reg = Registry::load(&ctx.home)?;
    let (target, repo_hint, rel_file_hint) = parse_related_target(target_str, &reg, cwd)?;

    let mut note = String::new();
    if let Some(ref rid) = repo_hint {
        if let Some(n) = ensure_repo_ready_for_mcp(idx, &reg, rid) {
            note = format!("> {n}\n\n");
        }
        if let Some(ref rf) = rel_file_hint {
            refresh_stale_files_for_query(idx, &reg, rid, &[rf.clone()]);
        }
    }

    let nodes = idx.neighbors(&NeighborQuery {
        target,
        direction,
        rels: relations,
        depth,
        min_confidence: 0.4,
        limit,
    })?;

    let mut docs = Vec::new();
    let mut callers_list = Vec::new();
    let mut deps = Vec::new();

    for n in &nodes {
        if n.kind == "doc" {
            docs.push(n);
        } else if n.via.first().map(|s| s.as_str()) == Some("calls")
            || n.via.first().map(|s| s.as_str()) == Some("references")
            || n.via.first().map(|s| s.as_str()) == Some("extends")
            || n.via.first().map(|s| s.as_str()) == Some("implements")
        {
            if direction == Direction::Out {
                deps.push(n);
            } else {
                callers_list.push(n);
            }
        } else {
            deps.push(n);
        }
    }

    let mut md = format!("{note}# 与 `{target_str}` 相关的内容\n\n");
    if !docs.is_empty() {
        md.push_str(&format!("## 相关文档（{}）\n| URI | 标题 | 关系 | 摘要 |\n|---|---|---|---|\n", docs.len()));
        for d in &docs {
            let uri = d.uri.as_deref().unwrap_or(&d.key);
            let sum = d.summary.as_deref().unwrap_or("").replace('|', "\\|");
            md.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                uri,
                d.name,
                d.via.join("→"),
                sum
            ));
        }
        md.push('\n');
    }

    if !callers_list.is_empty() {
        md.push_str(&format!("## 关联代码 / 调用方（{}）\n| 符号 | 位置 | 关系 | 置信度 |\n|---|---|---|---|\n", callers_list.len()));
        for c in &callers_list {
            let loc = match (&c.path, c.line) {
                (Some(p), Some(l)) => format!("{p}:{l}"),
                (Some(p), None) => p.clone(),
                _ => c.key.clone(),
            };
            md.push_str(&format!(
                "| `{}` | {} | {} | {:.2} |\n",
                c.name,
                loc,
                c.via.join("→"),
                c.confidence
            ));
        }
        md.push('\n');
    }

    if !deps.is_empty() {
        md.push_str(&format!("## 依赖与结构（{}）\n| 节点 | 类型 | 位置 | 关系 | 置信度 |\n|---|---|---|---|---|\n", deps.len()));
        for dep in &deps {
            let loc = match (&dep.path, dep.line) {
                (Some(p), Some(l)) => format!("{p}:{l}"),
                (Some(p), None) => p.clone(),
                _ => dep.key.clone(),
            };
            md.push_str(&format!(
                "| `{}` | {} | {} | {} | {:.2} |\n",
                dep.name,
                dep.kind,
                loc,
                dep.via.join("→"),
                dep.confidence
            ));
        }
        md.push('\n');
    }

    if nodes.is_empty() {
        md.push_str("（未找到满足条件的关联节点）\n\n");
    }
    md.push_str("> 提示：用 `read_doc` 阅读文档；需要更多层级时把 `depth` 调到 2。\n\n");

    Ok(format!(
        "{md}```json\n{}\n```",
        serde_json::to_string_pretty(&nodes).unwrap_or_default()
    ))
}

fn parse_related_target(
    raw: &str,
    reg: &Registry,
    cwd: Option<&Path>,
) -> Result<(Target, Option<String>, Option<String>)> {
    let s = raw.trim();
    if s.starts_with("ctxa://") {
        let uri = Uri::parse(s)?;
        return Ok((Target::Doc(uri), None, None));
    }
    if let Some(rest) = s.strip_prefix("code://") {
        let (repo_id, path_part) = rest
            .split_once('/')
            .ok_or_else(|| CoreError::InvalidArgument(format!("无效节点 key: {s}")))?;
        let rel_file = path_part
            .split_once('#')
            .map(|(p, _)| p.to_string())
            .filter(|p| !p.is_empty() && !p.ends_with('/'));
        return Ok((Target::Key(s.to_string()), Some(repo_id.to_string()), rel_file));
    }
    if s.starts_with("ext://") {
        return Ok((Target::Key(s.to_string()), None, None));
    }

    // Relative code path (requires cwd or single repo fallback)
    let repo_id = if let Some(c) = cwd {
        reg.resolve_cwd(c)?.repo.id
    } else if reg.repos.len() == 1 {
        reg.repos[0].id.clone()
    } else {
        return Err(CoreError::InvalidArgument(
            "target 为相对代码路径时，请提供 cwd 参数以确定仓库".to_string(),
        ));
    };

    let (path, symbol) = match s.split_once('#') {
        Some((p, sym)) => (p.trim().to_string(), Some(sym.trim().to_string()).filter(|x| !x.is_empty())),
        None => (s.to_string(), None),
    };
    let rel_file = if !path.ends_with('/') {
        Some(path.replace('\\', "/"))
    } else {
        None
    };

    Ok((
        Target::Code {
            repo_id: repo_id.clone(),
            path,
            symbol,
        },
        Some(repo_id),
        rel_file,
    ))
}

fn handle_find_symbol(ctx: &ToolCtx, args: &Value) -> Result<String> {
    let idx = ctx.index.as_deref().ok_or_else(|| {
        CoreError::Internal("索引不可用：请在桌面应用中重建索引".to_string())
    })?;
    let query = req_str(args, "query")?;
    let cwd = opt_str(args, "cwd").map(Path::new);
    let repo = opt_str(args, "repo");
    let kinds = opt_str_vec(args, "kinds");
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).clamp(1, 50) as usize;

    let reg = Registry::load(&ctx.home)?;
    let repos: Vec<String> = if let Some(r) = repo {
        vec![r.to_string()]
    } else if let Some(c) = cwd {
        if let Ok(cctx) = reg.resolve_cwd(c) {
            vec![cctx.repo.id]
        } else {
            reg.repos.iter().map(|r| r.id.clone()).collect()
        }
    } else {
        reg.repos.iter().map(|r| r.id.clone()).collect()
    };

    let mut note = String::new();
    for rid in &repos {
        if let Some(n) = ensure_repo_ready_for_mcp(idx, &reg, rid) {
            note.push_str(&format!("> {n}\n\n"));
        }
    }

    let hits = idx.find_symbols(query, &repos, kinds.as_deref(), limit)?;
    if hits.is_empty() {
        return Ok(format!("{note}未找到与「{query}」匹配的符号。"));
    }

    let mut md = format!("{note}找到 {} 个符号：\n\n| 限定名 | 类型 | 位置 | 文档提及 | 签名 |\n|---|---|---|---|---|\n", hits.len());
    for h in &hits {
        let sig = h.signature.as_deref().unwrap_or("").replace('|', "\\|");
        md.push_str(&format!(
            "| `{}` | {} | `{}:{}` | {} | {} |\n",
            h.qualname, h.kind, h.path, h.line, h.doc_mentions, sig
        ));
    }
    md.push_str("\n> 提示：对感兴趣的符号可调用 `get_related(target=\"<key>\")` 查看相关文档和调用方。\n\n");
    Ok(format!(
        "{md}```json\n{}\n```",
        serde_json::to_string_pretty(&hits).unwrap_or_default()
    ))
}

fn handle_write_doc(ctx: &ToolCtx, args: &Value) -> Result<String> {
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
        code_refs: opt_str_vec(args, "code_refs"),
        status: opt_str(args, "status").map(|s| s.to_string()),
        author,
        base_updated: opt_str(args, "base_updated").map(|s| s.to_string()),
    };

    let reg = Registry::load(&ctx.home)?;
    let store = Store::new(&ctx.home, &reg);
    let res = store.write(&uri, input)?;
    on_doc_changed_best_effort(ctx.index.as_deref(), &ctx.home, &reg, &[uri]);
    Ok(format!(
        "已{} `{}`（updated: {}）\n\n```json\n{}\n```",
        if res.created { "创建" } else { "更新" },
        res.uri,
        res.updated,
        serde_json::to_string_pretty(&res).unwrap_or_default()
    ))
}

fn handle_deprecate_doc(ctx: &ToolCtx, args: &Value) -> Result<String> {
    let uri = Uri::parse(req_str(args, "uri")?)?;
    let reason = req_str(args, "reason")?;
    let replaced_by = match opt_str(args, "replaced_by") {
        Some(s) if !s.is_empty() => Some(Uri::parse(s)?),
        _ => None,
    };
    let author = req_str(args, "author")?;
    let reg = Registry::load(&ctx.home)?;
    let store = Store::new(&ctx.home, &reg);
    store.deprecate(&uri, reason, replaced_by.as_ref(), author)?;
    on_doc_changed_best_effort(ctx.index.as_deref(), &ctx.home, &reg, &[uri.clone()]);
    Ok(format!("已将 `{uri}` 标记为 deprecated。"))
}

fn handle_propose_foundation(ctx: &ToolCtx, args: &Value) -> Result<String> {
    let uri = req_str(args, "uri")?;
    let reason = req_str(args, "reason")?;
    let evidence = opt_str(args, "evidence");
    let suggested_path = opt_str(args, "suggested_path");
    let author = req_str(args, "author")?;
    let todo = propose_foundation(&ctx.home, uri, reason, evidence, suggested_path, author)?;
    if let (Ok(reg), Ok(parsed)) = (Registry::load(&ctx.home), Uri::parse(uri)) {
        on_doc_changed_best_effort(ctx.index.as_deref(), &ctx.home, &reg, &[parsed]);
    }
    Ok(format!(
        "已提交给用户确认（待办 ID: `{}`）。\n\n```json\n{}\n```",
        todo.id,
        serde_json::to_string_pretty(&todo).unwrap_or_default()
    ))
}

fn handle_register_repo(ctx: &ToolCtx, args: &Value) -> Result<String> {
    let path = Path::new(req_str(args, "path")?);
    let project = opt_str(args, "project");
    let outcome = Registry::add_repo(&ctx.home, path, project)?;
    if let Ok(reg) = Registry::load(&ctx.home) {
        on_registry_changed_best_effort(ctx.index.as_deref(), &ctx.home, &reg);
    }
    let msg = if outcome.already_registered {
        format!(
            "仓库 `{}` 已注册（知识根目录：`{}`）。",
            outcome.repo.id, outcome.knowledge_root
        )
    } else if outcome.needs_init {
        format!(
            "已注册仓库 `{}`（知识根目录：`{}`）。已创建初始化标记，桌面应用下次运行时将由本地小模型初始化。",
            outcome.repo.id, outcome.knowledge_root
        )
    } else {
        format!(
            "已注册仓库 `{}`（知识根目录：`{}`）。",
            outcome.repo.id, outcome.knowledge_root
        )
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
