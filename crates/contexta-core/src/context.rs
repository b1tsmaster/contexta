use std::collections::HashSet;
use std::path::Path;

use crate::error::Result;
use crate::index::query::{Direction, NeighborQuery, SearchScope, Target};
use crate::index::IndexHandle;
use crate::paths::Home;
use crate::registry::{find_git_root, Registry};
use crate::store::{Scope, Store};
use crate::uri::Uri;

/// Assemble the layered context package for `get_context`.
pub fn build_context(
    home: &Home,
    reg: &Registry,
    cwd: &Path,
    task: Option<&str>,
    max_chars: usize,
) -> Result<String> {
    build_context_with_index(home, reg, cwd, task, max_chars, None)
}

/// Assemble the layered context package for `get_context`, optionally enriching with section 4.5 from `IndexHandle`.
pub fn build_context_with_index(
    home: &Home,
    reg: &Registry,
    cwd: &Path,
    task: Option<&str>,
    max_chars: usize,
    index: Option<&IndexHandle>,
) -> Result<String> {
    let max_chars = max_chars.clamp(2000, 60000);
    let store = Store::new(home, reg);
    let cwd_ctx = reg.resolve_cwd(cwd).ok();

    let mut sec1 = String::from("## 1. 用户偏好（基石层，必须遵守）\n");
    let mut prefs = store.list(Scope::Foundation, false).unwrap_or_default();
    prefs.retain(|m| m.uri.starts_with("ctxa://foundation/preferences/"));
    prefs.sort_by(|a, b| a.uri.cmp(&b.uri));
    if prefs.is_empty() {
        sec1.push_str("（暂无）\n");
    } else {
        for m in &prefs {
            if let Ok(u) = Uri::parse(&m.uri) {
                if let Ok(doc) = store.read(&u) {
                    sec1.push_str(&format!("\n### {}（{}）\n{}\n", m.title, m.uri, doc.body.trim()));
                }
            }
        }
    }

    let mut sec2 = String::new();
    let mut sec3 = String::new();
    let mut sec4_rows = Vec::new();

    if let Some(ref ctx) = cwd_ctx {
        sec2.push_str(&format!(
            "## 2. 当前仓库：{}（ctxa://repo/{}/repo.md）\n",
            ctx.repo.name, ctx.repo.id
        ));
        if let Ok(u) = Uri::parse(&format!("ctxa://repo/{}/repo.md", ctx.repo.id)) {
            if let Ok(doc) = store.read(&u) {
                sec2.push_str(&format!("{}\n", doc.body.trim()));
            }
        }

        if !ctx.projects.is_empty() {
            for p in &ctx.projects {
                sec3.push_str(&format!(
                    "## 3. 所属项目：{}（ctxa://project/{}/project.md）\n",
                    p.name, p.slug
                ));
                if let Ok(u) = Uri::parse(&format!("ctxa://project/{}/project.md", p.slug)) {
                    if let Ok(doc) = store.read(&u) {
                        sec3.push_str(&format!("{}\n\n", doc.body.trim()));
                    }
                }
            }
        }

        for m in store.list(Scope::Repo(ctx.repo.id.clone()), false).unwrap_or_default() {
            sec4_rows.push(format_index_row(&m));
        }
        for p in &ctx.projects {
            for m in store.list(Scope::Project(p.slug.clone()), false).unwrap_or_default() {
                sec4_rows.push(format_index_row(&m));
            }
        }
    } else {
        let suggested = find_git_root(cwd);
        sec2.push_str(&format!(
            "## 2. 当前仓库：未注册\n当前目录未注册，建议的仓库根目录是 `{}`，可在用户同意后调用 `register_repo`。\n",
            suggested.display()
        ));
    }

    for m in store.list(Scope::Foundation, false).unwrap_or_default() {
        if m.uri.starts_with("ctxa://foundation/knowledge/") {
            sec4_rows.push(format_index_row(&m));
        }
    }

    let mut sec4 = String::from("## 4. 文档索引\n| URI | 标题 | 类型 | 摘要 | 更新时间 |\n|---|---|---|---|---|\n");
    if sec4_rows.is_empty() {
        sec4.push_str("| （暂无） | | | | |\n");
    } else {
        sec4.push_str(&sec4_rows.join("\n"));
        sec4.push('\n');
    }

    // Section 4.5: task-relevant docs & symbols via Relation Index (§12.4)
    let sec45 = match (task.map(str::trim).filter(|t| !t.is_empty()), index) {
        (Some(t), Some(idx)) => build_task_related_section(idx, reg, cwd_ctx.as_ref(), t),
        _ => String::new(),
    };

    let sec5 = "## 5. 提示\n- 需要细节请用 read_doc(uri)；不确定在哪里请用 search(query)。\n- 修改代码前可调用 get_related 查看关联的决策/踩坑记录和调用方。\n- 引入新技术、完成功能、做重要决策或踩坑后，请顺手用 write_doc 更新对应文档。\n";

    let header = "# Contexta 上下文\n\n";
    // Truncation priority: keep sec1, sec2, sec5; then sec3; then sec4; sec4.5 drops first.
    let mut parts: Vec<String> = vec![header.to_string(), sec1, sec2];
    let required_len = parts.iter().map(|s| s.chars().count()).sum::<usize>() + sec5.chars().count() + 4;

    if !sec3.is_empty() {
        let cur: usize = parts.iter().map(|s| s.chars().count()).sum::<usize>() + sec5.chars().count();
        let avail = max_chars.saturating_sub(cur + 2);
        if avail > 100 {
            parts.push(truncate_chars(&sec3, avail));
        }
    }

    if required_len < max_chars {
        let cur: usize = parts.iter().map(|s| s.chars().count()).sum::<usize>() + sec5.chars().count();
        let avail = max_chars.saturating_sub(cur + 2);
        if avail > 100 {
            parts.push(truncate_chars(&sec4, avail));
        }
    }

    if !sec45.is_empty() {
        let cur: usize = parts.iter().map(|s| s.chars().count()).sum::<usize>() + sec5.chars().count();
        let avail = max_chars.saturating_sub(cur + 2);
        if avail > 120 {
            parts.push(truncate_chars(&sec45, avail));
        }
    }

    parts.push(sec5.to_string());
    Ok(parts.join("\n"))
}

