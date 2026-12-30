use std::path::{Path, PathBuf};

use crate::doc::Doc;
use crate::error::{CoreError, Result};
use crate::fsutil::write_atomic;
use crate::templates;

#[derive(Debug, Clone)]
pub struct Home {
    pub root: PathBuf,
}

impl Home {
    /// Resolve CONTEXTA_HOME using: explicit override -> env var -> ~/.contexta
    pub fn resolve(override_: Option<&Path>) -> Result<Home> {
        let root = if let Some(p) = override_ {
            p.to_path_buf()
        } else if let Ok(env_path) = std::env::var("CONTEXTA_HOME") {
            let trimmed = env_path.trim();
            if trimmed.is_empty() {
                default_home()?
            } else {
                PathBuf::from(trimmed)
            }
        } else {
            default_home()?
        };
        Ok(Home { root })
    }

    pub fn from_root(root: PathBuf) -> Home {
        Home { root }
    }

    pub fn ensure_layout(&self) -> Result<()> {
        for dir in [
            self.root.clone(),
            self.foundation_dir(),
            self.foundation_dir().join("preferences"),
            self.foundation_dir().join("skills"),
            self.foundation_dir().join("knowledge"),
            self.projects_dir(),
            self.repos_dir(),
            self.stats_dir(),
            self.inbox_dir(),
            self.inbox_archive_dir(),
            self.models_dir(),
            self.bin_llama_dir(),
            self.logs_dir(),
            self.trash_dir(),
        ] {
            std::fs::create_dir_all(&dir)?;
        }

        // Seed foundation README and coding-style preference if missing
        let readme = self.foundation_dir().join("README.md");
        if !readme.exists() {
            let doc = Doc::new_template(
                "知识技能",
                "overview",
                "foundation",
                "所有项目共享的通用知识与技能说明",
                templates::FOUNDATION_README,
            );
            write_atomic(&readme, doc.to_string_formatted().as_bytes())?;
        }

        let coding_style = self.foundation_dir().join("preferences").join("coding-style.md");
        if !coding_style.exists() {
            let doc = Doc::new_template(
                "编码风格",
                "preference",
                "foundation",
                "用户的个人编码风格与偏好",
                templates::CODING_STYLE,
            );
            write_atomic(&coding_style, doc.to_string_formatted().as_bytes())?;
        }

        Ok(())
    }

    pub fn lock_file(&self) -> PathBuf {
        self.root.join(".lock")
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    pub fn registry_path(&self) -> PathBuf {
        self.root.join("registry.json")
    }

    pub fn runtime_path(&self) -> PathBuf {
        self.root.join("runtime.json")
    }

    pub fn index_db_path(&self) -> PathBuf {
        self.root.join("index.db")
    }

    pub fn user_dict_path(&self) -> PathBuf {
        self.root.join("dict.txt")
    }

    pub fn index_corrupt_marker(&self) -> PathBuf {
        self.root.join("cache").join("index_corrupt")
    }

    pub fn foundation_dir(&self) -> PathBuf {
        self.root.join("foundation")
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.root.join("projects")
    }

    pub fn project_dir(&self, slug: &str) -> PathBuf {
        self.projects_dir().join(slug)
    }

    pub fn project_local_dir(&self, slug: &str) -> PathBuf {
        self.project_dir(slug).join(".local")
    }

    pub fn project_wall_cache(&self, slug: &str) -> PathBuf {
        self.project_local_dir(slug).join("wall.json")
    }

    pub fn project_state_path(&self, slug: &str) -> PathBuf {
        self.project_local_dir(slug).join("state.json")
    }

    pub fn repos_dir(&self) -> PathBuf {
        self.root.join("repos")
    }

    pub fn repo_dir(&self, id: &str) -> PathBuf {
        self.repos_dir().join(id)
    }

    pub fn repo_local_knowledge_dir(&self, id: &str) -> PathBuf {
        self.repo_dir(id).join("contexta")
    }

    pub fn repo_cache_dir(&self, id: &str) -> PathBuf {
        self.repo_dir(id).join("cache")
    }

    pub fn repo_needs_init_marker(&self, id: &str) -> PathBuf {
        self.repo_cache_dir(id).join("needs_init")
    }

    pub fn repo_facts_cache(&self, id: &str) -> PathBuf {
        self.repo_cache_dir(id).join("facts.json")
    }

    pub fn repo_explore_state_path(&self, id: &str) -> PathBuf {
        self.repo_cache_dir(id).join("explore-state.json")
    }

    pub fn previews_dir(&self) -> PathBuf {
        self.root.join("cache").join("previews")
    }

    pub fn repo_previews_dir(&self, id: &str) -> PathBuf {
        self.previews_dir().join(id)
    }

    pub fn stats_dir(&self) -> PathBuf {
        self.root.join("stats")
    }

    pub fn usage_stats_path(&self) -> PathBuf {
        self.stats_dir().join("usage.json")
    }

    pub fn inbox_dir(&self) -> PathBuf {
        self.root.join("inbox")
    }

    pub fn inbox_archive_dir(&self) -> PathBuf {
        self.inbox_dir().join("archive")
    }

    pub fn models_dir(&self) -> PathBuf {
        self.root.join("models")
    }

    pub fn bin_llama_dir(&self) -> PathBuf {
        self.root.join("bin").join("llama")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn trash_dir(&self) -> PathBuf {
        self.root.join("trash")
    }
}

/// Resolve the application's install directory (directory containing the running executable).
/// Downloaded runtimes (`bin/llama/`) and models (`models/`) live here instead of the user home dir.
pub fn app_install_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn install_llama_dir() -> PathBuf {
    app_install_dir().join("bin").join("llama")
}

pub fn install_llama_exe() -> PathBuf {
    #[cfg(windows)]
    {
        install_llama_dir().join("llama-server.exe")
    }
    #[cfg(not(windows))]
    {
        install_llama_dir().join("llama-server")
    }
}

pub fn install_models_dir() -> PathBuf {
    app_install_dir().join("models")
}

pub fn install_default_model_path() -> PathBuf {
    install_models_dir().join("MiniCPM5-2B-Q4_K_M.gguf")
}

fn default_home() -> Result<PathBuf> {
    let base = dirs::home_dir()
        .ok_or_else(|| CoreError::Internal("无法确定用户主目录".to_string()))?;
    Ok(base.join(".contexta"))
}
