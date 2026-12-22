use std::path::Path;

use crate::error::Result;
use crate::paths::Home;
use crate::registry::{find_git_root, Registry};
use crate::store::{Scope, Store};
use crate::uri::Uri;

/// Assemble the layered context package for `get_context`.
pub fn build_context(
    home: &Home,
    reg: &Registry,
    cwd: &Path,
    _task: Option<&str>,
    max_chars: usize,
) -> Result<String> {
    let max_chars = max_chars.clamp(2000, 60000);
    let store = Store::new(home, reg);
    let cwd_ctx = reg.resolve_cwd(cwd).ok();

    let mut sec1 = String::from("## 1. 用户偏好（基石层，必须遵守）\n");
    let mut prefs = store.list(Scope::Foundation, false).unwrap_or_default();
    prefs.retain(|m| m.uri.starts_with("ctx://foundation/preferences/"));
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
            "## 2. 当前仓库：{}（ctx://repo/{}/repo.md）\n",
            ctx.repo.name, ctx.repo.id
        ));
        if let Ok(u) = Uri::parse(&format!("ctx://repo/{}/repo.md", ctx.repo.id)) {
            if let Ok(doc) = store.read(&u) {
                sec2.push_str(&format!("{}\n", doc.body.trim()));
            }
        }

        if !ctx.projects.is_empty() {
            for p in &ctx.projects {
                sec3.push_str(&format!(
                    "## 3. 所属项目：{}（ctx://project/{}/project.md）\n",
                    p.name, p.slug
                ));
                if let Ok(u) = Uri::parse(&format!("ctx://project/{}/project.md", p.slug)) {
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
        if m.uri.starts_with("ctx://foundation/knowledge/") {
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

    let sec5 = "## 5. 提示\n- 需要细节请用 read_doc(uri)；不确定在哪里请用 search(query)。\n- 引入新技术、完成功能、做重要决策或踩坑后，请顺手用 write_doc 更新对应文档。\n";

    let header = "# Contexta 上下文\n\n";
    // Always keep sec1, sec2, sec5; trim sec4 then sec3 if needed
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

    parts.push(sec5.to_string());
    Ok(parts.join("\n"))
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
