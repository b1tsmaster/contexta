use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_yml::Value;

use crate::config::Config;
use crate::doc::{Doc, now_rfc3339};
use crate::error::{CoreError, Result};
use crate::fsutil::{move_dir, normalize_path, paths_equal, with_lock, write_text_atomic};
use crate::paths::Home;
use crate::slug::unique_slug;
use crate::templates;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Registry {
    pub version: u32,
    pub projects: Vec<ProjectEntry>,
    pub repos: Vec<RepoEntry>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: 1,
            projects: Vec::new(),
            repos: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub repos: Vec<String>,
    pub created: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub storage: String, // "in_repo" | "local"
    pub added: String,
    /// Detected folder kind tag (`"code" | "docs" | "creative_3d" | "media" | "mixed" | ""`).
    #[serde(default)]
    pub source_kind: String,
    /// Whether the registered root is a Git repository (`false` for ordinary folders).
    #[serde(default)]
    pub is_git: bool,
}

impl RepoEntry {
    pub fn knowledge_root(&self, home: &Home) -> PathBuf {
        if self.storage == "in_repo" {
            PathBuf::from(&self.path).join(".contexta")
        } else {
            home.repo_local_knowledge_dir(&self.id)
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AddRepoOutcome {
    pub repo: RepoEntry,
    pub knowledge_root: String,
    pub already_registered: bool,
    pub needs_init: bool,
    pub moved_from: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CwdContext {
    pub repo: RepoEntry,
    pub projects: Vec<ProjectEntry>,
}

/// Walk up from `input` looking for `.git` (dir or file). Falls back to `input` itself.
pub fn find_git_root(input: &Path) -> PathBuf {
    let norm = normalize_path(input);
    let mut cur = norm.as_path();
    loop {
        if cur.join(".git").exists() {
            return cur.to_path_buf();
        }
        match cur.parent() {
            Some(parent) => cur = parent,
            None => return norm,
        }
    }
}

impl Registry {
    pub fn load(home: &Home) -> Result<Registry> {
        let path = home.registry_path();
        if !path.exists() {
            return Ok(Registry::default());
        }
        let raw = fs::read_to_string(&path)?;
        let reg: Registry = serde_json::from_str(&raw)?;
        Ok(reg)
    }

    fn save_unlocked(&self, home: &Home) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        write_text_atomic(&home.registry_path(), &format!("{json}\n"))
    }

    pub fn project(&self, slug: &str) -> Option<&ProjectEntry> {
        self.projects.iter().find(|p| p.slug == slug)
    }

    pub fn repo(&self, id: &str) -> Option<&RepoEntry> {
        self.repos.iter().find(|r| r.id == id)
    }

    pub fn projects_for_repo(&self, repo_id: &str) -> Vec<&ProjectEntry> {
        self.projects
            .iter()
            .filter(|p| p.repos.iter().any(|r| r == repo_id))
            .collect()
    }

    pub fn ungrouped_repos(&self) -> Vec<&RepoEntry> {
        self.repos
            .iter()
            .filter(|r| !self.projects.iter().any(|p| p.repos.contains(&r.id)))
            .collect()
    }

    pub fn create_project(home: &Home, name: &str) -> Result<ProjectEntry> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidArgument("项目名称不能为空".to_string()));
        }
        home.ensure_layout()?;

        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            let slug = unique_slug(trimmed, "project", |cand| {
                reg.projects.iter().any(|p| p.slug == cand)
            });
            let entry = ProjectEntry {
                slug: slug.clone(),
                name: trimmed.to_string(),
                repos: Vec::new(),
                created: now_rfc3339(),
            };
            reg.projects.push(entry.clone());

            seed_project_templates(home, &slug, trimmed)?;
            reg.save_unlocked(home)?;
            Ok(entry)
        })
    }

    pub fn rename_project(home: &Home, slug: &str, new_name: &str) -> Result<()> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidArgument("项目名称不能为空".to_string()));
        }
        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            let proj = reg
                .projects
                .iter_mut()
                .find(|p| p.slug == slug)
                .ok_or_else(|| CoreError::NotFound(format!("项目不存在: {slug}")))?;
            proj.name = trimmed.to_string();
            reg.save_unlocked(home)?;
            Ok(())
        })
    }

    pub fn delete_project(home: &Home, slug: &str) -> Result<()> {
        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            let pos = reg
                .projects
                .iter()
                .position(|p| p.slug == slug)
                .ok_or_else(|| CoreError::NotFound(format!("项目不存在: {slug}")))?;
            reg.projects.remove(pos);
            reg.save_unlocked(home)?;

            let proj_dir = home.project_dir(slug);
            if proj_dir.exists() {
                let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
                let trash = home.trash_dir().join(format!("{slug}-{ts}"));
                move_dir(&proj_dir, &trash)?;
            }
            Ok(())
        })
    }

    pub fn add_repo(
        home: &Home,
        input_path: &Path,
        project_slug: Option<&str>,
    ) -> Result<AddRepoOutcome> {
        Self::add_folder(home, input_path, project_slug, true)
    }

    /// Register any local folder (Git repo or arbitrary heterogeneous directory).
    /// When `detect_git_root` is `true`, walks up to find a `.git` root; when `false`
    /// (or when no `.git` exists in `input_path`), registers `input_path` directly with
    /// `is_git = false` and defaults `storage = "local"` so the folder is not polluted.
    pub fn add_folder(
        home: &Home,
        input_path: &Path,
        project_slug: Option<&str>,
        detect_git_root: bool,
    ) -> Result<AddRepoOutcome> {
        if !input_path.exists() || !input_path.is_dir() {
            return Err(CoreError::InvalidPath(format!(
                "路径不存在或不是目录: {}",
                input_path.display()
            )));
        }
        home.ensure_layout()?;
        let cfg = Config::load(home)?;
        let norm_input = normalize_path(input_path);
        let root = if detect_git_root {
            find_git_root(&norm_input)
        } else {
            norm_input.clone()
        };
        let is_git = root.join(".git").exists();
        let root_str = root.to_string_lossy().to_string();

        with_lock(home, || {
            let mut reg = Registry::load(home)?;

            if let Some(slug) = project_slug {
                if !reg.projects.iter().any(|p| p.slug == slug) {
                    return Err(CoreError::NotFound(format!("项目不存在: {slug}")));
                }
            }

            // Already registered at this exact path -> idempotent
            if let Some(existing) = reg.repos.iter().find(|r| paths_equal(Path::new(&r.path), &root)).cloned() {
                if let Some(slug) = project_slug {
                    attach_repo_unlocked(home, &mut reg, slug, &existing.id)?;
                    reg.save_unlocked(home)?;
                }
                let kr = existing.knowledge_root(home).to_string_lossy().to_string();
                return Ok(AddRepoOutcome {
                    repo: existing,
                    knowledge_root: kr,
                    already_registered: true,
                    needs_init: false,
                    moved_from: None,
                });
            }

            let in_repo_md = root.join(".contexta").join("repo.md");
            let mut needs_init = false;
            let mut moved_from = None;

            let repo_entry = if in_repo_md.exists() {
                let raw = fs::read_to_string(&in_repo_md)?;
                let fallback_name = root
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("repo");
                let doc = Doc::parse(&raw, fallback_name, "project");
                let repo_id = doc
                    .extra
                    .get(Value::String("repo_id".into()))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        unique_slug(fallback_name, "repo", |cand| {
                            reg.repos.iter().any(|r| r.id == cand)
                        })
                    });

                if let Some(idx) = reg.repos.iter().position(|r| r.id == repo_id) {
                    let old_path = reg.repos[idx].path.clone();
                    if Path::new(&old_path).exists() {
                        return Err(CoreError::RepoIdConflict(format!(
                            "已存在相同 repo_id '{repo_id}' 且旧路径仍存在: {old_path}，请先移除旧注册"
                        )));
                    }
                    // Repo moved
                    reg.repos[idx].path = root_str.clone();
                    reg.repos[idx].storage = "in_repo".to_string();
                    reg.repos[idx].is_git = is_git;
                    moved_from = Some(old_path);
                    reg.repos[idx].clone()
                } else {
                    let entry = RepoEntry {
                        id: repo_id,
                        name: doc.meta.title.clone(),
                        path: root_str.clone(),
                        storage: "in_repo".to_string(),
                        added: now_rfc3339(),
                        source_kind: String::new(),
                        is_git,
                    };
                    reg.repos.push(entry.clone());
                    entry
                }
            } else {
                let dir_name = root
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("repo");
                let repo_id = unique_slug(dir_name, "repo", |cand| {
                    reg.repos.iter().any(|r| r.id == cand)
                });
                // Non-Git folders always default to `local` storage to avoid polluting user directories.
                let storage = if is_git && cfg.repo_defaults.new_repo_storage == "in_repo" {
                    "in_repo".to_string()
                } else {
                    "local".to_string()
                };
                let entry = RepoEntry {
                    id: repo_id.clone(),
                    name: dir_name.to_string(),
                    path: root_str.clone(),
                    storage,
                    added: now_rfc3339(),
                    source_kind: String::new(),
                    is_git,
                };
                let kr = entry.knowledge_root(home);
                if is_git {
                    seed_repo_templates(&kr, &repo_id, dir_name)?;
                } else {
                    seed_folder_templates(&kr, &repo_id, dir_name)?;
                }
                // Create needs_init marker for desktop app's Explore / RepoInit job
                let marker = home.repo_needs_init_marker(&repo_id);
                write_text_atomic(&marker, &now_rfc3339())?;
                needs_init = true;

                reg.repos.push(entry.clone());
                entry
            };

            if let Some(slug) = project_slug {
                attach_repo_unlocked(home, &mut reg, slug, &repo_entry.id)?;
            }

            reg.save_unlocked(home)?;
            let kr = repo_entry.knowledge_root(home).to_string_lossy().to_string();
            Ok(AddRepoOutcome {
                repo: repo_entry,
                knowledge_root: kr,
                already_registered: false,
                needs_init,
                moved_from,
            })
        })
    }

    /// Update detected `source_kind` and `is_git` metadata for a registered folder/repo.
    pub fn update_repo_meta(
        home: &Home,
        id: &str,
        source_kind: &str,
        is_git: bool,
    ) -> Result<()> {
        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            if let Some(repo) = reg.repos.iter_mut().find(|r| r.id == id) {
                repo.source_kind = source_kind.to_string();
                repo.is_git = is_git;
                reg.save_unlocked(home)?;
            }
            Ok(())
        })
    }

    pub fn remove_repo(home: &Home, id: &str, delete_local: bool) -> Result<()> {
        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            let pos = reg
                .repos
                .iter()
                .position(|r| r.id == id)
                .ok_or_else(|| CoreError::NotFound(format!("仓库不存在: {id}")))?;
            let removed = reg.repos.remove(pos);

            let affected_projects: Vec<String> = reg
                .projects
                .iter()
                .filter(|p| p.repos.iter().any(|r| r == id))
                .map(|p| p.slug.clone())
                .collect();

            for proj in &mut reg.projects {
                proj.repos.retain(|r| r != id);
            }

            for slug in &affected_projects {
                sync_project_repos_section(home, &reg, slug)?;
            }

            reg.save_unlocked(home)?;

            if delete_local && removed.storage == "local" {
                let dir = home.repo_dir(id);
                if dir.exists() {
                    let _ = fs::remove_dir_all(dir);
                }
            }
            Ok(())
        })
    }

    pub fn attach_repo(home: &Home, project_slug: &str, repo_id: &str) -> Result<()> {
        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            attach_repo_unlocked(home, &mut reg, project_slug, repo_id)?;
            reg.save_unlocked(home)?;
            Ok(())
        })
    }

    pub fn detach_repo(home: &Home, project_slug: &str, repo_id: &str) -> Result<()> {
        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            let proj = reg
                .projects
                .iter_mut()
                .find(|p| p.slug == project_slug)
                .ok_or_else(|| CoreError::NotFound(format!("项目不存在: {project_slug}")))?;
            proj.repos.retain(|r| r != repo_id);
            sync_project_repos_section(home, &reg, project_slug)?;
            reg.save_unlocked(home)?;
            Ok(())
        })
    }

    pub fn move_storage(home: &Home, id: &str, to: &str) -> Result<()> {
        if to != "in_repo" && to != "local" {
            return Err(CoreError::InvalidArgument(format!(
                "无效的存储位置 '{to}'，只支持 in_repo 或 local"
            )));
        }
        with_lock(home, || {
            let mut reg = Registry::load(home)?;
            let idx = reg
                .repos
                .iter()
                .position(|r| r.id == id)
                .ok_or_else(|| CoreError::NotFound(format!("仓库不存在: {id}")))?;
            if reg.repos[idx].storage == to {
                return Ok(());
            }

            let in_repo_dir = PathBuf::from(&reg.repos[idx].path).join(".contexta");
            let local_dir = home.repo_local_knowledge_dir(id);

            let (src, dst) = if to == "in_repo" {
                (local_dir, in_repo_dir)
            } else {
                (in_repo_dir, local_dir)
            };

            if dst.exists() {
                return Err(CoreError::TargetExists(format!(
                    "目标目录已存在，无法移动: {}",
                    dst.display()
                )));
            }

            move_dir(&src, &dst)?;
            reg.repos[idx].storage = to.to_string();
            reg.save_unlocked(home)?;
            Ok(())
        })
    }

    pub fn resolve_cwd(&self, cwd: &Path) -> Result<CwdContext> {
        let norm_cwd = normalize_path(cwd);
        let cwd_str = norm_cwd.to_string_lossy().replace('\\', "/");

        let mut best: Option<(usize, &RepoEntry)> = None;
        for repo in &self.repos {
            let repo_str = normalize_path(Path::new(&repo.path))
                .to_string_lossy()
                .replace('\\', "/");
            if is_path_prefix(&repo_str, &cwd_str) {
                let len = repo_str.len();
                if best.map(|(bl, _)| len > bl).unwrap_or(true) {
                    best = Some((len, repo));
                }
            }
        }

        match best {
            Some((_, repo)) => {
                let projects = self
                    .projects_for_repo(&repo.id)
                    .into_iter()
                    .cloned()
                    .collect();
                Ok(CwdContext {
                    repo: repo.clone(),
                    projects,
                })
            }
            None => {
                let suggested = find_git_root(&norm_cwd);
                Err(CoreError::NotRegistered(format!(
                    "当前目录未注册，建议注册的仓库根目录: {}",
                    suggested.display()
                )))
            }
        }
    }
}

