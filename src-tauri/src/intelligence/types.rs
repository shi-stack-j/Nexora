use serde::{Deserialize, Serialize};
use std::fmt;

pub const DEFAULT_FREELLMAPI_BASE_URL: &str = "http://localhost:3001/v1";
pub const DEFAULT_FREELLMAPI_MODEL: &str = "auto";
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";
pub const DEFAULT_OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const DEFAULT_OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";
pub const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const DEFAULT_ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com";
pub const DEFAULT_ANTHROPIC_VERSION: &str = "2023-06-01";
pub const DEFAULT_DEEPSEEK_BASE_URL: &str = "https://api.deepseek.com";
pub const DEFAULT_MISTRAL_BASE_URL: &str = "https://api.mistral.ai/v1";
pub const DEFAULT_XAI_BASE_URL: &str = "https://api.x.ai/v1";
pub const DEFAULT_TOGETHER_BASE_URL: &str = "https://api.together.xyz/v1";
pub const DEFAULT_CEREBRAS_BASE_URL: &str = "https://api.cerebras.ai/v1";
pub const DEFAULT_FIREWORKS_BASE_URL: &str = "https://api.fireworks.ai/inference/v1";
pub const DEFAULT_PERPLEXITY_BASE_URL: &str = "https://api.perplexity.ai";
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const MAX_TIMEOUT_SECS: u64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    #[serde(rename = "freellmapi")]
    FreeLlmApi,
    #[serde(rename = "openai")]
    OpenAi,
    #[serde(rename = "groq")]
    Groq,
    #[serde(rename = "openrouter")]
    OpenRouter,
    #[serde(rename = "ollama")]
    Ollama,
    #[serde(rename = "gemini")]
    Gemini,
    #[serde(rename = "anthropic")]
    Anthropic,
    #[serde(rename = "deepseek")]
    DeepSeek,
    #[serde(rename = "mistral")]
    Mistral,
    #[serde(rename = "xai")]
    XAi,
    #[serde(rename = "together")]
    Together,
    #[serde(rename = "cerebras")]
    Cerebras,
    #[serde(rename = "fireworks")]
    Fireworks,
    #[serde(rename = "perplexity")]
    Perplexity,
    #[serde(rename = "custom")]
    OpenAiCompatible,
}

impl ProviderId {
    pub const ALL: [ProviderId; 15] = [
        ProviderId::FreeLlmApi,
        ProviderId::OpenAi,
        ProviderId::Groq,
        ProviderId::OpenRouter,
        ProviderId::Ollama,
        ProviderId::Gemini,
        ProviderId::Anthropic,
        ProviderId::DeepSeek,
        ProviderId::Mistral,
        ProviderId::XAi,
        ProviderId::Together,
        ProviderId::Cerebras,
        ProviderId::Fireworks,
        ProviderId::Perplexity,
        ProviderId::OpenAiCompatible,
    ];

    pub fn display_name(&self) -> &'static str {
        match self {
            ProviderId::FreeLlmApi => "FreeLLMAPI",
            ProviderId::OpenAi => "OpenAI",
            ProviderId::Groq => "Groq",
            ProviderId::OpenRouter => "OpenRouter",
            ProviderId::Ollama => "Ollama",
            ProviderId::Gemini => "Google Gemini",
            ProviderId::Anthropic => "Anthropic Claude",
            ProviderId::DeepSeek => "DeepSeek",
            ProviderId::Mistral => "Mistral AI",
            ProviderId::XAi => "xAI (Grok)",
            ProviderId::Together => "Together AI",
            ProviderId::Cerebras => "Cerebras",
            ProviderId::Fireworks => "Fireworks AI",
            ProviderId::Perplexity => "Perplexity AI",
            ProviderId::OpenAiCompatible => "OpenAI-compatible",
        }
    }

    pub fn requires_api_key(&self) -> bool {
        !matches!(self, ProviderId::Ollama)
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderId::FreeLlmApi => write!(f, "freellmapi"),
            ProviderId::OpenAi => write!(f, "openai"),
            ProviderId::Groq => write!(f, "groq"),
            ProviderId::OpenRouter => write!(f, "openrouter"),
            ProviderId::Ollama => write!(f, "ollama"),
            ProviderId::Gemini => write!(f, "gemini"),
            ProviderId::Anthropic => write!(f, "anthropic"),
            ProviderId::DeepSeek => write!(f, "deepseek"),
            ProviderId::Mistral => write!(f, "mistral"),
            ProviderId::XAi => write!(f, "xai"),
            ProviderId::Together => write!(f, "together"),
            ProviderId::Cerebras => write!(f, "cerebras"),
            ProviderId::Fireworks => write!(f, "fireworks"),
            ProviderId::Perplexity => write!(f, "perplexity"),
            ProviderId::OpenAiCompatible => write!(f, "custom"),
        }
    }
}

