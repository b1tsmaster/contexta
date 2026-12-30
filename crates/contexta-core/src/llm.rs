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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallMode {
    Native,
    PromptJson,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

impl ToolDef {
    fn to_openai_tool(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters,
            }
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenAiToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: OpenAiToolFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenAiToolFunction {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text { text: String },
    ImageUrl { image_url: ImageUrlRef },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageUrlRef {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

impl MessageContent {
    pub fn as_text(&self) -> String {
        match self {
            MessageContent::Text(s) => s.clone(),
            MessageContent::Parts(parts) => parts
                .iter()
                .filter_map(|p| match p {
                    ContentPart::Text { text } => Some(text.as_str()),
                    ContentPart::ImageUrl { .. } => Some("[image]"),
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    pub fn char_len(&self) -> usize {
        match self {
            MessageContent::Text(s) => s.chars().count(),
            MessageContent::Parts(parts) => parts
                .iter()
                .map(|p| match p {
                    ContentPart::Text { text } => text.chars().count(),
                    // Estimate image tokens loosely as ~1000 chars so text budget isn't crushed
                    ContentPart::ImageUrl { .. } => 1000,
                })
                .sum(),
        }
    }
}

impl From<String> for MessageContent {
    fn from(s: String) -> Self {
        MessageContent::Text(s)
    }
}

impl From<&str> for MessageContent {
    fn from(s: &str) -> Self {
        MessageContent::Text(s.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<MessageContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OpenAiToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl AgentMessage {
    pub fn system(text: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: Some(MessageContent::Text(text.into())),
            tool_calls: None,
            tool_call_id: None,
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: Some(MessageContent::Text(text.into())),
            tool_calls: None,
            tool_call_id: None,
        }
    }

    pub fn user_with_image(text: impl Into<String>, data_url: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: Some(MessageContent::Parts(vec![
                ContentPart::Text { text: text.into() },
                ContentPart::ImageUrl {
                    image_url: ImageUrlRef {
                        url: data_url.into(),
                        detail: Some("auto".to_string()),
                    },
                },
            ])),
            tool_calls: None,
            tool_call_id: None,
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: Some(MessageContent::Text(text.into())),
            tool_calls: None,
            tool_call_id: None,
        }
    }

    pub fn assistant_tool_calls(text: Option<String>, calls: &[ToolCall]) -> Self {
        let tc = calls
            .iter()
            .map(|c| OpenAiToolCall {
                id: c.id.clone(),
                kind: "function".to_string(),
                function: OpenAiToolFunction {
                    name: c.name.clone(),
                    arguments: serde_json::to_string(&c.arguments)
                        .unwrap_or_else(|_| "{}".to_string()),
                },
            })
            .collect();
        Self {
            role: "assistant".to_string(),
            content: text.filter(|s| !s.is_empty()).map(MessageContent::Text),
            tool_calls: Some(tc),
            tool_call_id: None,
        }
    }

    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(MessageContent::Text(content.into())),
            tool_calls: None,
            tool_call_id: Some(call_id.into()),
        }
    }

    pub fn char_len(&self) -> usize {
        let c = self.content.as_ref().map(|x| x.char_len()).unwrap_or(0);
        let tc = self
            .tool_calls
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|t| t.function.name.len() + t.function.arguments.chars().count() + 16)
                    .sum::<usize>()
            })
            .unwrap_or(0);
        c + tc
    }
}

#[derive(Debug, Clone)]
pub struct AgentTurnResponse {
    pub content: String,
    /// Extracted `<think>...</think>` reasoning emitted by models such as MiniCPM / DeepSeek.
    pub reasoning: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub mode_used: ToolCallMode,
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

    /// Resolve a Vision-capable client according to `LlmConfig.vision_mode`.
    pub fn from_vision_config(cfg: &LlmConfig, home: &Home) -> Result<Option<Self>> {
        if !cfg.vision_enabled() {
            return Ok(None);
        }
        let mode = cfg.vision_mode.trim().to_ascii_lowercase();
        let has_dedicated = !cfg.vision_base_url.trim().is_empty();
        if mode == "dedicated" {
            if !has_dedicated {
                return Ok(None);
            }
            return Ok(Some(Self::new_remote(
                &cfg.vision_base_url,
                Some(cfg.vision_api_key.clone()),
                Some(cfg.vision_model.clone()),
            )?));
        }
        // "auto": prefer dedicated if configured, else cloud main model, else local if mmproj set.
        if has_dedicated {
            return Ok(Some(Self::new_remote(
                &cfg.vision_base_url,
                Some(cfg.vision_api_key.clone()),
                Some(cfg.vision_model.clone()),
            )?));
        }
        if cfg.is_cloud() {
            return Self::from_cloud_config(cfg);
        }
        if !cfg.mmproj_path.trim().is_empty() && std::path::Path::new(cfg.mmproj_path.trim()).exists() {
            return Self::from_runtime(home);
        }
        Ok(None)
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

    /// Single-shot multimodal vision call (`image_url` data URL + text prompt).
    pub async fn describe_image(
        &self,
        data_url: &str,
        prompt: &str,
        opts: &ChatOptions,
    ) -> Result<String> {
        let model_name = self.resolve_model_name().await?;
        let msgs = vec![AgentMessage::user_with_image(prompt, data_url)];

        #[derive(Serialize)]
        struct Body<'a> {
            model: &'a str,
            messages: &'a [AgentMessage],
            temperature: f32,
            max_tokens: u32,
            stream: bool,
        }

        let body = Body {
            model: &model_name,
            messages: &msgs,
            temperature: opts.temperature,
            max_tokens: opts.max_tokens,
            stream: false,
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
            .map_err(|e| CoreError::Internal(format!("调用视觉模型失败: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(CoreError::Internal(format!(
                "视觉模型返回错误 {status}: {text}"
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
            .map_err(|e| CoreError::Internal(format!("解析视觉模型响应失败: {e}")))?;
        let raw = parsed
            .choices
            .first()
            .and_then(|c| c.message.content.clone())
            .unwrap_or_default();
        Ok(strip_think_tags(&raw))
    }

    /// Multi-turn chat supporting Native OpenAI tool calling and Prompt-JSON fallback.
    /// Automatically downgrades from `Native` to `PromptJson` if the endpoint rejects `tools`.
    pub async fn chat_with_tools(
        &self,
        msgs: &[AgentMessage],
        tools: &[ToolDef],
        mode: ToolCallMode,
        opts: &ChatOptions,
    ) -> Result<AgentTurnResponse> {
        if tools.is_empty() {
            let plain = flatten_to_chat_messages(msgs, None);
            let text = self.chat(&plain, opts).await?;
            return Ok(AgentTurnResponse {
                content: text,
                reasoning: None,
                tool_calls: Vec::new(),
                mode_used: mode,
            });
        }

        if mode == ToolCallMode::Native {
            match self.chat_with_native_tools(msgs, tools, opts).await {
                Ok(resp) => return Ok(resp),
                Err(e) if is_tools_unsupported_error(&e) => {
                    tracing::warn!("端点不支持原生 tools，自动降级为 PromptJson 模式: {e}");
                }
                Err(e) => return Err(e),
            }
        }

        // Prompt-JSON mode
        let instructions = build_prompt_json_tool_instructions(tools);
        let plain = flatten_to_chat_messages(msgs, Some(&instructions));
        let raw_with_think = self.chat_raw_preserving_think(&plain, opts).await?;
        let (reasoning, raw) = split_think_tags(&raw_with_think);
        let (clean_text, calls) = parse_prompt_json_tool_calls(&raw);
        Ok(AgentTurnResponse {
            content: clean_text,
            reasoning,
            tool_calls: calls,
            mode_used: ToolCallMode::PromptJson,
        })
    }

    async fn chat_raw_preserving_think(
        &self,
        msgs: &[ChatMessage],
        opts: &ChatOptions,
    ) -> Result<String> {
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
            messages: msgs,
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
            #[serde(default)]
            reasoning_content: Option<String>,
        }
        let parsed: Resp = resp
            .json()
            .await
            .map_err(|e| CoreError::Internal(format!("解析模型响应失败: {e}")))?;
        let Some(m) = parsed.choices.into_iter().next().map(|c| c.message) else {
            return Ok(String::new());
        };
        let content = m.content.unwrap_or_default();
        if let Some(rc) = m.reasoning_content.filter(|s| !s.trim().is_empty()) {
            Ok(format!("<think>{rc}</think>\n{content}"))
        } else {
            Ok(content)
        }
    }

    async fn chat_with_native_tools(
        &self,
        msgs: &[AgentMessage],
        tools: &[ToolDef],
        opts: &ChatOptions,
    ) -> Result<AgentTurnResponse> {
        let model_name = self.resolve_model_name().await?;
        let openai_tools: Vec<serde_json::Value> =
            tools.iter().map(|t| t.to_openai_tool()).collect();

        #[derive(Serialize)]
        struct Body<'a> {
            model: &'a str,
            messages: &'a [AgentMessage],
            tools: &'a [serde_json::Value],
            tool_choice: &'static str,
            temperature: f32,
            max_tokens: u32,
            stream: bool,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            stop: &'a Vec<String>,
        }

        let body = Body {
            model: &model_name,
            messages: msgs,
            tools: &openai_tools,
            tool_choice: "auto",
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
            #[serde(default)]
            reasoning_content: Option<String>,
            #[serde(default)]
            tool_calls: Vec<RawToolCall>,
        }
        #[derive(Deserialize)]
        struct RawToolCall {
            #[serde(default)]
            id: String,
            function: RawFn,
        }
        #[derive(Deserialize)]
        struct RawFn {
            name: String,
            #[serde(default)]
            arguments: String,
        }

        let parsed: Resp = resp
            .json()
            .await
            .map_err(|e| CoreError::Internal(format!("解析模型响应失败: {e}")))?;
        let msg = parsed.choices.into_iter().next().map(|c| c.message);
        let Some(msg) = msg else {
            return Ok(AgentTurnResponse {
                content: String::new(),
                reasoning: None,
                tool_calls: Vec::new(),
                mode_used: ToolCallMode::Native,
            });
        };

        let (tag_reasoning, content) = split_think_tags(&msg.content.unwrap_or_default());
        let reasoning = msg
            .reasoning_content
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or(tag_reasoning);
        let mut calls = Vec::new();
        for (idx, tc) in msg.tool_calls.into_iter().enumerate() {
            let args = parse_json_tolerant(&tc.function.arguments)
                .unwrap_or_else(|| serde_json::json!({}));
            let id = if tc.id.trim().is_empty() {
                format!("call_{}", idx + 1)
            } else {
                tc.id
            };
            calls.push(ToolCall {
                id,
                name: tc.function.name,
                arguments: args,
            });
        }

        // Some OpenAI-compatible proxies silently ignore `tools` and emit fenced tool_call blocks
        if calls.is_empty() && (content.contains("```tool_call") || content.contains("<tool_call>")) {
            let (clean, parsed_calls) = parse_prompt_json_tool_calls(&content);
            if !parsed_calls.is_empty() {
                return Ok(AgentTurnResponse {
                    content: clean,
                    reasoning,
                    tool_calls: parsed_calls,
                    mode_used: ToolCallMode::PromptJson,
                });
            }
        }

        Ok(AgentTurnResponse {
            content,
            reasoning,
            tool_calls: calls,
            mode_used: ToolCallMode::Native,
        })
    }
}

fn is_tools_unsupported_error(err: &CoreError) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    let has_status = msg.contains("400") || msg.contains("404") || msg.contains("422") || msg.contains("501");
    let mentions_tools = msg.contains("tool")
        || msg.contains("function")
        || msg.contains("unsupported")
        || msg.contains("not implemented")
        || msg.contains("unknown field")
        || msg.contains("extra inputs");
    has_status && mentions_tools
}

pub fn build_prompt_json_tool_instructions(tools: &[ToolDef]) -> String {
    let mut out = String::from(
        "你可以使用以下只读工具探索文件夹。每次若需调用工具，请输出一个或多个如下格式的代码块：\n\
         ```tool_call\n\
         {\"name\": \"工具名\", \"arguments\": {\"参数名\": \"值\"}}\n\
         ```\n\
         不要编造未读取到的文件内容。若信息已经足够，请直接给出最终答复，不要再输出 tool_call 代码块。\n\n可用工具：\n",
    );
    for t in tools {
        let params = serde_json::to_string(&t.parameters).unwrap_or_else(|_| "{}".to_string());
        out.push_str(&format!("- `{}`: {} | 参数 schema: {}\n", t.name, t.description, params));
    }
    out
}

fn flatten_to_chat_messages(
    msgs: &[AgentMessage],
    extra_system: Option<&str>,
) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::new();
    let mut injected = false;
    for m in msgs {
        match m.role.as_str() {
            "system" => {
                let mut text = m.content.as_ref().map(|c| c.as_text()).unwrap_or_default();
                if let Some(extra) = extra_system {
                    if !injected {
                        text.push_str("\n\n");
                        text.push_str(extra);
                        injected = true;
                    }
                }
                out.push(ChatMessage {
                    role: "system".to_string(),
                    content: text,
                });
            }
            "assistant" => {
                let mut parts = Vec::new();
                if let Some(ref c) = m.content {
                    let t = c.as_text();
                    if !t.is_empty() {
                        parts.push(t);
                    }
                }
                if let Some(ref tcs) = m.tool_calls {
                    for tc in tcs {
                        parts.push(format!(
                            "```tool_call\n{{\"name\":\"{}\",\"arguments\":{}}}\n```",
                            tc.function.name, tc.function.arguments
                        ));
                    }
                }
                out.push(ChatMessage {
                    role: "assistant".to_string(),
                    content: parts.join("\n"),
                });
            }
            "tool" => {
                let id = m.tool_call_id.as_deref().unwrap_or("tool");
                let text = m.content.as_ref().map(|c| c.as_text()).unwrap_or_default();
                out.push(ChatMessage {
                    role: "user".to_string(),
                    content: format!("[工具结果 {id}]\n{text}"),
                });
            }
            other => {
                out.push(ChatMessage {
                    role: other.to_string(),
                    content: m.content.as_ref().map(|c| c.as_text()).unwrap_or_default(),
                });
            }
        }
    }
    if let Some(extra) = extra_system {
        if !injected {
            out.insert(
                0,
                ChatMessage {
                    role: "system".to_string(),
                    content: extra.to_string(),
                },
            );
        }
    }
    out
}

/// Extract tool calls emitted in Prompt-JSON format (` ```tool_call ... ``` ` or `<tool_call>...</tool_call>`).
/// Returns `(cleaned_text_without_blocks, parsed_tool_calls)`.
pub fn parse_prompt_json_tool_calls(raw: &str) -> (String, Vec<ToolCall>) {
    let mut calls = Vec::new();
    let mut cleaned = String::with_capacity(raw.len());
    let mut rest = raw;
    let mut seq = 1usize;

    while !rest.is_empty() {
        let next_fence = rest.find("```tool_call").map(|i| (i, "fence"));
        let next_xml = rest.find("<tool_call>").map(|i| (i, "xml"));
        let pick = match (next_fence, next_xml) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some((pos, kind)) = pick else {
            cleaned.push_str(rest);
            break;
        };
        cleaned.push_str(&rest[..pos]);
        let after_open = if kind == "fence" {
            let s = &rest[pos + "```tool_call".len()..];
            // Skip optional rest of opening line (e.g. `json` or `\r\n`)
            s.find('\n').map(|nl| &s[nl + 1..]).unwrap_or(s)
        } else {
            &rest[pos + "<tool_call>".len()..]
        };
        let close_marker = if kind == "fence" { "```" } else { "</tool_call>" };
        let Some(end_rel) = after_open.find(close_marker) else {
            // Unclosed block: try parsing remaining substring tolerantly
            let block = after_open.trim();
            push_parsed_calls(block, &mut calls, &mut seq);
            break;
        };
        let block = after_open[..end_rel].trim();
        push_parsed_calls(block, &mut calls, &mut seq);
        rest = &after_open[end_rel + close_marker.len()..];
    }

    (cleaned.trim().to_string(), calls)
}

fn push_parsed_calls(block: &str, out: &mut Vec<ToolCall>, seq: &mut usize) {
    let Some(val) = parse_json_tolerant(block) else {
        return;
    };
    let items = match val {
        serde_json::Value::Array(arr) => arr,
        other => vec![other],
    };
    for item in items {
        let Some(obj) = item.as_object() else { continue };
        let name = obj
            .get("name")
            .or_else(|| obj.get("tool"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let Some(name) = name else { continue };
        let arguments = match obj.get("arguments").or_else(|| obj.get("args")).or_else(|| obj.get("parameters")) {
            Some(serde_json::Value::String(s)) => {
                parse_json_tolerant(s).unwrap_or_else(|| serde_json::json!({}))
            }
            Some(v) => v.clone(),
            None => serde_json::json!({}),
        };
        out.push(ToolCall {
            id: format!("pj_{}", *seq),
            name,
            arguments,
        });
        *seq += 1;
    }
}

/// Parse JSON tolerating optional markdown code fences and trailing commas before `}` or `]`.
pub fn parse_json_tolerant(raw: &str) -> Option<serde_json::Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return Some(v);
    }
    // Strip outer ```...``` fence if present
    let unfenced = if let Some(s) = trimmed.strip_prefix("```") {
        let s = s.find('\n').map(|i| &s[i + 1..]).unwrap_or(s);
        s.strip_suffix("```").unwrap_or(s).trim()
    } else {
        trimmed
    };
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(unfenced) {
        return Some(v);
    }
    // Slice between first { or [ and matching last } or ]
    let first_obj = unfenced.find('{');
    let first_arr = unfenced.find('[');
    let sliced = match (first_obj, first_arr) {
        (Some(o), Some(a)) if a < o => {
            let end = unfenced.rfind(']')?;
            (end >= a).then(|| &unfenced[a..=end])?
        }
        (Some(o), _) => {
            let end = unfenced.rfind('}')?;
            (end >= o).then(|| &unfenced[o..=end])?
        }
        (None, Some(a)) => {
            let end = unfenced.rfind(']')?;
            (end >= a).then(|| &unfenced[a..=end])?
        }
        (None, None) => return None,
    };
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(sliced) {
        return Some(v);
    }
    // Remove simple trailing commas: `,}` / `,]`
    let mut fixed = String::with_capacity(sliced.len());
    let chars: Vec<char> = sliced.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == ',' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && (chars[j] == '}' || chars[j] == ']') {
                continue;
            }
        }
        fixed.push(chars[i]);
    }
    serde_json::from_str::<serde_json::Value>(&fixed).ok()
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

/// Split `<think>...</think>` blocks emitted by reasoning models like MiniCPM/DeepSeek
/// into `(Option<reasoning>, cleaned_content)`.
pub fn split_think_tags(input: &str) -> (Option<String>, String) {
    let mut s = input.to_string();
    let mut thoughts = Vec::new();
    while let Some(start) = s.find("<think>") {
        let after_open = start + "<think>".len();
        if let Some(end_rel) = s[after_open..].find("</think>") {
            let end = after_open + end_rel;
            let inner = s[after_open..end].trim();
            if !inner.is_empty() {
                thoughts.push(inner.to_string());
            }
            s.replace_range(start..(end + "</think>".len()), "");
        } else {
            let inner = s[after_open..].trim();
            if !inner.is_empty() {
                thoughts.push(inner.to_string());
            }
            s.truncate(start);
            break;
        }
    }
    let reasoning = if thoughts.is_empty() {
        None
    } else {
        Some(thoughts.join("\n\n"))
    };
    (reasoning, s.trim().to_string())
}

/// Strip `<think>...</think>` blocks emitted by reasoning models like MiniCPM.
pub fn strip_think_tags(input: &str) -> String {
    split_think_tags(input).1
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

    #[test]
    fn prompt_json_tool_call_parsing_handles_valid_and_malformed() {
        let raw = r#"<think>let me inspect</think>
先看看目录结构：
```tool_call
{"name": "list_dir", "arguments": {"path": ".",},}
```
然后再查符号：
<tool_call>
{"name": "code_find_symbol", "arguments": {"query": "Store"}}
</tool_call>
```tool_call
{not valid json at all}
```"#;
        let stripped = strip_think_tags(raw);
        let (clean, calls) = parse_prompt_json_tool_calls(&stripped);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "list_dir");
        assert_eq!(calls[0].arguments["path"], ".");
        assert_eq!(calls[1].name, "code_find_symbol");
        assert_eq!(calls[1].arguments["query"], "Store");
        assert!(clean.contains("先看看目录结构"));
        assert!(!clean.contains("list_dir"));
    }

    #[test]
    fn prompt_json_supports_array_and_stringified_args() {
        let raw = r#"```tool_call
[{"name":"read_file","arguments":"{\"path\":\"README.md\",\"start_line\":1}"}]
```"#;
        let (_, calls) = parse_prompt_json_tool_calls(raw);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].arguments["path"], "README.md");
        assert_eq!(calls[0].arguments["start_line"], 1);
    }
}