fn is_path_prefix(prefix: &str, path: &str) -> bool {
    let p = prefix.trim_end_matches('/');
    let t = path.trim_end_matches('/');
    #[cfg(windows)]
    {
        if t.eq_ignore_ascii_case(p) {
            return true;
        }
        if t.len() > p.len() && t[..p.len()].eq_ignore_ascii_case(p) {
            return t.as_bytes().get(p.len()) == Some(&b'/');
        }
        false
    }
    #[cfg(not(windows))]
    {
        if t == p {
            return true;
        }
        if t.len() > p.len() && t.starts_with(p) {
            return t.as_bytes().get(p.len()) == Some(&b'/');
        }
        false
    }
}

fn attach_repo_unlocked(
    home: &Home,
    reg: &mut Registry,
    project_slug: &str,
    repo_id: &str,
) -> Result<()> {
    if !reg.repos.iter().any(|r| r.id == repo_id) {
        return Err(CoreError::NotFound(format!("仓库不存在: {repo_id}")));
    }
    let proj = reg
        .projects
        .iter_mut()
        .find(|p| p.slug == project_slug)
        .ok_or_else(|| CoreError::NotFound(format!("项目不存在: {project_slug}")))?;
    if !proj.repos.iter().any(|r| r == repo_id) {
        proj.repos.push(repo_id.to_string());
    }
    sync_project_repos_section(home, reg, project_slug)?;
    Ok(())
}