fn build_task_related_section(
    idx: &IndexHandle,
    reg: &Registry,
    cwd_ctx: Option<&crate::registry::CwdContext>,
    task: &str,
) -> String {
    let mut scopes = Vec::new();
    let mut repos = Vec::new();
    if let Some(ctx) = cwd_ctx {
        scopes.push(Scope::Repo(ctx.repo.id.clone()));
        repos.push(ctx.repo.id.clone());
        for p in &ctx.projects {
            scopes.push(Scope::Project(p.slug.clone()));
            for rid in &p.repos {
                if !repos.contains(rid) {
                    repos.push(rid.clone());
                }
            }
        }
    }
    scopes.push(Scope::Foundation);
    let search_scope = SearchScope { scopes };

    let doc_hits = idx.search_docs(task, &search_scope, 5).unwrap_or_default();
    let target_repos: Vec<String> = if repos.is_empty() {
        reg.repos.iter().map(|r| r.id.clone()).collect()
    } else {
        repos
    };
    let mut sym_hits = idx.find_symbols(task, &target_repos, None, 5).unwrap_or_default();
    if sym_hits.is_empty() {
        // When `task` is a multi-word description, extract identifier-like ASCII tokens.
        let mut seen_keys = HashSet::new();
        for raw_tok in task.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != ':') {
            let tok = raw_tok.trim();
            if tok.len() < 3 {
                continue;
            }
            for hit in idx.find_symbols(tok, &target_repos, None, 3).unwrap_or_default() {
                if seen_keys.insert(hit.key.clone()) {
                    sym_hits.push(hit);
                    if sym_hits.len() >= 5 {
                        break;
                    }
                }
            }
            if sym_hits.len() >= 5 {
                break;
            }
        }
    }

    if doc_hits.is_empty() && sym_hits.is_empty() {
        return String::new();
    }

    let mut seen_docs = HashSet::new();
    let mut seen_code = HashSet::new();
    let mut doc_lines = Vec::new();
    let mut code_lines = Vec::new();

    for d in &doc_hits {
        if seen_docs.insert(d.uri.clone()) {
            let sum = d.summary.as_deref().unwrap_or(&d.snippet);
            doc_lines.push(format!("- [{}]({}) — {}（命中：FTS）", d.title, d.uri, sum));
        }
    }
    for s in &sym_hits {
        if seen_code.insert(s.key.clone()) {
            let hint = if s.doc_mentions > 0 {
                format!(" — 被 {} 份文档提及", s.doc_mentions)
            } else {
                String::new()
            };
            code_lines.push(format!(
                "- `{}`（{}:{}）{}",
                s.qualname, s.path, s.line, hint
            ));
        }
    }

    // 1-hop neighbor expansion (min_confidence = 0.6)
    let mut total_items = doc_lines.len() + code_lines.len();
    for d in &doc_hits {
        if total_items >= 10 {
            break;
        }
        if let Ok(uri) = Uri::parse(&d.uri) {
            let nq = NeighborQuery {
                target: Target::Doc(uri),
                direction: Direction::Both,
                rels: None,
                depth: 1,
                min_confidence: 0.6,
                limit: 5,
            };
            if let Ok(neigh) = idx.neighbors(&nq) {
                for n in neigh {
                    if total_items >= 10 {
                        break;
                    }
                    if n.kind == "doc" {
                        if let Some(ref u) = n.uri {
                            if seen_docs.insert(u.clone()) {
                                doc_lines.push(format!(
                                    "- [{}]({}) — {}（关联自 {}）",
                                    n.name,
                                    u,
                                    n.summary.as_deref().unwrap_or(""),
                                    d.title
                                ));
                                total_items += 1;
                            }
                        }
                    } else if matches!(n.kind.as_str(), "file" | "symbol")
                        && seen_code.insert(n.key.clone())
                    {
                        let loc = match (&n.path, n.line) {
                            (Some(p), Some(l)) => format!("{p}:{l}"),
                            (Some(p), None) => p.clone(),
                            _ => n.key.clone(),
                        };
                        code_lines.push(format!(
                            "- `{}`（{}）— 关联自 {}",
                            n.name, loc, d.title
                        ));
                        total_items += 1;
                    }
                }
            }
        }
    }

    for s in &sym_hits {
        if total_items >= 10 {
            break;
        }
        let nq = NeighborQuery {
            target: Target::Key(s.key.clone()),
            direction: Direction::In,
            rels: Some(vec![
                "code_ref".to_string(),
                "mentions".to_string(),
                "describes".to_string(),
            ]),
            depth: 1,
            min_confidence: 0.6,
            limit: 3,
        };
        if let Ok(neigh) = idx.neighbors(&nq) {
            for n in neigh {
                if total_items >= 10 {
                    break;
                }
                if let Some(ref u) = n.uri {
                    if seen_docs.insert(u.clone()) {
                        doc_lines.push(format!(
                            "- [{}]({}) — {}（关联自 `{}`）",
                            n.name,
                            u,
                            n.summary.as_deref().unwrap_or(""),
                            s.name
                        ));
                        total_items += 1;
                    }
                }
            }
        }
    }

    if doc_lines.is_empty() && code_lines.is_empty() {
        return String::new();
    }

    let mut out = String::from("## 4.5 与本次任务可能相关的内容\n");
    if !doc_lines.is_empty() {
        out.push_str("### 文档\n");
        for l in &doc_lines {
            out.push_str(l);
            out.push('\n');
        }
    }
    if !code_lines.is_empty() {
        out.push_str("### 代码\n");
        for l in &code_lines {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

fn format_index_row(m: &crate::doc::DocMeta) -> String {
    let summary = m
        .summary
        .as_deref()
        .unwrap_or("")
        .replace('|', "\\|")
        .replace('\n', " ");
    let updated = m.updated.as_deref().unwrap_or("");
    format!(
        "| {} | {} | {} | {} | {} |",
        m.uri, m.title, m.kind, summary, updated
    )
}

fn truncate_chars(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(12)).collect();
    format!("{cut}\n…（已截断）\n")
}
