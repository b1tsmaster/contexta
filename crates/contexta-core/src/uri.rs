use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::fsutil::normalize_path;
use crate::paths::Home;
use crate::registry::Registry;
use crate::slug::is_valid_id;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Uri {
    Foundation { rel: String },
    Project { slug: String, rel: String },
    Repo { id: String, rel: String },
}

impl Uri {
    pub fn parse(s: &str) -> Result<Uri> {
        let rest = s
            .strip_prefix("ctxa://")
            .ok_or_else(|| CoreError::InvalidUri(format!("URI 必须以 ctxa:// 开头: {s}")))?;

        let (kind, tail) = rest
            .split_once('/')
            .ok_or_else(|| CoreError::InvalidUri(format!("URI 缺少路径: {s}")))?;

        match kind {
            "foundation" => {
                validate_rel(tail, s)?;
                Ok(Uri::Foundation {
                    rel: tail.to_string(),
                })
            }
            "project" => {
                let (slug, rel) = tail
                    .split_once('/')
                    .ok_or_else(|| CoreError::InvalidUri(format!("project URI 缺少相对路径: {s}")))?;
                if !is_valid_id(slug) {
                    return Err(CoreError::InvalidUri(format!("非法 project slug: {slug}")));
                }
                validate_rel(rel, s)?;
                Ok(Uri::Project {
                    slug: slug.to_string(),
                    rel: rel.to_string(),
                })
            }
            "repo" => {
                let (id, rel) = tail
                    .split_once('/')
                    .ok_or_else(|| CoreError::InvalidUri(format!("repo URI 缺少相对路径: {s}")))?;
                if !is_valid_id(id) {
                    return Err(CoreError::InvalidUri(format!("非法 repo id: {id}")));
                }
                validate_rel(rel, s)?;
                Ok(Uri::Repo {
                    id: id.to_string(),
                    rel: rel.to_string(),
                })
            }
            _ => Err(CoreError::InvalidUri(format!("未知 URI 层级 '{kind}': {s}"))),
        }
    }

    pub fn rel(&self) -> &str {
        match self {
            Uri::Foundation { rel } => rel,
            Uri::Project { rel, .. } => rel,
            Uri::Repo { rel, .. } => rel,
        }
    }

    pub fn layer(&self) -> &'static str {
        match self {
            Uri::Foundation { .. } => "foundation",
            Uri::Project { .. } => "project",
            Uri::Repo { .. } => "repo",
        }
    }

    pub fn is_foundation_knowledge(&self) -> bool {
        matches!(self, Uri::Foundation { rel } if rel.starts_with("knowledge/"))
    }

    pub fn is_foundation_preference(&self) -> bool {
        matches!(self, Uri::Foundation { rel } if rel.starts_with("preferences/"))
    }

    pub fn to_path(&self, home: &Home, reg: &Registry) -> Result<PathBuf> {
        let root = match self {
            Uri::Foundation { .. } => home.foundation_dir(),
            Uri::Project { slug, .. } => {
                if !reg.projects.iter().any(|p| p.slug == *slug) {
                    return Err(CoreError::NotFound(format!("项目不存在: {slug}")));
                }
                home.project_dir(slug)
            }
            Uri::Repo { id, .. } => {
                let repo = reg
                    .repos
                    .iter()
                    .find(|r| r.id == *id)
                    .ok_or_else(|| CoreError::NotFound(format!("仓库不存在: {id}")))?;
                repo.knowledge_root(home)
            }
        };
        let mut path = root;
        for seg in self.rel().split('/') {
            path.push(seg);
        }
        Ok(path)
    }

    /// Map an arbitrary disk path back to a `ctxa://` URI if it falls inside a known knowledge root.
    pub fn from_path(path: &Path, home: &Home, reg: &Registry) -> Option<Uri> {
        let norm = normalize_path(path);
        if norm.extension().and_then(|e| e.to_str()) != Some("md") {
            return None;
        }

        // Foundation
        if let Some(rel) = strip_root(&norm, &home.foundation_dir()) {
            let uri = Uri::Foundation { rel };
            if validate_rel(uri.rel(), "").is_ok() {
                return Some(uri);
            }
        }

        // Projects
        for p in &reg.projects {
            if let Some(rel) = strip_root(&norm, &home.project_dir(&p.slug)) {
                if validate_rel(&rel, "").is_ok() {
                    return Some(Uri::Project {
                        slug: p.slug.clone(),
                        rel,
                    });
                }
            }
        }

        // Repos
        for r in &reg.repos {
            if let Some(rel) = strip_root(&norm, &r.knowledge_root(home)) {
                if validate_rel(&rel, "").is_ok() {
                    return Some(Uri::Repo {
                        id: r.id.clone(),
                        rel,
                    });
                }
            }
        }

        None
    }
}