/// Automatically rewrite `## 包含的仓库` section in `project.md`.
pub fn sync_project_repos_section(home: &Home, reg: &Registry, slug: &str) -> Result<()> {
    let Some(proj) = reg.project(slug) else {
        return Ok(());
    };
    let proj_md = home.project_dir(slug).join("project.md");
    if !proj_md.exists() {
        return Ok(());
    }
    let raw = fs::read_to_string(&proj_md)?;
    let mut doc = Doc::parse(&raw, &proj.name, "project");

    let mut bullets = Vec::new();
    for rid in &proj.repos {
        if let Some(repo) = reg.repo(rid) {
            let summary = read_repo_summary(home, repo).unwrap_or_default();
            if summary.is_empty() {
                bullets.push(format!("- [{}](ctxa://repo/{}/repo.md)", repo.name, repo.id));
            } else {
                bullets.push(format!(
                    "- [{}](ctxa://repo/{}/repo.md) — {}",
                    repo.name, repo.id, summary
                ));
            }
        }
    }
    let replacement = if bullets.is_empty() {
        "<!-- 由 Contexta 根据注册表自动维护此列表，也可补充说明 -->".to_string()
    } else {
        format!(
            "<!-- 由 Contexta 根据注册表自动维护此列表，也可补充说明 -->\n{}",
            bullets.join("\n")
        )
    };

    doc.body = replace_h2_section(&doc.body, "包含的仓库", &replacement);
    doc.meta.updated = Some(now_rfc3339());
    write_text_atomic(&proj_md, &doc.to_string_formatted())
}

