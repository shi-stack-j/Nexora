use super::provider::{BoxFuture, CancelToken, LlmProvider, StreamCallback};
use super::types::{
    ChatMessage, CompletionRequest, CompletionResponse, ConnectionTestResult, ProviderConfig,
    ProviderError, ProviderId, StreamEventPayload,
};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Reusable OpenAI-compatible HTTP + SSE provider adapter shared by
/// FreeLLMAPI, OpenAI, Groq, OpenRouter, DeepSeek, Mistral AI, xAI (Grok),
/// Together AI, Cerebras, and Fireworks AI.
/// Never sends personal attribution headers (e.g., OpenRouter Referer/X-Title).
pub struct OpenAiCompatibleProvider {
    provider_id: ProviderId,
    display_name: &'static str,
    requires_api_key: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct ChatCompletionsRequestBody {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ModelsListResponse {
    data: Vec<ModelEntry>,
}

#[derive(Debug, Deserialize)]
struct ModelEntry {
    id: String,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponseBody {
    #[serde(default)]
    model: Option<String>,
    choices: Vec<ChatCompletionChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionChoice {
    message: ChatCompletionMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StreamChunkBody {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    choices: Vec<StreamChunkChoice>,
}

#[derive(Debug, Deserialize)]
struct StreamChunkChoice {
    #[serde(default)]
    delta: StreamChunkDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct StreamChunkDelta {
    #[serde(default)]
    content: Option<String>,
}

pub(crate) fn redact_secret(text: &str, secret: Option<&str>) -> String {
    super::resilience::sanitize_error_text(text, secret)
}

pub(crate) fn build_auth_headers_for(
    provider_name: &str,
    api_key: Option<&str>,
    is_json_body: bool,
    required: bool,
) -> Result<HeaderMap, ProviderError> {
    let mut headers = HeaderMap::new();
    if let Some(key) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", key)).map_err(|_| {
            ProviderError::InvalidConfig(
                "API key contains invalid HTTP header characters.".to_string(),
            )
        })?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
    } else if required {
        return Err(ProviderError::InvalidConfig(format!(
            "API key is required for {}.",
            provider_name
        )));
    }
    if is_json_body {
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    }
    Ok(headers)
}

pub(crate) fn build_client(_timeout: Duration) -> Result<Client, ProviderError> {
    // Reuse the process-wide pooled HTTP client across all 14 providers;
    // per-request timeouts are enforced via `tokio::time::timeout`.
    super::resilience::shared_http_client().cloned()
}

fn extract_routed_via(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-routed-via")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_retry_after(headers: &HeaderMap) -> Option<String> {
    headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn extract_error_message(body: &str, api_key: Option<&str>) -> String {
    let raw = if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        val.get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(|m| {
                m.as_str()
                    .map(str::to_string)
                    .or_else(|| Some(m.to_string()))
            })
            .or_else(|| {
                val.get("message")
                    .and_then(|m| m.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| body.trim().to_string())
    } else {
        body.trim().to_string()
    };

    let truncated: String = raw.chars().take(320).collect();
    if truncated.is_empty() {
        "Empty error response from provider.".to_string()
    } else {
        redact_secret(&truncated, api_key)
    }
}

pub(crate) fn map_http_error(
    provider_name: &str,
    status: StatusCode,
    headers: &HeaderMap,
    body: &str,
    api_key: Option<&str>,
) -> ProviderError {
    let message = extract_error_message(body, api_key);
    let category = super::resilience::classify_http_error(status, &message);
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        ProviderError::Unauthorized(format!(
            "HTTP {}: {} (verify your {} API key).",
            status.as_u16(),
            message,
            provider_name
        ))
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        let retry_hint = extract_retry_after(headers)
            .map(|r| format!(" Retry after {}s.", r))
            .unwrap_or_default();
        ProviderError::HttpStatus {
            status: status.as_u16(),
            message: format!(
                "{} {}: {}.{}",
                provider_name,
                category.as_label().to_lowercase(),
                message,
                retry_hint
            ),
        }
    } else {
        ProviderError::HttpStatus {
            status: status.as_u16(),
            message,
        }
    }
}

pub(crate) fn parse_completion_response_for(
    provider: ProviderId,
    request_id: &str,
    fallback_model: &str,
    routed_via: Option<String>,
    body: &str,
) -> Result<CompletionResponse, ProviderError> {
    let parsed: ChatCompletionResponseBody = serde_json::from_str(body).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid chat completion JSON: {}", e))
    })?;
    let first = parsed.choices.into_iter().next().ok_or_else(|| {
        ProviderError::MalformedResponse("Response contained no choices.".to_string())
    })?;
    let content = first.message.content.unwrap_or_default();
    Ok(CompletionResponse {
        request_id: request_id.to_string(),
        provider,
        model: parsed
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| fallback_model.to_string()),
        content,
        routed_via,
        finish_reason: first.finish_reason,
        citations: None,
    })
}

/// Parses OpenAI-style `{ "data": [{ "id": "..." }] }` as well as bare
/// arrays `[{ "id": "..." }]` (used by Together AI's `/v1/models` endpoint).
pub(crate) fn parse_models_list(body: &str) -> Result<Vec<String>, ProviderError> {
    if let Ok(list) = serde_json::from_str::<ModelsListResponse>(body) {
        let mut ids: Vec<String> = list
            .data
            .into_iter()
            .map(|m| m.id)
            .filter(|id| !id.trim().is_empty())
            .collect();
        ids.sort();
        ids.dedup();
        return Ok(ids);
    }
    if let Ok(arr) = serde_json::from_str::<Vec<ModelEntry>>(body) {
        let mut ids: Vec<String> = arr
            .into_iter()
            .map(|m| m.id)
            .filter(|id| !id.trim().is_empty())
            .collect();
        ids.sort();
        ids.dedup();
        return Ok(ids);
    }
    Err(ProviderError::MalformedResponse(
        "Invalid /models JSON response.".to_string(),
    ))
}

pub(crate) enum SseLineResult {
    Ignore,
    Done,
    Delta {
        model: Option<String>,
        content: Option<String>,
        finish_reason: Option<String>,
    },
}

pub(crate) fn parse_sse_line(line: &str) -> Result<SseLineResult, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return Ok(SseLineResult::Ignore);
    }
    let Some(data) = trimmed.strip_prefix("data:") else {
        return Ok(SseLineResult::Ignore);
    };
    let payload = data.trim();
    if payload.is_empty() {
        return Ok(SseLineResult::Ignore);
    }
    if payload == "[DONE]" {
        return Ok(SseLineResult::Done);
    }

    let chunk: StreamChunkBody = serde_json::from_str(payload)
        .map_err(|e| ProviderError::MalformedResponse(format!("Invalid SSE JSON chunk: {}", e)))?;
    let choice = chunk.choices.into_iter().next();
    let (content, finish_reason) = match choice {
        Some(c) => (c.delta.content, c.finish_reason),
        None => (None, None),
    };

    Ok(SseLineResult::Delta {
        model: chunk.model,
        content,
        finish_reason,
    })
}

