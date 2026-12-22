use std::fs;
use std::time::Duration;

use serde::{Deserialize, Serialize};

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
    http: reqwest::Client,
}

impl LlmClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .build()
            .map_err(|e| CoreError::Internal(format!("创建 HTTP 客户端失败: {e}")))?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
        })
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

    pub async fn health(&self) -> Result<bool> {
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
            model: "local",
            messages: &adjusted,
            temperature: opts.temperature,
            max_tokens: opts.max_tokens,
            stream: false,
            stop: &opts.stop,
        };

        let url = format!("{}/v1/chat/completions", self.base_url);
        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_secs(opts.timeout_secs))
            .json(&body)
            .send()
            .await
            .map_err(|e| CoreError::Internal(format!("调用本地模型失败: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(CoreError::Internal(format!(
                "本地模型返回错误 {status}: {text}"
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
            content: String,
        }

        let parsed: Resp = resp
            .json()
            .await
            .map_err(|e| CoreError::Internal(format!("解析本地模型响应失败: {e}")))?;
        let raw = parsed
            .choices
            .first()
            .map(|c| c.message.content.clone())
            .unwrap_or_default();

        Ok(strip_think_tags(&raw))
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