fn read_repo_summary(home: &Home, repo: &RepoEntry) -> Option<String> {
    let root = repo.knowledge_root(home);
    let p = if root.join("repo.md").exists() {
        root.join("repo.md")
    } else {
        root.join("overview.md")
    };
    let raw = fs::read_to_string(p).ok()?;
    let doc = Doc::parse(&raw, &repo.name, "project");
    doc.meta.summary
}

fn replace_h2_section(body: &str, heading: &str, new_content: &str) -> String {
    let header_line = format!("## {heading}");
    let lines: Vec<&str> = body.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut found = false;

    while i < lines.len() {
        if lines[i].trim() == header_line {
            found = true;
            out.push(lines[i].to_string());
            out.push(new_content.to_string());
            out.push(String::new());
            i += 1;
            while i < lines.len() && !lines[i].starts_with("## ") {
                i += 1;
            }
            continue;
        }
        out.push(lines[i].to_string());
        i += 1;
    }

    if !found {
        out.push(String::new());
        out.push(header_line);
        out.push(new_content.to_string());
    }

    let mut result = out.join("\n");
    if !result.ends_with('\n') {
        result.push('\n');
    }
    result
}

fn seed_project_templates(home: &Home, slug: &str, name: &str) -> Result<()> {
    let dir = home.project_dir(slug);
    fs::create_dir_all(dir.join("knowledge"))?;
    fs::create_dir_all(home.project_local_dir(slug))?;

    let files = [
        (
            "project.md",
            name,
            "overview",
            "项目总体说明",
            templates::render_name(templates::PROJECT_MD, name),
        ),
        (
            "roadmap.md",
            "规划与路线图",
            "roadmap",
            "项目总体规划、里程碑与发展方向",
            templates::ROADMAP_MD.to_string(),
        ),
        (
            "architecture.md",
            "跨仓库架构",
            "architecture",
            "各个仓库之间的职责划分与协作方式",
            templates::ARCHITECTURE_MD.to_string(),
        ),
    ];

    for (fname, title, kind, summary, body) in files {
        let p = dir.join(fname);
        if !p.exists() {
            let doc = Doc::new_template(title, kind, "project", summary, &body);
            write_text_atomic(&p, &doc.to_string_formatted())?;
        }
    }
    Ok(())
}

