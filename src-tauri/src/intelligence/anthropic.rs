use super::openai_compat::{
    build_client, map_http_error, map_reqwest_err, parse_models_list, redact_secret,
};
use super::provider::{BoxFuture, CancelToken, LlmProvider, StreamCallback};
use super::types::{
    ChatRole, CompletionRequest, CompletionResponse, ConnectionTestResult,
    DEFAULT_ANTHROPIC_VERSION, ProviderConfig, ProviderError, ProviderId, StreamEventPayload,
};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const DEFAULT_ANTHROPIC_MAX_TOKENS: u32 = 4096;

/// Native Anthropic Messages API provider (`POST /v1/messages`, `GET /v1/models`).
/// Uses required `x-api-key` and `anthropic-version` headers.
#[derive(Default)]
pub struct AnthropicProvider;

impl AnthropicProvider {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, Serialize)]
struct AnthropicMessage {
    role: &'static str,
    content: String,
}

#[derive(Debug, Serialize)]
struct AnthropicRequestBody {
    model: String,
    max_tokens: u32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    messages: Vec<AnthropicMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct AnthropicResponseBody {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    content: Vec<AnthropicContentBlock>,
    #[serde(default)]
    stop_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type", default)]
    block_type: String,
    #[serde(default)]
    text: Option<String>,
}

fn build_anthropic_headers(
    api_key: Option<&str>,
    is_json_body: bool,
) -> Result<HeaderMap, ProviderError> {
    let key = api_key.map(str::trim).unwrap_or("");
    if key.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "API key is required for Anthropic Claude.".to_string(),
        ));
    }
    if key.chars().any(|c| c.is_control()) {
        return Err(ProviderError::InvalidConfig(
            "API key contains invalid control characters.".to_string(),
        ));
    }
    let mut headers = HeaderMap::new();
    let mut val = HeaderValue::from_str(key).map_err(|_| {
        ProviderError::InvalidConfig("API key contains invalid HTTP header characters.".to_string())
    })?;
    val.set_sensitive(true);
    headers.insert("x-api-key", val);
    headers.insert(
        "anthropic-version",
        HeaderValue::from_static(DEFAULT_ANTHROPIC_VERSION),
    );
    if is_json_body {
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    }
    Ok(headers)
}

pub(crate) fn build_anthropic_request_body(
    config: &ProviderConfig,
    request: &CompletionRequest,
    stream: bool,
) -> Result<serde_json::Value, ProviderError> {
    let model = config.normalized_model(request.model_override.as_deref())?;
    let messages_in = request.build_messages()?;

    let mut system_parts: Vec<String> = Vec::new();
    let mut messages: Vec<AnthropicMessage> = Vec::new();

    for msg in messages_in {
        match msg.role {
            ChatRole::System => {
                let t = msg.content.trim();
                if !t.is_empty() {
                    system_parts.push(t.to_string());
                }
            }
            ChatRole::User | ChatRole::Assistant => {
                let role = match msg.role {
                    ChatRole::User => "user",
                    ChatRole::Assistant => "assistant",
                    ChatRole::System => unreachable!(),
                };
                if let Some(last) = messages.last_mut()
                    && last.role == role
                {
                    if !last.content.is_empty() && !msg.content.is_empty() {
                        last.content.push_str("\n\n");
                    }
                    last.content.push_str(&msg.content);
                } else {
                    messages.push(AnthropicMessage {
                        role,
                        content: msg.content,
                    });
                }
            }
        }
    }

    if messages.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "Anthropic request must include at least one user message.".to_string(),
        ));
    }

    let body = AnthropicRequestBody {
        model,
        max_tokens: request.max_tokens.unwrap_or(DEFAULT_ANTHROPIC_MAX_TOKENS),
        stream,
        system: if system_parts.is_empty() {
            None
        } else {
            Some(system_parts.join("\n\n"))
        },
        messages,
        temperature: request.temperature,
    };

    serde_json::to_value(body).map_err(|e| {
        ProviderError::InvalidConfig(format!("Failed to serialize Anthropic request: {}", e))
    })
}

pub(crate) fn parse_anthropic_response(
    request_id: &str,
    fallback_model: &str,
    body: &str,
) -> Result<CompletionResponse, ProviderError> {
    let parsed: AnthropicResponseBody = serde_json::from_str(body).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Anthropic response JSON: {}", e))
    })?;
    let mut content = String::new();
    for block in parsed.content {
        if block.block_type == "text"
            && let Some(text) = block.text
        {
            content.push_str(&text);
        }
    }
    Ok(CompletionResponse {
        request_id: request_id.to_string(),
        provider: ProviderId::Anthropic,
        model: parsed
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| fallback_model.to_string()),
        content,
        routed_via: None,
        finish_reason: parsed.stop_reason,
        citations: None,
    })
}

