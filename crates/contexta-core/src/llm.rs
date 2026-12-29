use std::fs;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{Config, LlmConfig};
use crate::error::{CoreError, Result};
use crate::paths::Home;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm: Option<RuntimeLlm>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeLlm {
    pub base_url: String,
    pub model: String,
    pub pid: u32,
    pub app_pid: u32,
    pub started: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct ChatOptions {
    pub temperature: f32,
    pub max_tokens: u32,
    pub stop: Vec<String>,
    pub timeout_secs: u64,
    pub ctx_size: u32,
}

impl Default for ChatOptions {
    fn default() -> Self {
        Self {
            temperature: 0.3,
            max_tokens: 1024,
            stop: Vec::new(),
            timeout_secs: 120,
            ctx_size: 8192,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LlmClient {
    base_url: String,
    api_key: Option<String>,
    model: Option<String>,
    is_remote: bool,
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .build()
            .map_err(|e| CoreError::Internal(format!("创建 HTTP 客户端失败: {e}")))?;
        Ok(Self {
            base_url: base_url.into().trim().trim_end_matches('/').to_string(),
            api_key: None,
            model: Some("local".to_string()),
            is_remote: false,
            http,
        })
    }

    pub fn new_remote(
        base_url: impl Into<String>,
        api_key: Option<String>,
        model: Option<String>,
    ) -> Result<Self> {
        let base = base_url.into().trim().trim_end_matches('/').to_string();
        if base.is_empty() {
            return Err(CoreError::InvalidArgument(
                "云端模型 Base URL 不能为空".to_string(),
            ));
        }
        let http = reqwest::Client::builder()
            .build()
            .map_err(|e| CoreError::Internal(format!("创建 HTTP 客户端失败: {e}")))?;
        Ok(Self {
            base_url: base,
            api_key: api_key
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty()),
            model: model
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty()),
            is_remote: true,
            http,
        })
    }

    /// Build a remote client from `LlmConfig` without checking `enabled` (useful for connectivity tests).
    pub fn build_remote(cfg: &LlmConfig) -> Result<Self> {
        Self::new_remote(
            &cfg.remote_base_url,
            Some(cfg.remote_api_key.clone()),
            Some(cfg.remote_model.clone()),
        )
    }

    pub fn from_cloud_config(cfg: &LlmConfig) -> Result<Option<Self>> {
        if !cfg.is_cloud() || !cfg.enabled || cfg.remote_base_url.trim().is_empty() {
            return Ok(None);
        }
        Ok(Some(Self::build_remote(cfg)?))
    }

    pub fn from_home(home: &Home) -> Result<Option<Self>> {
        if let Ok(cfg) = Config::load(home) {
            if cfg.llm.is_cloud() {
                return Self::from_cloud_config(&cfg.llm);
            }
        }
        Self::from_runtime(home)
    }

    pub fn from_runtime(home: &Home) -> Result<Option<Self>> {
        let path = home.runtime_path();
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)?;
        let info: RuntimeInfo = match serde_json::from_str(&raw) {
            Ok(i) => i,
            Err(_) => return Ok(None),
        };
        let Some(llm) = info.llm else {
            return Ok(None);
        };
        if !is_pid_alive(llm.pid) {
            return Ok(None);
        }
        Ok(Some(Self::new(llm.base_url)?))
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn is_remote(&self) -> bool {
        self.is_remote
    }

    pub async fn health(&self) -> Result<bool> {
        if self.is_remote {
            let url = models_url(&self.base_url);
            let mut req = self.http.get(&url).timeout(Duration::from_secs(5));
            if let Some(ref key) = self.api_key {
                req = req.bearer_auth(key);
            }
            return Ok(matches!(req.send().await, Ok(r) if r.status().is_success()));
        }
        let url = format!("{}/health", self.base_url);
        let resp = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(3))
            .send()
            .await;
        match resp {
            Ok(r) => Ok(r.status().is_success()),
            Err(_) => Ok(false),
        }
    }

    pub async fn simple_chat(
        &self,
        system: &str,
        user: &str,
        opts: &ChatOptions,
    ) -> Result<String> {
        let msgs = [
            ChatMessage {
                role: "system".to_string(),
                content: system.to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: user.to_string(),
            },
        ];
        self.chat(&msgs, opts).await
    }

    async fn resolve_model_name(&self) -> Result<String> {
        if let Some(ref m) = self.model {
            return Ok(m.clone());
        }
        let url = models_url(&self.base_url);
        let mut req = self.http.get(&url).timeout(Duration::from_secs(10));
        if let Some(ref key) = self.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(|e| {
            CoreError::Internal(format!(
                "未填写模型名，尝试从 {url} 自动获取模型列表失败: {e}"
            ))
        })?;
        if !resp.status().is_success() {
            let status = resp.status();
            return Err(CoreError::Internal(format!(
                "未填写模型名，且 {url} 返回错误 {status}，请在设置中填写模型名称"
            )));
        }

        #[derive(Deserialize)]
        struct ModelsResp {
            #[serde(default)]
            data: Vec<ModelEntry>,
        }
        #[derive(Deserialize)]
        struct ModelEntry {
            id: String,
        }

        let parsed: ModelsResp = resp.json().await.map_err(|e| {
            CoreError::Internal(format!("解析模型列表响应失败: {e}，请在设置中填写模型名称"))
        })?;
        parsed
            .data
            .into_iter()
            .map(|m| m.id)
            .find(|id| !id.trim().is_empty())
            .ok_or_else(|| {
                CoreError::Internal(
                    "模型列表为空，请在设置中手动填写模型名称".to_string(),
                )
            })
    }

    pub async fn chat(&self, msgs: &[ChatMessage], opts: &ChatOptions) -> Result<String> {
        // Rough token guard (chars / 2)
        let budget_tokens = opts
            .ctx_size
            .saturating_sub(opts.max_tokens)
            .saturating_sub(256) as usize;
        let budget_chars = budget_tokens.saturating_mul(2).max(512);

        let mut adjusted = msgs.to_vec();
        let total_chars: usize = adjusted.iter().map(|m| m.content.chars().count()).sum();
        if total_chars > budget_chars {
            let excess = total_chars - budget_chars;
            if let Some(last_user) = adjusted.iter_mut().rev().find(|m| m.role == "user") {
                let keep = last_user.content.chars().count().saturating_sub(excess);
                last_user.content = last_user.content.chars().take(keep).collect();
                tracing::warn!("LLM 输入超长（估算 {total_chars} 字符 > {budget_chars}），已截断用户消息尾部");
            }
        }

        let model_name = self.resolve_model_name().await?;

        #[derive(Serialize)]
        struct Body<'a> {
            model: &'a str,
            messages: &'a [ChatMessage],
            temperature: f32,
            max_tokens: u32,
            stream: bool,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            stop: &'a Vec<String>,
        }

        let body = Body {
            model: &model_name,
            messages: &adjusted,
            temperature: opts.temperature,
            max_tokens: opts.max_tokens,
            stream: false,
            stop: &opts.stop,
        };

        let url = chat_completions_url(&self.base_url);
        let mut req = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(opts.timeout_secs))
            .json(&body);
        if let Some(ref key) = self.api_key {
            req = req.bearer_auth(key);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| CoreError::Internal(format!("调用模型接口失败: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(CoreError::Internal(format!(
                "模型接口返回错误 {status}: {text}"
            )));
        }

        #[derive(Deserialize)]
        struct Resp {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: RespMsg,
        }
        #[derive(Deserialize)]
        struct RespMsg {
            #[serde(default)]
            content: Option<String>,
        }

        let parsed: Resp = resp
            .json()
            .await
            .map_err(|e| CoreError::Internal(format!("解析模型响应失败: {e}")))?;
        let raw = parsed
            .choices
            .first()
            .and_then(|c| c.message.content.clone())
            .unwrap_or_default();

        Ok(strip_think_tags(&raw))
    }
}