fn seed_repo_templates(root: &Path, repo_id: &str, repo_name: &str) -> Result<()> {
    fs::create_dir_all(root.join("knowledge"))?;

    let mut repo_doc = Doc::new_template(
        repo_name,
        "overview",
        "project",
        &format!("{repo_name} 仓库说明"),
        &templates::render_name(templates::REPO_MD, repo_name),
    );
    repo_doc
        .extra
        .insert(Value::String("repo_id".into()), Value::String(repo_id.to_string()));
    write_text_atomic(&root.join("repo.md"), &repo_doc.to_string_formatted())?;

    let others = [
        ("tech-stack.md", "技术栈", "tech-stack", "已采用的技术及原因", templates::TECH_STACK_MD),
        ("features.md", "功能", "features", "已实现、进行中与计划中的功能", templates::FEATURES_MD),
        ("structure.md", "目录结构", "structure", "关键目录与文件职责", templates::STRUCTURE_MD),
        ("glossary.md", "术语表", "glossary", "仓库特有术语与定义", templates::GLOSSARY_MD),
    ];

    for (fname, title, kind, summary, body) in others {
        let p = root.join(fname);
        if !p.exists() {
            let doc = Doc::new_template(title, kind, "project", summary, body);
            write_text_atomic(&p, &doc.to_string_formatted())?;
        }
    }
    Ok(())
}

