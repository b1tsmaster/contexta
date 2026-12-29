use contexta_core::config::Config;
use contexta_core::llm::{ChatOptions, LlmClient};
use contexta_core::paths::Home;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::cloud::CloudBackend;
use super::local::LocalBackend;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmStatus {
    pub state: String,    // "stopped" | "starting" | "ready" | "stopping" | "error"
    pub provider: String, // "local" | "cloud"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl Default for LlmStatus {
    fn default() -> Self {
        Self {
            state: "stopped".to_string(),
            provider: "local".to_string(),
            message: None,
            base_url: None,
            version: None,
        }
    }
}

#[derive(Clone)]
pub struct LlmRuntime {
    home: Home,
    app: AppHandle,
    local: LocalBackend,
}

impl LlmRuntime {
    pub fn new(home: Home, app: AppHandle) -> Self {
        let local = LocalBackend::new(home.clone(), app.clone());
        Self { home, app, local }
    }

    pub async fn status(&self) -> LlmStatus {
        let cfg_opt = Config::load(&self.home).ok();
        if let Some(ref cfg) = cfg_opt {
            if cfg.llm.is_cloud() {
                return CloudBackend::status(cfg);
            }
        }
        self.local.status(cfg_opt.as_ref()).await
    }

    pub async fn sync_with_config(&self, cfg: &Config) {
        if cfg.llm.is_cloud() {
            self.local.stop_silent().await;
            let _ = self.app.emit("llm://status", CloudBackend::status(cfg));
        } else if !self.local.has_running_child().await {
            self.local.emit_stopped().await;
        }
    }

    pub async fn client(&self) -> Option<LlmClient> {
        if let Ok(cfg) = Config::load(&self.home) {
            if cfg.llm.is_cloud() {
                return CloudBackend::client(&cfg);
            }
        }
        self.local.client().await
    }

    async fn test_client(&self, cfg: &Config) -> Result<LlmClient, String> {
        if cfg.llm.is_cloud() {
            CloudBackend::test_client(cfg)
        } else {
            self.local
                .client()
                .await
                .ok_or_else(|| "本地模型未就绪，请先启动".to_string())
        }
    }

    pub async fn start(&self) -> Result<(), String> {
        let mut cfg = Config::load(&self.home).map_err(|e| e.to_string())?;
        if cfg.llm.is_cloud() {
            match CloudBackend::start(&self.home, &mut cfg) {
                Ok(status) => {
                    let _ = self.app.emit("llm://status", status);
                    Ok(())
                }
                Err(msg) => {
                    let _ = self.app.emit(
                        "llm://status",
                        LlmStatus {
                            state: "error".to_string(),
                            provider: "cloud".to_string(),
                            message: Some(msg.clone()),
                            base_url: None,
                            version: None,
                        },
                    );
                    Err(msg)
                }
            }
        } else {
            self.local.start(&cfg).await
        }
    }

    pub async fn stop(&self) {
        if let Ok(mut cfg) = Config::load(&self.home) {
            if cfg.llm.is_cloud() {
                let status = CloudBackend::stop(&self.home, &mut cfg);
                let _ = self.app.emit("llm://status", status);
                return;
            }
        }
        self.local.stop().await;
    }

    pub async fn test_chat(&self, prompt: &str) -> Result<String, String> {
        let cfg = Config::load(&self.home).map_err(|e| e.to_string())?;
        let client = self.test_client(&cfg).await?;
        client
            .simple_chat(
                "你是 Contexta 的助手，请用简洁的简体中文回答。",
                prompt,
                &ChatOptions {
                    temperature: 0.3,
                    max_tokens: 512,
                    ctx_size: cfg.llm.effective_ctx_size(),
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    pub fn force_kill_sync(&self) {
        self.local.force_kill_sync();
    }
}
