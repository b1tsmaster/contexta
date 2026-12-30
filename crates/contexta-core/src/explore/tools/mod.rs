pub mod codegraph;
pub mod creative3d;
pub mod docs;
pub mod fs;
pub mod vision;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::explore::profile::FolderProfile;
use crate::index::IndexHandle;
use crate::llm::{LlmClient, ToolDef};
use crate::paths::Home;

/// Shared read-only execution environment injected into every Explore tool.
pub struct ToolEnv {
    pub repo_id: String,
    pub root: PathBuf,
    pub canonical_root: PathBuf,
    pub home: Home,
    pub index: Option<Arc<IndexHandle>>,
    pub vision_client: Option<LlmClient>,
    pub blender_path: String,
    pub previews_dir: PathBuf,
    pub output_char_limit: usize,
    /// Cached visual descriptions keyed by `<rel_path>@<size>` so retries skip VLM calls.
    pub visual_cache: Arc<Mutex<HashMap<String, String>>>,
}

impl ToolEnv {
    pub fn new(
        repo_id: String,
        root: PathBuf,
        home: Home,
        index: Option<Arc<IndexHandle>>,
        vision_client: Option<LlmClient>,
        blender_path: String,
        output_char_limit: usize,
    ) -> Self {
        let canonical_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let previews_dir = home.repo_previews_dir(&repo_id);
        Self {
            repo_id,
            root,
            canonical_root,
            home,
            index,
            vision_client,
            blender_path,
            previews_dir,
            output_char_limit: output_char_limit.max(600),
            visual_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn resolve_read_path(&self, rel: &str) -> Result<PathBuf> {
        let trimmed = rel.trim().replace('\\', "/");
        if trimmed.is_empty() || trimmed == "." || trimmed == "./" {
            return Ok(self.canonical_root.clone());
        }
        let cleaned = trimmed.strip_prefix("./").unwrap_or(&trimmed);
        let p = Path::new(cleaned);
        if p.is_absolute() {
            return Err(CoreError::Forbidden(format!(
                "不允许使用绝对路径访问沙箱外文件: {rel}"
            )));
        }
        for comp in p.components() {
            if matches!(comp, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)) {
                return Err(CoreError::Forbidden(format!(
                    "路径越界被拒绝: {rel}"
                )));
            }
        }
        let joined = self.canonical_root.join(p);
        let canon = std::fs::canonicalize(&joined)
            .map_err(|_| CoreError::NotFound(format!("文件或目录不存在: {rel}")))?;
        if !is_within_root(&canon, &self.canonical_root) {
            return Err(CoreError::Forbidden(format!(
                "符号链接或路径越界被拒绝: {rel}"
            )));
        }
        Ok(canon)
    }

    pub fn to_rel_string(&self, abs: &Path) -> String {
        abs.strip_prefix(&self.canonical_root)
            .or_else(|_| abs.strip_prefix(&self.root))
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| abs.to_string_lossy().replace('\\', "/"))
    }
}

pub fn is_within_root(path: &Path, root: &Path) -> bool {
    let p_raw = path.to_string_lossy().replace('\\', "/");
    let r_raw = root.to_string_lossy().replace('\\', "/");
    let p_str = strip_win_verbatim(&p_raw);
    let r_str = strip_win_verbatim(&r_raw);
    let r_trim = r_str.trim_end_matches('/');
    let p_trim = p_str.trim_end_matches('/');
    #[cfg(windows)]
    {
        if p_trim.eq_ignore_ascii_case(r_trim) {
            return true;
        }
        if p_trim.len() > r_trim.len()
            && p_trim[..r_trim.len()].eq_ignore_ascii_case(r_trim)
        {
            return p_trim.as_bytes().get(r_trim.len()) == Some(&b'/');
        }
        false
    }
    #[cfg(not(windows))]
    {
        if p_trim == r_trim {
            return true;
        }
        if p_trim.len() > r_trim.len() && p_trim.starts_with(r_trim) {
            return p_trim.as_bytes().get(r_trim.len()) == Some(&b'/');
        }
        false
    }
}

fn strip_win_verbatim(s: &str) -> &str {
    s.strip_prefix("//?/").unwrap_or(s)
}

/// Truncate long tool output preserving head context and reporting omitted characters.
pub fn truncate_output(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(64);
    let head: String = text.chars().take(keep).collect();
    format!("{head}\n…[已截断，省略 {} 字符]", total - keep)
}

#[async_trait]
pub trait ExploreTool: Send + Sync {
    fn def(&self) -> ToolDef;
    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String>;
}

/// Assemble the read-only toolset tailored to the folder's deterministic profile.
pub fn build_tools_for_profile(profile: &FolderProfile, has_index: bool) -> Vec<Box<dyn ExploreTool>> {
    let mut tools: Vec<Box<dyn ExploreTool>> = Vec::new();

    // Always mount generic read-only filesystem tools
    tools.extend(fs::tools());

    // Mount CodeGraph tools when folder contains code and an index handle is available
    if profile.has_code() && has_index {
        tools.extend(codegraph::tools());
    }

    // Mount Document probe tools for doc/mixed folders
    if profile.has_docs() {
        tools.extend(docs::tools());
    }

    // Mount 3D & Vision tools for creative/media folders
    if profile.has_3d() {
        tools.extend(creative3d::tools());
        tools.extend(vision::tools(true));
    } else if profile.has_media() {
        tools.extend(vision::tools(false));
    }

    tools
}

pub fn is_likely_binary_bytes(bytes: &[u8]) -> bool {
    let check_len = bytes.len().min(4096);
    if check_len == 0 {
        return false;
    }
    bytes[..check_len].iter().any(|&b| b == 0)
}