/// Minimal initial scaffold for non-Git heterogeneous folders (avoids forcing `tech-stack.md`/`features.md`).
fn seed_folder_templates(root: &Path, repo_id: &str, name: &str) -> Result<()> {
    fs::create_dir_all(root)?;
    let mut overview = Doc::new_template(
        name,
        "overview",
        "project",
        &format!("{name} 文件夹总览（等待 Explore Agent 探索）"),
        &format!("# {name}\n\n## 总览\n\n待 Explore Agent 探索生成。\n"),
    );
    overview
        .extra
        .insert(Value::String("repo_id".into()), Value::String(repo_id.to_string()));
    write_text_atomic(&root.join("overview.md"), &overview.to_string_formatted())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn make_git_dir(parent: &Path, name: &str) -> PathBuf {
        let d = parent.join(name);
        fs::create_dir_all(d.join(".git")).unwrap();
        d
    }

    #[test]
    fn add_repo_flows() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();

        let repos_root = tmp.path().join("repos");
        let r1 = make_git_dir(&repos_root, "my-app");
        let out1 = Registry::add_repo(&home, &r1, None).unwrap();
        assert!(!out1.already_registered);
        assert!(out1.needs_init);
        assert_eq!(out1.repo.storage, "local");
        assert!(Path::new(&out1.knowledge_root).join("repo.md").exists());

        // Idempotent duplicate registration
        let out1_dup = Registry::add_repo(&home, &r1, None).unwrap();
        assert!(out1_dup.already_registered);
        assert_eq!(out1_dup.repo.id, out1.repo.id);

        // Slug collision
        let r2 = make_git_dir(&repos_root.join("other"), "my-app");
        let out2 = Registry::add_repo(&home, &r2, None).unwrap();
        assert_eq!(out2.repo.id, "my-app-2");

        // Move storage local -> in_repo -> local
        Registry::move_storage(&home, &out1.repo.id, "in_repo").unwrap();
        assert!(r1.join(".contexta").join("repo.md").exists());
        assert!(!home.repo_local_knowledge_dir(&out1.repo.id).exists());

        Registry::move_storage(&home, &out1.repo.id, "local").unwrap();
        assert!(!r1.join(".contexta").exists());
        assert!(home.repo_local_knowledge_dir(&out1.repo.id).join("repo.md").exists());

        // Repo with existing .contexta
        let r3 = make_git_dir(&repos_root, "existing-kb");
        fs::create_dir_all(r3.join(".contexta")).unwrap();
        fs::write(
            r3.join(".contexta/repo.md"),
            "---\ntitle: Existing\nkind: overview\nrepo_id: existing-kb\n---\n\n# Existing\n",
        )
        .unwrap();
        let out3 = Registry::add_repo(&home, &r3, None).unwrap();
        assert_eq!(out3.repo.storage, "in_repo");
        assert!(!out3.needs_init);

        // repo_id conflict when old path still exists
        let r4 = make_git_dir(&repos_root, "conflict-kb");
        fs::create_dir_all(r4.join(".contexta")).unwrap();
        fs::write(
            r4.join(".contexta/repo.md"),
            "---\ntitle: Conflict\nkind: overview\nrepo_id: existing-kb\n---\n\n# Conflict\n",
        )
        .unwrap();
        let err = Registry::add_repo(&home, &r4, None).unwrap_err();
        assert_eq!(err.code(), "REPO_ID_CONFLICT");

        // Old path gone -> update path
        fs::remove_dir_all(&r3).unwrap();
        let out4 = Registry::add_repo(&home, &r4, None).unwrap();
        assert_eq!(out4.repo.id, "existing-kb");
        assert!(out4.moved_from.is_some());
    }

    #[test]
    fn resolve_cwd_longest_match() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();

        let outer = make_git_dir(tmp.path(), "outer");
        let inner = make_git_dir(&outer, "inner");
        let deep = inner.join("src").join("sub");
        fs::create_dir_all(&deep).unwrap();

        Registry::add_repo(&home, &outer, None).unwrap();
        Registry::add_repo(&home, &inner, None).unwrap();

        let reg = Registry::load(&home).unwrap();
        let ctx = reg.resolve_cwd(&deep).unwrap();
        assert_eq!(ctx.repo.name, "inner");
    }
}
