use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::fsutil::{with_lock, write_text_atomic};
use crate::paths::Home;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub llm: LlmConfig,
    pub mcp: McpConfig,
    pub ui: UiConfig,
    pub repo_defaults: RepoDefaults,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            llm: LlmConfig::default(),
            mcp: McpConfig::default(),
            ui: UiConfig::default(),
            repo_defaults: RepoDefaults::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub http_port: u16,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self { http_port: 47315 }
    }
}

fn default_remote_ctx_size() -> u32 {
    65536
}

fn default_vision_mode() -> String {
    "auto".to_string()
}

fn default_tool_call_mode() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub enabled: bool,
    pub auto_start: bool,
    /// `"local"` (built-in llama-server) or `"cloud"` (OpenAI-compatible remote API).
    pub provider: String,
    pub llama_server_path: String,
    pub model_path: String,
    pub port: u16,
    pub ctx_size: u32,
    pub gpu_layers: i32,
    pub threads: u32,
    pub extra_args: Vec<String>,
    pub hf_endpoint: String,
    pub remote_base_url: String,
    pub remote_api_key: String,
    pub remote_model: String,
    #[serde(default = "default_remote_ctx_size")]
    pub remote_ctx_size: u32,
    /// `"auto" | "dedicated" | "disabled"`
    #[serde(default = "default_vision_mode")]
    pub vision_mode: String,
    pub vision_base_url: String,
    pub vision_api_key: String,
    pub vision_model: String,
    /// Optional mmproj file path passed to local `llama-server --mmproj`.
    pub mmproj_path: String,
    /// Optional `blender.exe` path; blank means auto-detect.
    pub blender_path: String,
    /// `"auto" | "native" | "prompt_json"`
    #[serde(default = "default_tool_call_mode")]
    pub tool_call_mode: String,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_start: true,
            provider: "local".to_string(),
            // Empty means auto-resolve from the app install directory (`bin/llama/` & `models/`).
            llama_server_path: String::new(),
            model_path: String::new(),
            port: 0,
            ctx_size: 8192,
            gpu_layers: 99,
            threads: 0,
            extra_args: Vec::new(),
            hf_endpoint: "https://huggingface.co".to_string(),
            remote_base_url: String::new(),
            remote_api_key: String::new(),
            remote_model: String::new(),
            remote_ctx_size: default_remote_ctx_size(),
            vision_mode: default_vision_mode(),
            vision_base_url: String::new(),
            vision_api_key: String::new(),
            vision_model: String::new(),
            mmproj_path: String::new(),
            blender_path: String::new(),
            tool_call_mode: default_tool_call_mode(),
        }
    }
}

impl LlmConfig {
    pub fn is_cloud(&self) -> bool {
        self.provider.eq_ignore_ascii_case("cloud")
    }

    pub fn effective_ctx_size(&self) -> u32 {
        if self.is_cloud() {
            self.remote_ctx_size.max(self.ctx_size)
        } else {
            self.ctx_size
        }
    }

    pub fn prefers_prompt_json_tools(&self) -> bool {
        match self.tool_call_mode.trim().to_ascii_lowercase().as_str() {
            "prompt_json" => true,
            "native" => false,
            // Default "auto" tries Native first (supported by cloud APIs and llama-server --jinja),
            // and `chat_with_tools` auto-downgrades to PromptJson if an endpoint rejects `tools`.
            _ => false,
        }
    }

    pub fn vision_enabled(&self) -> bool {
        !self.vision_mode.trim().eq_ignore_ascii_case("disabled")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub language: String,
    pub wall_style: String,
    pub theme: String,
    pub window_color: String,
    pub font_family: String,
    pub font_size: u16,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            language: "zh-CN".to_string(),
            wall_style: "bricks".to_string(),
            theme: "light".to_string(),
            window_color: String::new(),
            font_family: "Microsoft YaHei UI".to_string(),
            font_size: 15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoDefaults {
    pub new_repo_storage: String,
}

impl Default for RepoDefaults {
    fn default() -> Self {
        Self {
            new_repo_storage: "local".to_string(),
        }
    }
}

impl Config {
    pub fn load(home: &Home) -> Result<Config> {
        let path = home.config_path();
        if !path.exists() {
            let cfg = Config::default();
            cfg.save(home)?;
            return Ok(cfg);
        }
        let raw = std::fs::read_to_string(&path)?;
        let cfg: Config = serde_json::from_str(&raw)?;
        Ok(cfg)
    }

    pub fn save(&self, home: &Home) -> Result<()> {
        with_lock(home, || {
            let json = serde_json::to_string_pretty(self)?;
            write_text_atomic(&home.config_path(), &format!("{json}\n"))
        })
    }
}
