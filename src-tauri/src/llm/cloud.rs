use contexta_core::config::Config;
use contexta_core::llm::LlmClient;
use contexta_core::paths::Home;

use super::runtime::LlmStatus;

pub struct CloudBackend;

impl CloudBackend {
    pub fn status(cfg: &Config) -> LlmStatus {
        let url = cfg.llm.remote_base_url.trim();
        let ready = cfg.llm.enabled && !url.is_empty();
        LlmStatus {
            state: if ready { "ready" } else { "stopped" }.to_string(),
            provider: "cloud".to_string(),
            message: if cfg.llm.enabled && url.is_empty() {
                Some("请填写云端模型 Base URL".to_string())
            } else {
                None
            },
            base_url: (!url.is_empty()).then(|| url.to_string()),
            version: None,
        }
    }

    pub fn client(cfg: &Config) -> Option<LlmClient> {
        LlmClient::from_cloud_config(&cfg.llm).ok().flatten()
    }

    pub fn test_client(cfg: &Config) -> Result<LlmClient, String> {
        LlmClient::build_remote(&cfg.llm).map_err(|e| e.to_string())
    }

    pub fn start(home: &Home, cfg: &mut Config) -> Result<LlmStatus, String> {
        if cfg.llm.remote_base_url.trim().is_empty() {
            return Err("请先填写云端模型 Base URL".to_string());
        }
        cfg.llm.enabled = true;
        cfg.save(home).map_err(|e| e.to_string())?;
        Ok(Self::status(cfg))
    }

    pub fn stop(home: &Home, cfg: &mut Config) -> LlmStatus {
        cfg.llm.enabled = false;
        let _ = cfg.save(home);
        Self::status(cfg)
    }
}
