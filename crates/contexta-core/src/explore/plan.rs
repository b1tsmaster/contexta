use std::collections::{HashMap, HashSet};
use std::fs;

use serde::{Deserialize, Serialize};

use crate::doc::now_rfc3339;
use crate::error::Result;
use crate::fsutil::write_text_atomic;
use crate::paths::Home;
use crate::registry::Registry;
use crate::slug::slugify;
use crate::store::{Store, WriteInput};
use crate::uri::Uri;

pub const MAX_DYNAMIC_DOCS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExploreDocDraft {
    pub filename: String,
    pub title: String,
    #[serde(default = "default_doc_kind")]
    pub kind: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub code_refs: Vec<String>,
    pub content: String,
}

fn default_doc_kind() -> String {
    "overview".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExplorePlan {
    #[serde(default)]
    pub overview_summary: String,
    #[serde(default)]
    pub docs: Vec<ExploreDocDraft>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExploreState {
    pub phase: String, // "profiling" | "indexing" | "exploring" | "synthesizing" | "done" | "failed"
    pub profile_hash: String,
    #[serde(default)]
    pub observations: Vec<String>,
    #[serde(default)]
    pub visual_cache: HashMap<String, String>,
    #[serde(default)]
    pub planned_docs: Vec<String>,
    #[serde(default)]
    pub written_uris: Vec<String>,
    #[serde(default)]
    pub updated: String,
}

pub fn load_explore_state(home: &Home, repo_id: &str) -> Option<ExploreState> {
    let p = home.repo_explore_state_path(repo_id);
    if !p.exists() {
        return None;
    }
    let raw = fs::read_to_string(p).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_explore_state(home: &Home, repo_id: &str, state: &mut ExploreState) -> Result<()> {
    state.updated = now_rfc3339();
    let json = serde_json::to_string_pretty(state)?;
    write_text_atomic(&home.repo_explore_state_path(repo_id), &format!("{json}\n"))
}

/// Sanitize a dynamic markdown filename proposed by an Explore Agent.
/// Enforces single path segment (no `..`, `/`, `\`, hidden dots) and `.md` suffix.
pub fn sanitize_dynamic_filename(raw: &str, fallback_idx: usize) -> String {
    let base = raw
        .trim()
        .replace('\\', "/");
    let leaf = base.rsplit('/').next().unwrap_or(&base).trim();
    let stem = leaf
        .strip_suffix(".md")
        .or_else(|| leaf.strip_suffix(".MD"))
        .unwrap_or(leaf);
    let cleaned = slugify(stem, &format!("doc-{fallback_idx}"));
    format!("{cleaned}.md")
}

/// Persist planned draft documents into `ctxa://repo/<repo_id>/...` respecting
/// `MAX_DYNAMIC_DOCS`, path sanitization, and `can_overwrite()` protection.
pub fn apply_explore_plan(
    home: &Home,
    reg: &Registry,
    repo_id: &str,
    plan: &ExplorePlan,
    doc_author: &str,
) -> Result<Vec<String>> {
    let store = Store::new(home, reg);
    let mut written_uris = Vec::new();
    let mut seen_files = HashSet::new();

    for (idx, draft) in plan.docs.iter().take(MAX_DYNAMIC_DOCS).enumerate() {
        let fname = sanitize_dynamic_filename(&draft.filename, idx + 1);
        if !seen_files.insert(fname.clone()) {
            continue;
        }
        let uri = match Uri::parse(&format!("ctxa://repo/{repo_id}/{fname}")) {
            Ok(u) => u,
            Err(_) => continue,
        };

        // Never overwrite user-confirmed (`status != "draft"`) documents.
        let can_overwrite = match store.read(&uri) {
            Ok(doc) => {
                doc.meta.status == "draft"
                    && matches!(
                        doc.meta.author.as_deref(),
                        Some("user")
                            | Some("minicpm")
                            | Some("cloud")
                            | Some("explore")
                            | None
                    )
            }
            Err(_) => true,
        };
        if !can_overwrite {
            continue;
        }

        let summary = if draft.summary.trim().is_empty() {
            None
        } else {
            Some(draft.summary.trim().chars().take(160).collect())
        };
        let title = if draft.title.trim().is_empty() {
            fname.strip_suffix(".md").unwrap_or(&fname).to_string()
        } else {
            draft.title.trim().to_string()
        };
        let body = if draft.content.trim().is_empty() {
            format!("# {title}\n\n待补充。\n")
        } else {
            draft.content.clone()
        };

        let code_refs = if draft.code_refs.is_empty() {
            None
        } else {
            Some(draft.code_refs.clone())
        };

        store.write(
            &uri,
            WriteInput {
                title,
                content: body,
                kind: Some(draft.kind.clone()),
                summary,
                status: Some("draft".to_string()),
                author: doc_author.to_string(),
                code_refs,
                ..Default::default()
            },
        )?;
        written_uris.push(uri.to_string());
    }

    Ok(written_uris)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_traversal_and_non_md_filenames() {
        assert_eq!(sanitize_dynamic_filename("../../evil/secret.txt", 1), "secret-txt.md");
        assert_eq!(sanitize_dynamic_filename("Scene & Assets.md", 2), "scene-assets.md");
        assert_eq!(sanitize_dynamic_filename("...", 3), "doc-3.md");
        assert_eq!(sanitize_dynamic_filename("repo.md", 1), "repo.md");
    }
}
