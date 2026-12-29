use std::collections::{HashMap, HashSet};
use std::fs;

use serde::{Deserialize, Serialize};

use crate::doc::now_rfc3339;
use crate::error::Result;
use crate::fsutil::write_text_atomic;
use crate::paths::Home;
use crate::registry::Registry;
use crate::slug::{heading_anchor, normalize_term};
use crate::stats::UsageStats;
use crate::store::{Scope, Store};
use crate::uri::Uri;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WallScope {
    Project { slug: String },
    Foundation,
    Ungrouped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallData {
    pub scope: WallScope,
    pub generated_at: String,
    pub rows: Vec<WallRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallRow {
    pub category: String,
    pub label: String,
    pub bricks: Vec<Brick>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Brick {
    pub id: String,
    #[serde(rename = "type")]
    pub brick_type: String, // "doc" | "term"
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refs: Option<Vec<String>>,
    pub layer: String, // "foundation" | "project" | "repo"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub weight: u8, // 1 | 2 | 3
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    pub is_new: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ProjectState {
    last_viewed_at: Option<String>,
}

pub fn mark_project_viewed(home: &Home, slug: &str) -> Result<()> {
    let state = ProjectState {
        last_viewed_at: Some(now_rfc3339()),
    };
    let json = serde_json::to_string_pretty(&state)?;
    write_text_atomic(&home.project_state_path(slug), &format!("{json}\n"))
}

pub fn invalidate_wall_cache(home: &Home, slug: &str) {
    let p = home.project_wall_cache(slug);
    if p.exists() {
        let _ = fs::remove_file(p);
    }
}

pub fn invalidate_all_wall_caches(home: &Home, reg: &Registry) {
    for p in &reg.projects {
        invalidate_wall_cache(home, &p.slug);
    }
}

pub fn build_wall(home: &Home, reg: &Registry, scope: WallScope) -> Result<WallData> {
    match scope {
        WallScope::Project { slug } => build_project(home, reg, &slug),
        WallScope::Foundation => build_foundation(home, reg),
        WallScope::Ungrouped => build_ungrouped(home, reg),
    }
}

pub fn build_project(home: &Home, reg: &Registry, slug: &str) -> Result<WallData> {
    let proj = reg
        .project(slug)
        .ok_or_else(|| crate::error::CoreError::NotFound(format!("项目不存在: {slug}")))?;
    let store = Store::new(home, reg);
    let usage = UsageStats::load(home);

    let last_viewed = fs::read_to_string(home.project_state_path(slug))
        .ok()
        .and_then(|s| serde_json::from_str::<ProjectState>(&s).ok())
        .and_then(|s| s.last_viewed_at);

    let is_new_fn = |updated: Option<&str>| -> bool {
        match (updated, last_viewed.as_deref()) {
            (Some(u), Some(lv)) => u > lv,
            (Some(_), None) => true,
            _ => false,
        }
    };

    let proj_metas = store.list(Scope::Project(slug.to_string()), false).unwrap_or_default();
    let mut repo_metas = Vec::new();
    for rid in &proj.repos {
        if let Ok(ms) = store.list(Scope::Repo(rid.clone()), false) {
            for m in ms {
                repo_metas.push((rid.clone(), m));
            }
        }
    }

    // Count inbound URI references across project + repo docs, and collect foundation refs
    let mut uri_ref_counts: HashMap<String, u64> = HashMap::new();
    let mut foundation_refs: HashSet<String> = HashSet::new();
    let mut all_docs = Vec::new();

    for m in &proj_metas {
        if let Ok(u) = Uri::parse(&m.uri) {
            if let Ok(d) = store.read(&u) {
                collect_doc_refs(&d, &mut uri_ref_counts, &mut foundation_refs);
                all_docs.push(("project".to_string(), None, d));
            }
        }
    }
    for (rid, m) in &repo_metas {
        if let Ok(u) = Uri::parse(&m.uri) {
            if let Ok(d) = store.read(&u) {
                collect_doc_refs(&d, &mut uri_ref_counts, &mut foundation_refs);
                all_docs.push(("repo".to_string(), Some(rid.clone()), d));
            }
        }
    }

    let doc_weight = |uri: &str| -> u8 {
        let score = usage.reads_of(uri) + uri_ref_counts.get(uri).copied().unwrap_or(0);
        score_to_weight(score)
    };

    let mut plan_bricks = Vec::new();
    let mut repo_bricks = Vec::new();
    let mut tech_bricks = Vec::new();
    let mut feature_bricks = Vec::new();
    let mut decision_bricks = Vec::new();
    let mut pitfall_bricks = Vec::new();
    let mut knowledge_bricks = Vec::new();

    let mut tech_keys: HashSet<String> = HashSet::new();
    let mut tech_seen: HashMap<String, Brick> = HashMap::new();
    let mut glossary_terms: HashMap<String, (String, String, String, Option<String>)> = HashMap::new();
    let mut term_docs: HashMap<String, (String, Vec<String>)> = HashMap::new();

    for (layer, repo_id, doc) in &all_docs {
        let uri_s = &doc.meta.uri;
        let is_new = is_new_fn(doc.meta.updated.as_deref());
        let w = doc_weight(uri_s);

        // Collect frontmatter terms
        for t in &doc.meta.terms {
            let key = normalize_term(t);
            if key.is_empty() {
                continue;
            }
            let entry = term_docs
                .entry(key)
                .or_insert_with(|| (t.trim().to_string(), Vec::new()));
            if !entry.1.contains(uri_s) {
                entry.1.push(uri_s.clone());
            }
        }

        let make_doc_brick = |label: String| Brick {
            id: uri_s.clone(),
            brick_type: "doc".to_string(),
            label,
            summary: doc.meta.summary.clone(),
            uri: Some(uri_s.clone()),
            anchor: None,
            refs: None,
            layer: layer.clone(),
            repo_id: repo_id.clone(),
            kind: Some(doc.meta.kind.clone()),
            weight: w,
            status: doc.meta.status.clone(),
            updated: doc.meta.updated.clone(),
            is_new,
        };

        if layer == "project" {
            match doc.meta.kind.as_str() {
                "overview" | "roadmap" | "architecture" => {
                    plan_bricks.push(make_doc_brick(doc.meta.title.clone()));
                }
                "decision" => decision_bricks.push(make_doc_brick(doc.meta.title.clone())),
                "pitfall" => pitfall_bricks.push(make_doc_brick(doc.meta.title.clone())),
                _ => knowledge_bricks.push(make_doc_brick(doc.meta.title.clone())),
            }
        } else {
            let rid = repo_id.as_deref().unwrap_or("");
            let repo_name = reg
                .repo(rid)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| doc.meta.title.clone());
            match doc.meta.kind.as_str() {
                "overview" => {
                    repo_bricks.push(make_doc_brick(repo_name));
                }
                "tech-stack" => {
                    tech_bricks.push(make_doc_brick(format!("{repo_name} · 技术栈")));
                    for tech_name in extract_tech_table_names(&doc.body) {
                        let key = normalize_term(&tech_name);
                        if key.is_empty() {
                            continue;
                        }
                        tech_keys.insert(key.clone());
                        let b = tech_seen.entry(key.clone()).or_insert_with(|| Brick {
                            id: format!("term:{key}"),
                            brick_type: "term".to_string(),
                            label: tech_name.clone(),
                            summary: Some("技术栈条目".to_string()),
                            uri: Some(uri_s.clone()),
                            anchor: None,
                            refs: Some(Vec::new()),
                            layer: "repo".to_string(),
                            repo_id: repo_id.clone(),
                            kind: Some("tech".to_string()),
                            weight: 1,
                            status: "active".to_string(),
                            updated: doc.meta.updated.clone(),
                            is_new,
                        });
                        if let Some(refs) = b.refs.as_mut() {
                            if !refs.contains(uri_s) {
                                refs.push(uri_s.clone());
                            }
                            b.weight = score_to_weight(refs.len() as u64);
                        }
                    }
                }
                "features" => {
                    feature_bricks.push(make_doc_brick(format!("{repo_name} · 功能")));
                }
                "decision" => decision_bricks.push(make_doc_brick(doc.meta.title.clone())),
                "pitfall" => pitfall_bricks.push(make_doc_brick(doc.meta.title.clone())),
                "glossary" => {
                    knowledge_bricks.push(make_doc_brick(format!("{repo_name} · 术语表")));
                    for (term_title, summary) in extract_glossary_terms(&doc.body) {
                        let key = normalize_term(&term_title);
                        if key.is_empty() {
                            continue;
                        }
                        glossary_terms.entry(key).or_insert((
                            term_title.clone(),
                            uri_s.clone(),
                            heading_anchor(&term_title),
                            summary,
                        ));
                    }
                }
                _ => {
                    knowledge_bricks.push(make_doc_brick(doc.meta.title.clone()));
                }
            }
        }
    }

    for (_, tb) in tech_seen {
        tech_bricks.push(tb);
    }

    // Build terms row (glossary H3s + frontmatter terms not in tech stack)
    let mut terms_bricks = Vec::new();
    let mut term_keys_added: HashSet<String> = HashSet::new();

    for (key, (label, g_uri, anchor, summary)) in glossary_terms {
        if tech_keys.contains(&key) {
            continue;
        }
        term_keys_added.insert(key.clone());
        let mut refs = vec![g_uri.clone()];
        if let Some((_, doc_refs)) = term_docs.get(&key) {
            for r in doc_refs {
                if !refs.contains(r) {
                    refs.push(r.clone());
                }
            }
        }
        terms_bricks.push(Brick {
            id: format!("term:{key}"),
            brick_type: "term".to_string(),
            label,
            summary,
            uri: Some(g_uri),
            anchor: Some(anchor),
            weight: score_to_weight(refs.len() as u64),
            refs: Some(refs),
            layer: "repo".to_string(),
            repo_id: None,
            kind: Some("term".to_string()),
            status: "active".to_string(),
            updated: None,
            is_new: false,
        });
    }

    for (key, (label, refs)) in term_docs {
        if tech_keys.contains(&key) || term_keys_added.contains(&key) {
            continue;
        }
        terms_bricks.push(Brick {
            id: format!("term:{key}"),
            brick_type: "term".to_string(),
            label,
            summary: None,
            uri: None,
            anchor: None,
            weight: score_to_weight(refs.len() as u64),
            refs: Some(refs),
            layer: "repo".to_string(),
            repo_id: None,
            kind: Some("term".to_string()),
            status: "active".to_string(),
            updated: None,
            is_new: false,
        });
    }

    // Foundation docs referenced by this project/repos
    let mut foundation_bricks = Vec::new();
    for f_uri in foundation_refs {
        if let Ok(u) = Uri::parse(&f_uri) {
            if let Ok(doc) = store.read(&u) {
                if doc.meta.status == "deprecated" {
                    continue;
                }
                foundation_bricks.push(Brick {
                    id: doc.meta.uri.clone(),
                    brick_type: "doc".to_string(),
                    label: doc.meta.title,
                    summary: doc.meta.summary,
                    uri: Some(doc.meta.uri.clone()),
                    anchor: None,
                    refs: None,
                    layer: "foundation".to_string(),
                    repo_id: None,
                    kind: Some(doc.meta.kind),
                    weight: doc_weight(&doc.meta.uri),
                    status: doc.meta.status,
                    updated: doc.meta.updated.clone(),
                    is_new: is_new_fn(doc.meta.updated.as_deref()),
                });
            }
        }
    }

    let mut rows = Vec::new();
    push_row(&mut rows, "plan", "规划与架构", plan_bricks);
    push_row(&mut rows, "repos", "仓库", repo_bricks);
    push_row(&mut rows, "tech", "技术栈", tech_bricks);
    push_row(&mut rows, "features", "功能", feature_bricks);
    push_row(&mut rows, "decisions", "决策", decision_bricks);
    push_row(&mut rows, "pitfalls", "踩坑", pitfall_bricks);
    push_row(&mut rows, "knowledge", "知识", knowledge_bricks);
    push_row(&mut rows, "terms", "术语", terms_bricks);
    push_row(&mut rows, "foundation_used", "用到的通用知识", foundation_bricks);

    let data = WallData {
        scope: WallScope::Project {
            slug: slug.to_string(),
        },
        generated_at: now_rfc3339(),
        rows,
    };

    if let Ok(json) = serde_json::to_string_pretty(&data) {
        let _ = write_text_atomic(&home.project_wall_cache(slug), &format!("{json}\n"));
    }
    Ok(data)
}

pub fn build_foundation(home: &Home, reg: &Registry) -> Result<WallData> {
    let store = Store::new(home, reg);
    let usage = UsageStats::load(home);
    let metas = store.list(Scope::Foundation, false).unwrap_or_default();

    let mut pref_bricks = Vec::new();
    let mut knowledge_groups: HashMap<String, Vec<Brick>> = HashMap::new();

    for m in metas {
        let rel = m
            .uri
            .strip_prefix("ctxa://foundation/")
            .unwrap_or(&m.uri);
        let brick = Brick {
            id: m.uri.clone(),
            brick_type: "doc".to_string(),
            label: m.title.clone(),
            summary: m.summary.clone(),
            uri: Some(m.uri.clone()),
            anchor: None,
            refs: None,
            layer: "foundation".to_string(),
            repo_id: None,
            kind: Some(m.kind.clone()),
            weight: score_to_weight(usage.reads_of(&m.uri)),
            status: m.status.clone(),
            updated: m.updated.clone(),
            is_new: false,
        };
        if rel.starts_with("preferences/") {
            pref_bricks.push(brick);
        } else if let Some(rest) = rel.strip_prefix("knowledge/") {
            let group = rest
                .split_once('/')
                .map(|(dir, _)| dir.to_string())
                .unwrap_or_else(|| "通用".to_string());
            knowledge_groups.entry(group).or_default().push(brick);
        }
    }

    let mut rows = Vec::new();
    push_row(&mut rows, "preferences", "偏好", pref_bricks);
    let mut group_names: Vec<String> = knowledge_groups.keys().cloned().collect();
    group_names.sort();
    for g in group_names {
        if let Some(bricks) = knowledge_groups.remove(&g) {
            let label = if g == "通用" {
                "通用知识".to_string()
            } else {
                format!("知识 · {g}")
            };
            push_row(&mut rows, &format!("foundation:{g}"), &label, bricks);
        }
    }

    Ok(WallData {
        scope: WallScope::Foundation,
        generated_at: now_rfc3339(),
        rows,
    })
}

pub fn build_ungrouped(home: &Home, reg: &Registry) -> Result<WallData> {
    let store = Store::new(home, reg);
    let mut bricks = Vec::new();
    for repo in reg.ungrouped_repos() {
        let uri_str = format!("ctxa://repo/{}/repo.md", repo.id);
        let meta = Uri::parse(&uri_str).ok().and_then(|u| store.read(&u).ok());
        bricks.push(Brick {
            id: uri_str.clone(),
            brick_type: "doc".to_string(),
            label: repo.name.clone(),
            summary: meta.as_ref().and_then(|d| d.meta.summary.clone()),
            uri: Some(uri_str),
            anchor: None,
            refs: None,
            layer: "repo".to_string(),
            repo_id: Some(repo.id.clone()),
            kind: Some("overview".to_string()),
            weight: 1,
            status: meta
                .as_ref()
                .map(|d| d.meta.status.clone())
                .unwrap_or_else(|| "active".to_string()),
            updated: meta.as_ref().and_then(|d| d.meta.updated.clone()),
            is_new: false,
        });
    }
    let mut rows = Vec::new();
    push_row(&mut rows, "repos", "未分组仓库", bricks);
    Ok(WallData {
        scope: WallScope::Ungrouped,
        generated_at: now_rfc3339(),
        rows,
    })
}

fn push_row(rows: &mut Vec<WallRow>, category: &str, label: &str, mut bricks: Vec<Brick>) {
    if bricks.is_empty() {
        return;
    }
    bricks.sort_by(|a, b| {
        b.weight
            .cmp(&a.weight)
            .then_with(|| b.updated.cmp(&a.updated))
            .then_with(|| a.label.cmp(&b.label))
    });
    rows.push(WallRow {
        category: category.to_string(),
        label: label.to_string(),
        bricks,
    });
}

fn score_to_weight(score: u64) -> u8 {
    match score {
        0 => 1,
        1..=3 => 2,
        _ => 3,
    }
}

fn collect_doc_refs(
    doc: &crate::doc::Doc,
    uri_ref_counts: &mut HashMap<String, u64>,
    foundation_refs: &mut HashSet<String>,
) {
    let mut seen_in_doc = HashSet::new();
    for rel in &doc.meta.related {
        seen_in_doc.insert(rel.clone());
    }
    // Extract ctxa:// URIs appearing in body
    let mut rest = doc.body.as_str();
    while let Some(start) = rest.find("ctxa://") {
        let slice = &rest[start..];
        let end = slice
            .find(|c: char| {
                c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | ',' | '，' | '。' | '；')
            })
            .unwrap_or(slice.len());
        let candidate = &slice[..end];
        if candidate.ends_with(".md") {
            seen_in_doc.insert(candidate.to_string());
        }
        rest = &slice[end.max("ctxa://".len())..];
    }

    for u in seen_in_doc {
        if u == doc.meta.uri {
            continue;
        }
        *uri_ref_counts.entry(u.clone()).or_insert(0) += 1;
        if u.starts_with("ctxa://foundation/") {
            foundation_refs.insert(u);
        }
    }
}

fn extract_tech_table_names(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in body.lines() {
        let t = line.trim();
        if !t.starts_with('|') {
            continue;
        }
        let cols: Vec<&str> = t.trim_matches('|').split('|').map(|s| s.trim()).collect();
        if let Some(first) = cols.first() {
            if first.is_empty()
                || *first == "技术"
                || first.chars().all(|c| c == '-' || c == ':' || c == ' ')
            {
                continue;
            }
            out.push((*first).to_string());
        }
    }
    out
}

fn extract_glossary_terms(body: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = body.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        if let Some(rest) = lines[i].trim().strip_prefix("### ") {
            let term = rest.trim().to_string();
            let mut summary = None;
            let mut j = i + 1;
            while j < lines.len() && !lines[j].starts_with('#') {
                let s = lines[j].trim();
                if !s.is_empty() && !s.starts_with("<!--") {
                    summary = Some(s.chars().take(80).collect());
                    break;
                }
                j += 1;
            }
            if !term.is_empty() && term != "示例术语" {
                out.push((term, summary));
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::WriteInput;
    use tempfile::TempDir;

    #[test]
    fn wall_rows_and_weights() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();
        let proj = Registry::create_project(&home, "Demo").unwrap();
        let rdir = tmp.path().join("app");
        fs::create_dir_all(rdir.join(".git")).unwrap();
        Registry::add_repo(&home, &rdir, Some(&proj.slug)).unwrap();
        let reg = Registry::load(&home).unwrap();
        let store = Store::new(&home, &reg);

        let dec_uri = Uri::parse("ctxa://repo/app/knowledge/dec1.md").unwrap();
        store
            .write(
                &dec_uri,
                WriteInput {
                    title: "选型决策".into(),
                    content: "内容".into(),
                    kind: Some("decision".into()),
                    terms: Some(vec!["MCP".into()]),
                    author: "codex".into(),
                    ..Default::default()
                },
            )
            .unwrap();

        UsageStats::record_read(&home, &dec_uri.to_string()).unwrap();
        UsageStats::record_read(&home, &dec_uri.to_string()).unwrap();

        let wall = build_project(&home, &reg, &proj.slug).unwrap();
        let dec_row = wall.rows.iter().find(|r| r.category == "decisions").unwrap();
        assert_eq!(dec_row.bricks[0].weight, 2);
        assert!(dec_row.bricks[0].is_new);
        assert!(wall.rows.iter().any(|r| r.category == "terms"));
        assert!(wall.rows.iter().any(|r| r.category == "plan"));
    }
}