pub(crate) enum AnthropicSseEvent {
    Ignore,
    Start { model: Option<String> },
    Delta(String),
    MessageDelta { stop_reason: Option<String> },
    Stop,
}

pub(crate) fn parse_anthropic_sse_line(
    line: &str,
    api_key: Option<&str>,
) -> Result<AnthropicSseEvent, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') || trimmed.starts_with("event:") {
        return Ok(AnthropicSseEvent::Ignore);
    }
    let Some(data) = trimmed.strip_prefix("data:") else {
        return Ok(AnthropicSseEvent::Ignore);
    };
    let payload = data.trim();
    if payload.is_empty() {
        return Ok(AnthropicSseEvent::Ignore);
    }
    let val: serde_json::Value = serde_json::from_str(payload).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Anthropic SSE JSON: {}", e))
    })?;
    let kind = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match kind {
        "message_start" => {
            let model = val
                .get("message")
                .and_then(|m| m.get("model"))
                .and_then(|m| m.as_str())
                .map(str::to_string);
            Ok(AnthropicSseEvent::Start { model })
        }
        "content_block_delta" => {
            let delta = val.get("delta");
            let delta_type = delta
                .and_then(|d| d.get("type"))
                .and_then(|t| t.as_str())
                .unwrap_or("");
            if delta_type == "text_delta"
                && let Some(text) = delta.and_then(|d| d.get("text")).and_then(|t| t.as_str())
            {
                Ok(AnthropicSseEvent::Delta(text.to_string()))
            } else {
                Ok(AnthropicSseEvent::Ignore)
            }
        }
        "message_delta" => {
            let stop_reason = val
                .get("delta")
                .and_then(|d| d.get("stop_reason"))
                .and_then(|s| s.as_str())
                .map(str::to_string);
            Ok(AnthropicSseEvent::MessageDelta { stop_reason })
        }
        "message_stop" => Ok(AnthropicSseEvent::Stop),
        "error" => {
            let raw = val
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("Anthropic streaming error.");
            Err(ProviderError::HttpStatus {
                status: 500,
                message: redact_secret(raw, api_key),
            })
        }
        _ => Ok(AnthropicSseEvent::Ignore),
    }
}

fn request_id(req: &CompletionRequest) -> String {
    req.request_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("anthropic-request")
        .to_string()
}