pub(crate) fn map_reqwest_err(err: reqwest::Error, api_key: Option<&str>) -> ProviderError {
    let cleaned = redact_secret(&err.to_string(), api_key);
    if err.is_timeout() {
        ProviderError::Timeout(cleaned)
    } else {
        ProviderError::Network(cleaned)
    }
}

impl OpenAiCompatibleProvider {
    pub fn new(
        provider_id: ProviderId,
        display_name: &'static str,
        requires_api_key: bool,
    ) -> Self {
        Self {
            provider_id,
            display_name,
            requires_api_key,
        }
    }

    pub fn freellmapi() -> Self {
        Self::new(ProviderId::FreeLlmApi, "FreeLLMAPI", true)
    }

    pub fn openai() -> Self {
        Self::new(ProviderId::OpenAi, "OpenAI", true)
    }

    pub fn groq() -> Self {
        Self::new(ProviderId::Groq, "Groq", true)
    }

    pub fn openrouter() -> Self {
        Self::new(ProviderId::OpenRouter, "OpenRouter", true)
    }

    pub fn deepseek() -> Self {
        Self::new(ProviderId::DeepSeek, "DeepSeek", true)
    }

    pub fn mistral() -> Self {
        Self::new(ProviderId::Mistral, "Mistral AI", true)
    }

