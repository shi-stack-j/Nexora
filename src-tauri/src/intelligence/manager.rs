use super::anthropic::AnthropicProvider;
use super::freellmapi::FreeLlmApiProvider;
use super::gemini::GeminiProvider;
use super::ollama::OllamaProvider;
use super::openai_compat::OpenAiCompatibleProvider;
use super::perplexity::PerplexityProvider;
use super::provider::{CancelHandle, CancelToken, LlmProvider, cancellation_pair};
use super::resilience::ProviderHealthMonitor;
use super::types::{
    DEFAULT_ANTHROPIC_BASE_URL, DEFAULT_CEREBRAS_BASE_URL, DEFAULT_DEEPSEEK_BASE_URL,
    DEFAULT_FIREWORKS_BASE_URL, DEFAULT_FREELLMAPI_BASE_URL, DEFAULT_FREELLMAPI_MODEL,
    DEFAULT_GEMINI_BASE_URL, DEFAULT_GROQ_BASE_URL, DEFAULT_MISTRAL_BASE_URL,
    DEFAULT_OLLAMA_BASE_URL, DEFAULT_OPENAI_BASE_URL, DEFAULT_OPENROUTER_BASE_URL,
    DEFAULT_PERPLEXITY_BASE_URL, DEFAULT_TOGETHER_BASE_URL, DEFAULT_XAI_BASE_URL,
    ProviderCapabilities, ProviderError, ProviderId, ProviderInfo,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub struct RequestGuard {
    active: Arc<Mutex<HashMap<String, CancelHandle>>>,
    request_id: String,
}

impl Drop for RequestGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.active.lock() {
            map.remove(&self.request_id);
        }
    }
}

pub struct IntelligenceState {
    active_requests: Arc<Mutex<HashMap<String, CancelHandle>>>,
    request_counter: AtomicU64,
    health: ProviderHealthMonitor,
    freellmapi: Arc<dyn LlmProvider>,
    openai: Arc<dyn LlmProvider>,
    groq: Arc<dyn LlmProvider>,
    openrouter: Arc<dyn LlmProvider>,
    ollama: Arc<dyn LlmProvider>,
    gemini: Arc<dyn LlmProvider>,
    anthropic: Arc<dyn LlmProvider>,
    deepseek: Arc<dyn LlmProvider>,
    mistral: Arc<dyn LlmProvider>,
    xai: Arc<dyn LlmProvider>,
    together: Arc<dyn LlmProvider>,
    cerebras: Arc<dyn LlmProvider>,
    fireworks: Arc<dyn LlmProvider>,
    perplexity: Arc<dyn LlmProvider>,
}

impl Default for IntelligenceState {
    fn default() -> Self {
        Self::new()
    }
}

fn caps(
    streaming: bool,
    model_discovery: bool,
    vision: &str,
    tool_calling: &str,
    structured_output: &str,
    citations_web_search: bool,
    context_window: &str,
) -> ProviderCapabilities {
    ProviderCapabilities {
        streaming,
        model_discovery,
        vision: vision.to_string(),
        tool_calling: tool_calling.to_string(),
        structured_output: structured_output.to_string(),
        citations_web_search,
        context_window: context_window.to_string(),
    }
}

impl IntelligenceState {
    pub fn new() -> Self {
        Self {
            active_requests: Arc::new(Mutex::new(HashMap::new())),
            request_counter: AtomicU64::new(0),
            health: ProviderHealthMonitor::new(),
            freellmapi: Arc::new(FreeLlmApiProvider::new()),
            openai: Arc::new(OpenAiCompatibleProvider::openai()),
            groq: Arc::new(OpenAiCompatibleProvider::groq()),
            openrouter: Arc::new(OpenAiCompatibleProvider::openrouter()),
            ollama: Arc::new(OllamaProvider::new()),
            gemini: Arc::new(GeminiProvider::new()),
            anthropic: Arc::new(AnthropicProvider::new()),
            deepseek: Arc::new(OpenAiCompatibleProvider::deepseek()),
            mistral: Arc::new(OpenAiCompatibleProvider::mistral()),
            xai: Arc::new(OpenAiCompatibleProvider::xai()),
            together: Arc::new(OpenAiCompatibleProvider::together()),
            cerebras: Arc::new(OpenAiCompatibleProvider::cerebras()),
            fireworks: Arc::new(OpenAiCompatibleProvider::fireworks()),
            perplexity: Arc::new(PerplexityProvider::new()),
        }
    }