impl AnthropicProvider {
    async fn test_connection_impl(
        &self,
        config: &ProviderConfig,
        mut cancel: CancelToken,
    ) -> Result<ConnectionTestResult, ProviderError> {
        let base_url = config.normalized_base_url()?;
        let headers = build_anthropic_headers(config.api_key.as_deref(), false)?;
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = build_client(timeout)?;
        let url = format!("{}/v1/models", base_url);
        let started = Instant::now();

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, client.get(&url).headers(headers).send()) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out connecting to Anthropic Claude after {}s.",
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
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Anthropic models response.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                "Anthropic Claude",
                status,
                &resp_headers,
                &body,
                config.api_key.as_deref(),
            ));
        }

        let available_models = parse_models_list(&body)?;
        let latency_ms = started.elapsed().as_millis() as u64;
        Ok(ConnectionTestResult {
            ok: true,
            provider: ProviderId::Anthropic,
            base_url,
            latency_ms,
            message: format!(
                "Connected to Anthropic Claude ({} model{} listed, {} ms).",
                available_models.len(),
                if available_models.len() == 1 { "" } else { "s" },
                latency_ms
            ),
            available_models,
        })
    }

    async fn complete_impl(
        &self,
        config: &ProviderConfig,
        request: &CompletionRequest,
        mut cancel: CancelToken,
    ) -> Result<CompletionResponse, ProviderError> {
        config.validate(true)?;
        let base_url = config.normalized_base_url()?;
        let model = config.normalized_model(request.model_override.as_deref())?;
        let url = format!("{}/v1/messages", base_url);
        let headers = build_anthropic_headers(config.api_key.as_deref(), true)?;
        let body = build_anthropic_request_body(config, request, false)?;
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = build_client(timeout)?;
        let req_id = request_id(request);

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, client.post(&url).headers(headers).json(&body).send()) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out waiting for Anthropic response after {}s.",
                        timeout.as_secs()
                    ))),
                }
            }
        };

        let status = response.status();
        let resp_headers = response.headers().clone();
        let text = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, response.text()) => {
                match res {
                    Ok(Ok(t)) => t,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Anthropic body.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                "Anthropic Claude",
                status,
                &resp_headers,
                &text,
                config.api_key.as_deref(),
            ));
        }

        parse_anthropic_response(&req_id, &model, &text)
    }

    async fn stream_complete_impl(
        &self,
        config: &ProviderConfig,
        request: &CompletionRequest,
        mut cancel: CancelToken,
        on_event: StreamCallback,
    ) -> Result<CompletionResponse, ProviderError> {
        let req_id = request_id(request);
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
                request_id: req_id.clone(),
                provider: ProviderId::Anthropic,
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

        if let Err(e) = config.validate(true) {
            return Err(emit_err(e));
        }
        let base_url = match config.normalized_base_url() {
            Ok(u) => u,
            Err(e) => return Err(emit_err(e)),
        };
        let url = format!("{}/v1/messages", base_url);
        let mut headers = match build_anthropic_headers(config.api_key.as_deref(), true) {
            Ok(h) => h,
            Err(e) => return Err(emit_err(e)),
        };
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );
        let body = match build_anthropic_request_body(config, request, true) {
            Ok(b) => b,
            Err(e) => return Err(emit_err(e)),
        };
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = match build_client(timeout) {
            Ok(c) => c,
            Err(e) => return Err(emit_err(e)),
        };

        let mut response = tokio::select! {
            _ = cancel.cancelled() => return Err(emit_err(ProviderError::Cancelled)),
            res = tokio::time::timeout(timeout, client.post(&url).headers(headers).json(&body).send()) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(emit_err(map_reqwest_err(e, config.api_key.as_deref()))),
                    Err(_) => return Err(emit_err(ProviderError::Timeout(format!(
                        "Timed out opening Anthropic stream after {}s.",
                        timeout.as_secs()
                    )))),
                }
            }
        };

        let status = response.status();
        let resp_headers = response.headers().clone();
        if !status.is_success() {
            let err_body = tokio::time::timeout(timeout, response.text())
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or_default();
            return Err(emit_err(map_http_error(
                "Anthropic Claude",
                status,
                &resp_headers,
                &err_body,
                config.api_key.as_deref(),
            )));
        }

        let mut active_model = model_hint.clone();
        let mut full_content = String::new();
        let mut finish_reason: Option<String> = None;
        let mut raw_buf = Vec::<u8>::new();
        let mut saw_stop = false;

        on_event(StreamEventPayload {
            request_id: req_id.clone(),
            provider: ProviderId::Anthropic,
            model: active_model.clone(),
            delta: String::new(),
            routed_via: None,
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
                            "Anthropic stream stalled for {}s.",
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
                match parse_anthropic_sse_line(&line, config.api_key.as_deref()) {
                    Ok(AnthropicSseEvent::Ignore) => {}
                    Ok(AnthropicSseEvent::Start { model }) => {
                        if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
                            active_model = m;
                        }
                    }
                    Ok(AnthropicSseEvent::Delta(delta)) => {
                        if !delta.is_empty() {
                            full_content.push_str(&delta);
                            on_event(StreamEventPayload {
                                request_id: req_id.clone(),
                                provider: ProviderId::Anthropic,
                                model: active_model.clone(),
                                delta,
                                routed_via: None,
                                status: "delta".to_string(),
                                error: None,
                                finish_reason: None,
                                citations: None,
                            });
                        }
                    }
                    Ok(AnthropicSseEvent::MessageDelta { stop_reason }) => {
                        if stop_reason.is_some() {
                            finish_reason = stop_reason;
                        }
                    }
                    Ok(AnthropicSseEvent::Stop) => {
                        saw_stop = true;
                        break;
                    }
                    Err(e) => return Err(emit_err(e)),
                }
            }

            if saw_stop {
                break;
            }
        }

        on_event(StreamEventPayload {
            request_id: req_id.clone(),
            provider: ProviderId::Anthropic,
            model: active_model.clone(),
            delta: String::new(),
            routed_via: None,
            status: "completed".to_string(),
            error: None,
            finish_reason: finish_reason.clone(),
            citations: None,
        });

        Ok(CompletionResponse {
            request_id: req_id,
            provider: ProviderId::Anthropic,
            model: active_model,
            content: full_content,
            routed_via: None,
            finish_reason,
            citations: None,
        })
    }
}

impl LlmProvider for AnthropicProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Anthropic
    }

    fn display_name(&self) -> &'static str {
        "Anthropic Claude"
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
