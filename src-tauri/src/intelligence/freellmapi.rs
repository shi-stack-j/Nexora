use super::openai_compat::OpenAiCompatibleProvider;
use super::provider::{BoxFuture, CancelToken, LlmProvider, StreamCallback};
use super::types::{
    CompletionRequest, CompletionResponse, ConnectionTestResult, ProviderConfig, ProviderError,
    ProviderId,
};

#[cfg(test)]
pub(crate) use super::openai_compat::{SseLineResult, parse_sse_line, redact_secret};
#[cfg(test)]
use super::openai_compat::{build_auth_headers_for, parse_completion_response_for};
#[cfg(test)]
use reqwest::header::HeaderMap;

/// FreeLLMAPI client delegating to the reusable `OpenAiCompatibleProvider` adapter.
pub struct FreeLlmApiProvider {
    inner: OpenAiCompatibleProvider,
}

impl Default for FreeLlmApiProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl FreeLlmApiProvider {
    pub fn new() -> Self {
        Self {
            inner: OpenAiCompatibleProvider::freellmapi(),
        }
    }

    #[cfg(test)]
    pub(crate) fn build_chat_body(
        config: &ProviderConfig,
        request: &CompletionRequest,
        stream: bool,
    ) -> Result<super::openai_compat::ChatCompletionsRequestBody, ProviderError> {
        OpenAiCompatibleProvider::build_chat_body(config, request, stream)
    }
}

#[cfg(test)]
pub(crate) fn build_auth_headers(
    api_key: Option<&str>,
    is_json_body: bool,
) -> Result<HeaderMap, ProviderError> {
    build_auth_headers_for("FreeLLMAPI", api_key, is_json_body, true)
}

#[cfg(test)]
pub(crate) fn parse_completion_response(
    request_id: &str,
    fallback_model: &str,
    routed_via: Option<String>,
    body: &str,
) -> Result<CompletionResponse, ProviderError> {
    parse_completion_response_for(
        ProviderId::FreeLlmApi,
        request_id,
        fallback_model,
        routed_via,
        body,
    )
}

impl LlmProvider for FreeLlmApiProvider {
    fn id(&self) -> ProviderId {
        ProviderId::FreeLlmApi
    }

    fn display_name(&self) -> &'static str {
        "FreeLLMAPI"
    }

    fn test_connection<'a>(
        &'a self,
        config: &'a ProviderConfig,
        cancel: CancelToken,
    ) -> BoxFuture<'a, Result<ConnectionTestResult, ProviderError>> {
        self.inner.test_connection(config, cancel)
    }

    fn complete<'a>(
        &'a self,
        config: &'a ProviderConfig,
        request: &'a CompletionRequest,
        cancel: CancelToken,
    ) -> BoxFuture<'a, Result<CompletionResponse, ProviderError>> {
        self.inner.complete(config, request, cancel)
    }

    fn stream_complete<'a>(
        &'a self,
        config: &'a ProviderConfig,
        request: &'a CompletionRequest,
        cancel: CancelToken,
        on_event: StreamCallback,
    ) -> BoxFuture<'a, Result<CompletionResponse, ProviderError>> {
        self.inner
            .stream_complete(config, request, cancel, on_event)
    }
}