    pub fn xai() -> Self {
        Self::new(ProviderId::XAi, "xAI (Grok)", true)
    }

    pub fn together() -> Self {
        Self::new(ProviderId::Together, "Together AI", true)
    }

    pub fn cerebras() -> Self {
        Self::new(ProviderId::Cerebras, "Cerebras", true)
    }

    pub fn fireworks() -> Self {
        Self::new(ProviderId::Fireworks, "Fireworks AI", true)
    }

    fn request_id(req: &CompletionRequest) -> String {
        req.request_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("llm-request")
            .to_string()
    }

    pub(crate) fn build_chat_body(
        config: &ProviderConfig,
        request: &CompletionRequest,
        stream: bool,
    ) -> Result<ChatCompletionsRequestBody, ProviderError> {
        let model = config.normalized_model(request.model_override.as_deref())?;
        let messages = request.build_messages()?;
        Ok(ChatCompletionsRequestBody {
            model,
            messages,
            stream,
            temperature: request.temperature,
            max_tokens: request.max_tokens,
        })
    }

    async fn test_connection_impl(
        &self,
        config: &ProviderConfig,
        mut cancel: CancelToken,
    ) -> Result<ConnectionTestResult, ProviderError> {
        // Model discovery only requires a valid base URL + auth key (model may be empty during discovery).
        let base_url = config.normalized_base_url()?;
        if self.requires_api_key {
            let key = config.api_key.as_deref().map(str::trim).unwrap_or("");
            if key.is_empty() {
                return Err(ProviderError::InvalidConfig(format!(
                    "API key is required for {}.",
                    self.display_name
                )));
            }
            if key.chars().any(|c| c.is_control()) {
                return Err(ProviderError::InvalidConfig(
                    "API key contains invalid control characters.".to_string(),
                ));
            }
        }
        let url = format!("{}/models", base_url);
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let headers = build_auth_headers_for(
            self.display_name,
            config.api_key.as_deref(),
            false,
            self.requires_api_key,
        )?;
        let client = build_client(timeout)?;
        let started = Instant::now();

        let send_fut = client.get(&url).headers(headers).send();
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, send_fut) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out connecting to {} after {}s.",
                        base_url,
                        timeout.as_secs()
                    ))),
                }
            }
        };

        let status = response.status();
        let resp_headers = response.headers().clone();
        let body = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, response.text()) => {
                match res {
                    Ok(Ok(t)) => t,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading models response.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                self.display_name,
                status,
                &resp_headers,
                &body,
                config.api_key.as_deref(),
            ));
        }

        let available_models = parse_models_list(&body)?;

        let latency_ms = started.elapsed().as_millis() as u64;
        let message = format!(
            "Connected to {} ({} model{} listed, {} ms).",
            self.display_name,
            available_models.len(),
            if available_models.len() == 1 { "" } else { "s" },
            latency_ms
        );

        Ok(ConnectionTestResult {
            ok: true,
            provider: self.provider_id,
            base_url,
            latency_ms,
            available_models,
            message,
        })
    }

    async fn complete_impl(
        &self,
        config: &ProviderConfig,
        request: &CompletionRequest,
        mut cancel: CancelToken,
    ) -> Result<CompletionResponse, ProviderError> {
        config.validate(self.requires_api_key)?;
        let base_url = config.normalized_base_url()?;
        let url = format!("{}/chat/completions", base_url);
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let headers = build_auth_headers_for(
            self.display_name,
            config.api_key.as_deref(),
            true,
            self.requires_api_key,
        )?;
        let body = Self::build_chat_body(config, request, false)?;
        let request_id = Self::request_id(request);
        let client = build_client(timeout)?;

        let send_fut = client.post(&url).headers(headers).json(&body).send();
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, send_fut) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out waiting for completion response after {}s.",
                        timeout.as_secs()
                    ))),
                }
            }
        };

        let status = response.status();
        let resp_headers = response.headers().clone();
        let routed_via = extract_routed_via(&resp_headers);
        let text = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, response.text()) => {
                match res {
                    Ok(Ok(t)) => t,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading completion body.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                self.display_name,
                status,
                &resp_headers,
                &text,
                config.api_key.as_deref(),
            ));
        }

        parse_completion_response_for(
            self.provider_id,
            &request_id,
            &body.model,
            routed_via,
            &text,
        )
    }

    async fn stream_complete_impl(
        &self,
        config: &ProviderConfig,
        request: &CompletionRequest,
        mut cancel: CancelToken,
        on_event: StreamCallback,
    ) -> Result<CompletionResponse, ProviderError> {
        let request_id = Self::request_id(request);
        let model_hint = config
            .normalized_model(request.model_override.as_deref())
            .unwrap_or_else(|_| config.model.clone());

        let emit_err = |err: ProviderError| -> ProviderError {
            let status = if matches!(err, ProviderError::Cancelled) {
                "cancelled"
            } else {
                "error"
            };
            on_event(StreamEventPayload {
                request_id: request_id.clone(),
                provider: self.provider_id,
                model: model_hint.clone(),
                delta: String::new(),
                routed_via: None,
                status: status.to_string(),
                error: Some(err.to_string()),
                finish_reason: None,
                citations: None,
            });
            err
        };

        if let Err(e) = config.validate(self.requires_api_key) {
            return Err(emit_err(e));
        }
        let base_url = match config.normalized_base_url() {
            Ok(u) => u,
            Err(e) => return Err(emit_err(e)),
        };
        let url = format!("{}/chat/completions", base_url);
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let mut headers = match build_auth_headers_for(
            self.display_name,
            config.api_key.as_deref(),
            true,
            self.requires_api_key,
        ) {
            Ok(h) => h,
            Err(e) => return Err(emit_err(e)),
        };
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );

        let body = match Self::build_chat_body(config, request, true) {
            Ok(b) => b,
            Err(e) => return Err(emit_err(e)),
        };
        let client = match build_client(timeout) {
            Ok(c) => c,
            Err(e) => return Err(emit_err(e)),
        };

        let send_fut = client.post(&url).headers(headers).json(&body).send();
        let mut response = tokio::select! {
            _ = cancel.cancelled() => return Err(emit_err(ProviderError::Cancelled)),
            res = tokio::time::timeout(timeout, send_fut) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(emit_err(map_reqwest_err(e, config.api_key.as_deref()))),
                    Err(_) => return Err(emit_err(ProviderError::Timeout(format!(
                        "Timed out opening stream after {}s.",
                        timeout.as_secs()
                    )))),
                }
            }
        };

        let status = response.status();
        let resp_headers = response.headers().clone();
        let routed_via = extract_routed_via(&resp_headers);
        if !status.is_success() {
            let err_body = tokio::time::timeout(timeout, response.text())
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or_default();
            return Err(emit_err(map_http_error(
                self.display_name,
                status,
                &resp_headers,
                &err_body,
                config.api_key.as_deref(),
            )));
        }

        let mut active_model = body.model.clone();
        let mut full_content = String::new();
        let mut finish_reason: Option<String> = None;
        let mut raw_buf = Vec::<u8>::new();
        let mut saw_done = false;

        on_event(StreamEventPayload {
            request_id: request_id.clone(),
            provider: self.provider_id,
            model: active_model.clone(),
            delta: String::new(),
            routed_via: routed_via.clone(),
            status: "started".to_string(),
            error: None,
            finish_reason: None,
            citations: None,
        });

        loop {
            let next_chunk = tokio::select! {
                _ = cancel.cancelled() => return Err(emit_err(ProviderError::Cancelled)),
                res = tokio::time::timeout(timeout, response.chunk()) => {
                    match res {
                        Ok(Ok(chunk)) => chunk,
                        Ok(Err(e)) => return Err(emit_err(map_reqwest_err(e, config.api_key.as_deref()))),
                        Err(_) => return Err(emit_err(ProviderError::Timeout(format!(
                            "Stream stalled for {}s.",
                            timeout.as_secs()
                        )))),
                    }
                }
            };

            let Some(chunk) = next_chunk else {
                break;
            };
            raw_buf.extend_from_slice(&chunk);

            while let Some(newline_pos) = raw_buf.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = raw_buf.drain(..=newline_pos).collect();
                let line = String::from_utf8_lossy(&line_bytes);
                match parse_sse_line(&line) {
                    Ok(SseLineResult::Ignore) => {}
                    Ok(SseLineResult::Done) => {
                        saw_done = true;
                        break;
                    }
                    Ok(SseLineResult::Delta {
                        model,
                        content,
                        finish_reason: fr,
                    }) => {
                        if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
                            active_model = m;
                        }
                        if fr.is_some() {
                            finish_reason = fr;
                        }
                        if let Some(delta) = content.filter(|d| !d.is_empty()) {
                            full_content.push_str(&delta);
                            on_event(StreamEventPayload {
                                request_id: request_id.clone(),
                                provider: self.provider_id,
                                model: active_model.clone(),
                                delta,
                                routed_via: routed_via.clone(),
                                status: "delta".to_string(),
                                error: None,
                                finish_reason: None,
                                citations: None,
                            });
                        }
                    }
                    Err(e) => return Err(emit_err(e)),
                }
            }

            if saw_done {
                break;
            }
        }

        if !saw_done && !raw_buf.is_empty() {
            let line = String::from_utf8_lossy(&raw_buf);
            match parse_sse_line(&line) {
                Ok(SseLineResult::Delta {
                    model,
                    content,
                    finish_reason: fr,
                }) => {
                    if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
                        active_model = m;
                    }
                    if fr.is_some() {
                        finish_reason = fr;
                    }
                    if let Some(delta) = content.filter(|d| !d.is_empty()) {
                        full_content.push_str(&delta);
                        on_event(StreamEventPayload {
                            request_id: request_id.clone(),
                            provider: self.provider_id,
                            model: active_model.clone(),
                            delta,
                            routed_via: routed_via.clone(),
                            status: "delta".to_string(),
                            error: None,
                            finish_reason: None,
                            citations: None,
                        });
                    }
                }
                Ok(_) => {}
                Err(e) => return Err(emit_err(e)),
            }
        }

        on_event(StreamEventPayload {
            request_id: request_id.clone(),
            provider: self.provider_id,
            model: active_model.clone(),
            delta: String::new(),
            routed_via: routed_via.clone(),
            status: "completed".to_string(),
            error: None,
            finish_reason: finish_reason.clone(),
            citations: None,
        });

        Ok(CompletionResponse {
            request_id,
            provider: self.provider_id,
            model: active_model,
            content: full_content,
            routed_via,
            finish_reason,
            citations: None,
        })
    }
}

impl LlmProvider for OpenAiCompatibleProvider {
    fn id(&self) -> ProviderId {
        self.provider_id
    }

    fn display_name(&self) -> &'static str {
        self.display_name
    }

    fn test_connection<'a>(
        &'a self,
        config: &'a ProviderConfig,
        cancel: CancelToken,
    ) -> BoxFuture<'a, Result<ConnectionTestResult, ProviderError>> {
        Box::pin(self.test_connection_impl(config, cancel))
    }

    fn complete<'a>(
        &'a self,
        config: &'a ProviderConfig,
        request: &'a CompletionRequest,
        cancel: CancelToken,
    ) -> BoxFuture<'a, Result<CompletionResponse, ProviderError>> {
        Box::pin(self.complete_impl(config, request, cancel))
    }

    fn stream_complete<'a>(
        &'a self,
        config: &'a ProviderConfig,
        request: &'a CompletionRequest,
        cancel: CancelToken,
        on_event: StreamCallback,
    ) -> BoxFuture<'a, Result<CompletionResponse, ProviderError>> {
        Box::pin(self.stream_complete_impl(config, request, cancel, on_event))
    }
}