/// Verified provider-level capability summary (individual model capabilities
/// vary, so non-universal capabilities are explicitly marked model-dependent).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub model_discovery: bool,
    /// One of: "supported", "model_dependent", "unsupported"
    #[serde(default)]
    pub vision: String,
    /// One of: "supported", "model_dependent", "unsupported"
    #[serde(default)]
    pub tool_calling: String,
    /// One of: "supported", "model_dependent", "unsupported"
    #[serde(default)]
    pub structured_output: String,
    #[serde(default)]
    pub citations_web_search: bool,
    #[serde(default)]
    pub context_window: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub id: ProviderId,
    pub name: String,
    pub implemented: bool,
    pub default_base_url: String,
    pub default_model: String,
    pub requires_api_key: bool,
    pub supports_streaming: bool,
    #[serde(default)]
    pub capabilities: ProviderCapabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub provider: ProviderId,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

// Redact API keys in Debug output so credentials cannot leak into logs.
impl fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

impl ProviderConfig {
    pub fn effective_timeout_secs(&self) -> u64 {
        self.timeout_secs
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
            .clamp(1, MAX_TIMEOUT_SECS)
    }

    pub fn normalized_base_url(&self) -> Result<String, ProviderError> {
        let trimmed = self.base_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "API base URL must not be empty.".to_string(),
            ));
        }
        if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
            return Err(ProviderError::InvalidConfig(
                "API base URL must start with http:// or https://.".to_string(),
            ));
        }
        if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(ProviderError::InvalidConfig(
                "API base URL must not contain whitespace or control characters.".to_string(),
            ));
        }
        if self.provider == ProviderId::FreeLlmApi && !trimmed.ends_with("/v1") {
            Ok(format!("{}/v1", trimmed))
        } else if self.provider == ProviderId::Ollama {
            let cleaned = trimmed
                .strip_suffix("/v1")
                .or_else(|| trimmed.strip_suffix("/api"))
                .unwrap_or(trimmed);
            Ok(cleaned.trim_end_matches('/').to_string())
        } else if self.provider == ProviderId::Anthropic {
            let cleaned = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
            Ok(cleaned.trim_end_matches('/').to_string())
        } else {
            Ok(trimmed.to_string())
        }
    }

    pub fn normalized_model(&self, override_model: Option<&str>) -> Result<String, ProviderError> {
        let candidate = override_model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.model.trim());
        if candidate.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "Model name must not be empty.".to_string(),
            ));
        }
        Ok(candidate.to_string())
    }

    pub fn validate(&self, require_api_key: bool) -> Result<(), ProviderError> {
        let _ = self.normalized_base_url()?;
        let _ = self.normalized_model(None)?;

        if require_api_key {
            let key = self.api_key.as_deref().map(str::trim).unwrap_or("");
            if key.is_empty() {
                return Err(ProviderError::InvalidConfig(
                    "API key is required for this provider.".to_string(),
                ));
            }
            if key.chars().any(|c| c.is_control()) {
                return Err(ProviderError::InvalidConfig(
                    "API key contains invalid control characters.".to_string(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionRequest {
    #[serde(default)]
    pub request_id: Option<String>,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub model_override: Option<String>,
    #[serde(default)]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub use_profile_context: Option<bool>,
    #[serde(default)]
    pub context_mode: Option<String>,
    #[serde(default)]
    pub requires_vision: Option<bool>,
    #[serde(default)]
    pub requires_tools: Option<bool>,
    #[serde(default)]
    pub requires_structured_output: Option<bool>,
    #[serde(default)]
    pub requires_web_search: Option<bool>,
}

impl CompletionRequest {
    pub fn build_messages(&self) -> Result<Vec<ChatMessage>, ProviderError> {
        let mut out = Vec::new();
        if let Some(sys) = self.system_prompt.as_deref() {
            let trimmed = sys.trim();
            if !trimmed.is_empty() {
                out.push(ChatMessage {
                    role: ChatRole::System,
                    content: trimmed.to_string(),
                });
            }
        }
        for msg in &self.messages {
            out.push(msg.clone());
        }
        if out.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "Completion request must include at least one message.".to_string(),
            ));
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionResponse {
    pub request_id: String,
    pub provider: ProviderId,
    pub model: String,
    pub content: String,
    pub routed_via: Option<String>,
    pub finish_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub provider: ProviderId,
    pub base_url: String,
    pub latency_ms: u64,
    pub available_models: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamEventPayload {
    pub request_id: String,
    pub provider: ProviderId,
    pub model: String,
    pub delta: String,
    pub routed_via: Option<String>,
    /// One of: "started", "delta", "completed", "cancelled", "error"
    pub status: String,
    pub error: Option<String>,
    pub finish_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    InvalidConfig(String),
    Unauthorized(String),
    HttpStatus { status: u16, message: String },
    Timeout(String),
    Network(String),
    MalformedResponse(String),
    Cancelled,
    UnsupportedProvider(ProviderId),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::InvalidConfig(msg) => write!(f, "Invalid configuration: {}", msg),
            ProviderError::Unauthorized(msg) => write!(f, "Authentication failed: {}", msg),
            ProviderError::HttpStatus { status, message } => {
                write!(f, "Provider returned HTTP {}: {}", status, message)
            }
            ProviderError::Timeout(msg) => write!(f, "Request timed out: {}", msg),
            ProviderError::Network(msg) => write!(f, "Network error: {}", msg),
            ProviderError::MalformedResponse(msg) => {
                write!(f, "Malformed provider response: {}", msg)
            }
            ProviderError::Cancelled => write!(f, "Request cancelled."),
            ProviderError::UnsupportedProvider(id) => {
                write!(f, "Provider '{}' is not implemented yet.", id)
            }
        }
    }
}

impl ProviderError {
    /// Classifies this error into a granular normalized `ErrorCategory`.
    pub fn category(&self) -> super::resilience::ErrorCategory {
        use super::resilience::{ErrorCategory, classify_http_error};
        match self {
            ProviderError::InvalidConfig(msg) => {
                let lower = msg.to_lowercase();
                if lower.contains("api key") {
                    ErrorCategory::InvalidApiKey
                } else {
                    ErrorCategory::InvalidRequest
                }
            }
            ProviderError::Unauthorized(msg) => {
                let lower = msg.to_lowercase();
                if lower.contains("quota") || lower.contains("billing") || lower.contains("credit")
                {
                    ErrorCategory::InsufficientQuota
                } else if lower.contains("invalid")
                    || lower.contains("incorrect")
                    || lower.contains("not valid")
                {
                    ErrorCategory::InvalidApiKey
                } else {
                    ErrorCategory::AuthenticationFailure
                }
            }
            ProviderError::HttpStatus { status, message } => {
                let code = reqwest::StatusCode::from_u16(*status)
                    .unwrap_or(reqwest::StatusCode::INTERNAL_SERVER_ERROR);
                classify_http_error(code, message)
            }
            ProviderError::Timeout(msg) => {
                let lower = msg.to_lowercase();
                if lower.contains("connect") || lower.contains("opening") {
                    ErrorCategory::ConnectionTimeout
                } else {
                    ErrorCategory::RequestTimeout
                }
            }
            ProviderError::Network(_) => ErrorCategory::NetworkFailure,
            ProviderError::MalformedResponse(msg) => {
                let lower = msg.to_lowercase();
                if lower.contains("stream") || lower.contains("sse") {
                    ErrorCategory::StreamingFailure
                } else {
                    ErrorCategory::UnknownProviderError
                }
            }
            ProviderError::Cancelled => ErrorCategory::UserCancellation,
            ProviderError::UnsupportedProvider(_) => ErrorCategory::InvalidRequest,
        }
    }
}

impl std::error::Error for ProviderError {}