impl fmt::Display for Uri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Uri::Foundation { rel } => write!(f, "ctxa://foundation/{rel}"),
            Uri::Project { slug, rel } => write!(f, "ctxa://project/{slug}/{rel}"),
            Uri::Repo { id, rel } => write!(f, "ctxa://repo/{id}/{rel}"),
        }
    }
}

fn validate_rel(rel: &str, full: &str) -> Result<()> {
    if rel.is_empty() {
        return Err(CoreError::InvalidUri(format!("相对路径为空: {full}")));
    }
    if rel.contains('\\') {
        return Err(CoreError::InvalidUri(format!("URI 不得包含反斜杠: {full}")));
    }
    if rel.starts_with('/') || rel.contains(':') {
        return Err(CoreError::InvalidUri(format!("URI 不得为绝对路径: {full}")));
    }
    if !rel.ends_with(".md") {
        return Err(CoreError::InvalidUri(format!("URI 必须以 .md 结尾: {full}")));
    }
    for seg in rel.split('/') {
        if seg.is_empty() {
            return Err(CoreError::InvalidUri(format!("URI 包含空路径段: {full}")));
        }
        if seg == ".." || seg == "." || seg.starts_with('.') {
            return Err(CoreError::InvalidUri(format!(
                "URI 包含非法或隐藏路径段 '{seg}': {full}"
            )));
        }
    }
    Ok(())
}

fn strip_root(path: &Path, root: &Path) -> Option<String> {
    let p_str = path.to_string_lossy().replace('\\', "/");
    let r_str = normalize_path(root).to_string_lossy().replace('\\', "/");
    let r_prefix = if r_str.ends_with('/') {
        r_str.clone()
    } else {
        format!("{r_str}/")
    };

    #[cfg(windows)]
    {
        if p_str.len() > r_prefix.len()
            && p_str[..r_prefix.len()].eq_ignore_ascii_case(&r_prefix)
        {
            return Some(p_str[r_prefix.len()..].to_string());
        }
        None
    }
    #[cfg(not(windows))]
    {
        p_str.strip_prefix(&r_prefix).map(|s| s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_uris() {
        assert_eq!(
            Uri::parse("ctxa://foundation/preferences/coding-style.md").unwrap().to_string(),
            "ctxa://foundation/preferences/coding-style.md"
        );
        assert_eq!(
            Uri::parse("ctxa://project/contexta-suite/roadmap.md").unwrap(),
            Uri::Project {
                slug: "contexta-suite".to_string(),
                rel: "roadmap.md".to_string()
            }
        );
        assert_eq!(
            Uri::parse("ctxa://repo/contexta/knowledge/tauri-ipc.md").unwrap(),
            Uri::Repo {
                id: "contexta".to_string(),
                rel: "knowledge/tauri-ipc.md".to_string()
            }
        );
    }

    #[test]
    fn invalid_uris() {
        let bad = [
            "http://example.com/a.md",
            "ctxa://repo/contexta/../secret.md",
            "ctxa://repo/contexta/a\\b.md",
            "ctxa://repo/contexta/notes.txt",
            "ctxa://repo/contexta/.local/wall.md",
            "ctxa://foundation/.hidden.md",
            "ctxa://project/BAD_ID/a.md",
            "ctxa://repo/a//b.md",
            "ctxa://unknown/a.md",
        ];
        for b in bad {
            assert!(Uri::parse(b).is_err(), "should fail: {b}");
        }
    }
}