    pub fn supported_providers() -> Vec<ProviderInfo> {
        vec![
            ProviderInfo {
                id: ProviderId::FreeLlmApi,
                name: "FreeLLMAPI".to_string(),
                implemented: true,
                default_base_url: DEFAULT_FREELLMAPI_BASE_URL.to_string(),
                default_model: DEFAULT_FREELLMAPI_MODEL.to_string(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Depends on routed model",
                ),
            },
            ProviderInfo {
                id: ProviderId::OpenAi,
                name: "OpenAI".to_string(),
                implemented: true,
                default_base_url: DEFAULT_OPENAI_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by selected model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Groq,
                name: "Groq".to_string(),
                implemented: true,
                default_base_url: DEFAULT_GROQ_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by selected model",
                ),
            },
            ProviderInfo {
                id: ProviderId::OpenRouter,
                name: "OpenRouter".to_string(),
                implemented: true,
                default_base_url: DEFAULT_OPENROUTER_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by routed model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Ollama,
                name: "Ollama".to_string(),
                implemented: true,
                default_base_url: DEFAULT_OLLAMA_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: false,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by local model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Gemini,
                name: "Google Gemini".to_string(),
                implemented: true,
                default_base_url: DEFAULT_GEMINI_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by Gemini model (up to 1M+)",
                ),
            },
            ProviderInfo {
                id: ProviderId::Anthropic,
                name: "Anthropic Claude".to_string(),
                implemented: true,
                default_base_url: DEFAULT_ANTHROPIC_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by Claude model (typically 200K+)",
                ),
            },
            ProviderInfo {
                id: ProviderId::DeepSeek,
                name: "DeepSeek".to_string(),
                implemented: true,
                default_base_url: DEFAULT_DEEPSEEK_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "unsupported",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by DeepSeek model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Mistral,
                name: "Mistral AI".to_string(),
                implemented: true,
                default_base_url: DEFAULT_MISTRAL_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by Mistral model",
                ),
            },
            ProviderInfo {
                id: ProviderId::XAi,
                name: "xAI (Grok)".to_string(),
                implemented: true,
                default_base_url: DEFAULT_XAI_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by Grok model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Together,
                name: "Together AI".to_string(),
                implemented: true,
                default_base_url: DEFAULT_TOGETHER_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by hosted model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Cerebras,
                name: "Cerebras".to_string(),
                implemented: true,
                default_base_url: DEFAULT_CEREBRAS_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "unsupported",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by Cerebras model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Fireworks,
                name: "Fireworks AI".to_string(),
                implemented: true,
                default_base_url: DEFAULT_FIREWORKS_BASE_URL.to_string(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Varies by Fireworks model",
                ),
            },
            ProviderInfo {
                id: ProviderId::Perplexity,
                name: "Perplexity AI".to_string(),
                implemented: true,
                default_base_url: DEFAULT_PERPLEXITY_BASE_URL.to_string(),
                default_model: "sonar".to_string(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    false,
                    "unsupported",
                    "unsupported",
                    "model_dependent",
                    true,
                    "128K–200K tokens (Sonar catalog)",
                ),
            },
            ProviderInfo {
                id: ProviderId::OpenAiCompatible,
                name: "OpenAI-compatible".to_string(),
                implemented: false,
                default_base_url: String::new(),
                default_model: String::new(),
                requires_api_key: true,
                supports_streaming: true,
                capabilities: caps(
                    true,
                    true,
                    "model_dependent",
                    "model_dependent",
                    "model_dependent",
                    false,
                    "Depends on endpoint",
                ),
            },
        ]
    }

    pub fn provider_for(&self, id: ProviderId) -> Result<Arc<dyn LlmProvider>, ProviderError> {
        match id {
            ProviderId::FreeLlmApi => Ok(Arc::clone(&self.freellmapi)),
            ProviderId::OpenAi => Ok(Arc::clone(&self.openai)),
            ProviderId::Groq => Ok(Arc::clone(&self.groq)),
            ProviderId::OpenRouter => Ok(Arc::clone(&self.openrouter)),
            ProviderId::Ollama => Ok(Arc::clone(&self.ollama)),
            ProviderId::Gemini => Ok(Arc::clone(&self.gemini)),
            ProviderId::Anthropic => Ok(Arc::clone(&self.anthropic)),
            ProviderId::DeepSeek => Ok(Arc::clone(&self.deepseek)),
            ProviderId::Mistral => Ok(Arc::clone(&self.mistral)),
            ProviderId::XAi => Ok(Arc::clone(&self.xai)),
            ProviderId::Together => Ok(Arc::clone(&self.together)),
            ProviderId::Cerebras => Ok(Arc::clone(&self.cerebras)),
            ProviderId::Fireworks => Ok(Arc::clone(&self.fireworks)),
            ProviderId::Perplexity => Ok(Arc::clone(&self.perplexity)),
            other => Err(ProviderError::UnsupportedProvider(other)),
        }
    }

    pub fn next_request_id(&self) -> String {
        format!(
            "llm-{}",
            self.request_counter.fetch_add(1, Ordering::SeqCst)
        )
    }

    pub fn register_request(
        &self,
        requested_id: Option<&str>,
    ) -> Result<(String, CancelToken, RequestGuard), ProviderError> {
        let request_id = requested_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.next_request_id());

        let (handle, token) = cancellation_pair();
        let mut map = self
            .active_requests
            .lock()
            .map_err(|_| ProviderError::Network("Request tracker lock poisoned.".to_string()))?;

        if map.contains_key(&request_id) {
            return Err(ProviderError::InvalidConfig(format!(
                "Request ID '{}' is already active.",
                request_id
            )));
        }

        map.insert(request_id.clone(), handle);
        let guard = RequestGuard {
            active: Arc::clone(&self.active_requests),
            request_id: request_id.clone(),
        };
        Ok((request_id, token, guard))
    }

    pub fn cancel_request(&self, request_id: &str) -> Result<bool, ProviderError> {
        let map = self
            .active_requests
            .lock()
            .map_err(|_| ProviderError::Network("Request tracker lock poisoned.".to_string()))?;
        if let Some(handle) = map.get(request_id) {
            handle.cancel();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn cancel_all_requests(&self) {
        if let Ok(map) = self.active_requests.lock() {
            for handle in map.values() {
                handle.cancel();
            }
        }
    }

    pub fn active_request_count(&self) -> usize {
        self.active_requests.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn health(&self) -> &ProviderHealthMonitor {
        &self.health
    }

    pub fn provider_info(id: ProviderId) -> Option<ProviderInfo> {
        Self::supported_providers().into_iter().find(|p| p.id == id)
    }
}