fn ends_with_version_segment(base: &str) -> bool {
    let trimmed = base.trim_end_matches('/');
    let Some(last) = trimmed.rsplit('/').next() else {
        return false;
    };
    let Some(digits) = last.strip_prefix('v') else {
        return false;
    };
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

pub fn chat_completions_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if ends_with_version_segment(trimmed) {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

pub fn models_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/chat/completions") {
        format!("{prefix}/models")
    } else if ends_with_version_segment(trimmed) {
        format!("{trimmed}/models")
    } else {
        format!("{trimmed}/v1/models")
    }
}

/// Strip `<think>...</think>` blocks emitted by reasoning models like MiniCPM.
pub fn strip_think_tags(input: &str) -> String {
    let mut s = input.to_string();
    while let Some(start) = s.find("<think>") {
        if let Some(end_rel) = s[start..].find("</think>") {
            let end = start + end_rel + "</think>".len();
            s.replace_range(start..end, "");
        } else {
            s.truncate(start);
            break;
        }
    }
    s.trim().to_string()
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new("tasklist");
        cmd.args(["/FI", &format!("PID eq {pid}"), "/NH"]);
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
        if let Ok(out) = cmd.output() {
            let s = String::from_utf8_lossy(&out.stdout);
            return s.contains(&pid.to_string());
        }
        false
    }
    #[cfg(not(windows))]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_resolution_handles_common_openai_base_urls() {
        assert_eq!(
            chat_completions_url("http://127.0.0.1:8080"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_url("https://api.openai.com/v1/"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_url("https://dashscope.aliyuncs.com/compatible-mode/v1"),
            "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_url("https://open.bigmodel.cn/api/paas/v4"),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(
            chat_completions_url("https://example.com/custom/v1/chat/completions"),
            "https://example.com/custom/v1/chat/completions"
        );
        assert_eq!(
            models_url("https://api.openai.com/v1"),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            models_url("https://api.deepseek.com"),
            "https://api.deepseek.com/v1/models"
        );
    }

    #[test]
    fn cloud_config_builds_client_only_when_configured() {
        let mut cfg = LlmConfig::default();
        assert!(!cfg.is_cloud());
        assert!(LlmClient::from_cloud_config(&cfg).unwrap().is_none());

        cfg.provider = "cloud".to_string();
        assert!(cfg.is_cloud());
        assert!(LlmClient::from_cloud_config(&cfg).unwrap().is_none());

        cfg.remote_base_url = "https://api.openai.com/v1/".to_string();
        cfg.remote_api_key = "sk-test".to_string();
        let c = LlmClient::from_cloud_config(&cfg).unwrap().unwrap();
        assert_eq!(c.base_url(), "https://api.openai.com/v1");
        assert!(c.is_remote());
        assert_eq!(cfg.effective_ctx_size(), 65536);

        let local_cfg = LlmConfig::default();
        assert_eq!(local_cfg.effective_ctx_size(), 8192);
        let local_c = LlmClient::new("http://127.0.0.1:8080").unwrap();
        assert!(!local_c.is_remote());
    }
}
