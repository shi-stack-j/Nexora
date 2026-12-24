use super::openai_compat::{build_client, map_http_error, map_reqwest_err};
use super::provider::{BoxFuture, CancelToken, LlmProvider, StreamCallback};
use super::types::{
    ChatRole, CompletionRequest, CompletionResponse, ConnectionTestResult, ProviderConfig,
    ProviderError, ProviderId, StreamEventPayload,
};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Native Google Gemini REST API provider.
/// Authenticates strictly via the `x-goog-api-key` header (never query params)
/// so API keys cannot leak into URLs, proxies, or logs.
#[derive(Default)]
pub struct GeminiProvider;

impl GeminiProvider {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, Serialize)]
struct GeminiPart {
    text: String,
}

#[derive(Debug, Serialize)]
struct GeminiContent {
    role: &'static str,
    parts: Vec<GeminiPart>,
}

#[derive(Debug, Serialize)]
struct GeminiSystemInstruction {
    parts: Vec<GeminiPart>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
}

#[derive(Debug, Serialize)]
struct GeminiGenerateRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<GeminiSystemInstruction>,
    contents: Vec<GeminiContent>,
    #[serde(rename = "generationConfig", skip_serializing_if = "Option::is_none")]
    generation_config: Option<GeminiGenerationConfig>,
}

#[derive(Debug, Deserialize)]
struct GeminiModelsResponse {
    #[serde(default)]
    models: Vec<GeminiModelEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiModelEntry {
    name: String,
    #[serde(default)]
    supported_generation_methods: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct GeminiGenerateResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
    #[serde(rename = "modelVersion", default)]
    model_version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiCandidate {
    #[serde(default)]
    content: Option<GeminiResponseContent>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GeminiResponseContent {
    #[serde(default)]
    parts: Vec<GeminiResponsePart>,
}

#[derive(Debug, Deserialize)]
struct GeminiResponsePart {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thought: bool,
}

fn build_gemini_headers(
    api_key: Option<&str>,
    is_json_body: bool,
) -> Result<HeaderMap, ProviderError> {
    let key = api_key.map(str::trim).unwrap_or("");
    if key.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "API key is required for Google Gemini.".to_string(),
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
    headers.insert("x-goog-api-key", val);
    if is_json_body {
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    }
    Ok(headers)
}

pub(crate) fn parse_gemini_models(body: &str) -> Result<Vec<String>, ProviderError> {
    let parsed: GeminiModelsResponse = serde_json::from_str(body).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Gemini /models JSON: {}", e))
    })?;
    let mut models: Vec<String> = parsed
        .models
        .into_iter()
        .filter(|m| {
            m.supported_generation_methods.is_empty()
                || m.supported_generation_methods
                    .iter()
                    .any(|method| method == "generateContent")
        })
        .map(|m| {
            m.name
                .strip_prefix("models/")
                .unwrap_or(&m.name)
                .to_string()
        })
        .filter(|id| !id.trim().is_empty())
        .collect();
    models.sort();
    models.dedup();
    Ok(models)
}

pub(crate) fn build_gemini_request_body(
    request: &CompletionRequest,
) -> Result<serde_json::Value, ProviderError> {
    let messages = request.build_messages()?;
    let mut system_parts: Vec<String> = Vec::new();
    let mut contents: Vec<GeminiContent> = Vec::new();

    for msg in messages {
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
                    ChatRole::Assistant => "model",
                    ChatRole::System => unreachable!(),
                };
                if let Some(last) = contents.last_mut()
                    && last.role == role
                {
                    if let Some(part) = last.parts.first_mut() {
                        if !part.text.is_empty() && !msg.content.is_empty() {
                            part.text.push_str("\n\n");
                        }
                        part.text.push_str(&msg.content);
                    }
                } else {
                    contents.push(GeminiContent {
                        role,
                        parts: vec![GeminiPart { text: msg.content }],
                    });
                }
            }
        }
    }

    if contents.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "Gemini request must include at least one user or assistant message.".to_string(),
        ));
    }

    let system_instruction = if system_parts.is_empty() {
        None
    } else {
        Some(GeminiSystemInstruction {
            parts: vec![GeminiPart {
                text: system_parts.join("\n\n"),
            }],
        })
    };

    let generation_config = if request.temperature.is_some() || request.max_tokens.is_some() {
        Some(GeminiGenerationConfig {
            temperature: request.temperature,
            max_output_tokens: request.max_tokens,
        })
    } else {
        None
    };

    let payload = GeminiGenerateRequest {
        system_instruction,
        contents,
        generation_config,
    };

    serde_json::to_value(payload).map_err(|e| {
        ProviderError::InvalidConfig(format!("Failed to serialize Gemini request: {}", e))
    })
}

pub(crate) fn extract_gemini_text(
    body: &str,
) -> Result<(String, Option<String>, Option<String>), ProviderError> {
    let parsed: GeminiGenerateResponse = serde_json::from_str(body).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Gemini response JSON: {}", e))
    })?;
    let mut text = String::new();
    let mut finish_reason = None;
    if let Some(candidate) = parsed.candidates.into_iter().next() {
        finish_reason = candidate.finish_reason;
        if let Some(content) = candidate.content {
            for part in content.parts {
                // Skip internal reasoning/thought summaries so only final answer text surfaces.
                if part.thought {
                    continue;
                }
                if let Some(t) = part.text {
                    text.push_str(&t);
                }
            }
        }
    }
    Ok((text, finish_reason, parsed.model_version))
}

pub(crate) fn parse_gemini_sse_line(
    line: &str,
) -> Result<Option<(String, Option<String>, Option<String>)>, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return Ok(None);
    }
    let Some(data) = trimmed.strip_prefix("data:") else {
        return Ok(None);
    };
    let payload = data.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return Ok(None);
    }
    let parsed = extract_gemini_text(payload)?;
    Ok(Some(parsed))
}

fn request_id(req: &CompletionRequest) -> String {
    req.request_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("gemini-request")
        .to_string()
}

fn normalize_gemini_model_path(model: &str) -> String {
    let trimmed = model.trim();
    trimmed
        .strip_prefix("models/")
        .unwrap_or(trimmed)
        .to_string()
}

impl GeminiProvider {
    async fn test_connection_impl(
        &self,
        config: &ProviderConfig,
        mut cancel: CancelToken,
    ) -> Result<ConnectionTestResult, ProviderError> {
        let base_url = config.normalized_base_url()?;
        let headers = build_gemini_headers(config.api_key.as_deref(), false)?;
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = build_client(timeout)?;
        let url = format!("{}/models", base_url);
        let started = Instant::now();

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, client.get(&url).headers(headers).send()) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out connecting to Google Gemini after {}s.",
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
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Gemini models response.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                "Google Gemini",
                status,
                &resp_headers,
                &body,
                config.api_key.as_deref(),
            ));
        }

        let available_models = parse_gemini_models(&body)?;
        let latency_ms = started.elapsed().as_millis() as u64;
        Ok(ConnectionTestResult {
            ok: true,
            provider: ProviderId::Gemini,
            base_url,
            latency_ms,
            message: format!(
                "Connected to Google Gemini ({} model{} listed, {} ms).",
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
        let model = normalize_gemini_model_path(
            &config.normalized_model(request.model_override.as_deref())?,
        );
        let url = format!("{}/models/{}:generateContent", base_url, model);
        let headers = build_gemini_headers(config.api_key.as_deref(), true)?;
        let body = build_gemini_request_body(request)?;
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
                        "Timed out waiting for Gemini response after {}s.",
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
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Gemini body.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                "Google Gemini",
                status,
                &resp_headers,
                &text,
                config.api_key.as_deref(),
            ));
        }

        let (content, finish_reason, model_version) = extract_gemini_text(&text)?;
        Ok(CompletionResponse {
            request_id: req_id,
            provider: ProviderId::Gemini,
            model: model_version
                .filter(|m| !m.trim().is_empty())
                .unwrap_or(model),
            content,
            routed_via: None,
            finish_reason,
            citations: None,
        })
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
            .map(|m| normalize_gemini_model_path(&m))
            .unwrap_or_else(|_| config.model.clone());

        let emit_err = |err: ProviderError| -> ProviderError {
            let status = if matches!(err, ProviderError::Cancelled) {
                "cancelled"
            } else {
                "error"
            };
            on_event(StreamEventPayload {
                request_id: req_id.clone(),
                provider: ProviderId::Gemini,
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
        let url = format!(
            "{}/models/{}:streamGenerateContent?alt=sse",
            base_url, model_hint
        );
        let mut headers = match build_gemini_headers(config.api_key.as_deref(), true) {
            Ok(h) => h,
            Err(e) => return Err(emit_err(e)),
        };
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );
        let body = match build_gemini_request_body(request) {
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
                        "Timed out opening Gemini stream after {}s.",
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
                "Google Gemini",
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

        on_event(StreamEventPayload {
            request_id: req_id.clone(),
            provider: ProviderId::Gemini,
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
                            "Gemini stream stalled for {}s.",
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
                match parse_gemini_sse_line(&line) {
                    Ok(Some((delta, fr, mv))) => {
                        if let Some(m) = mv.filter(|s| !s.trim().is_empty()) {
                            active_model = m;
                        }
                        if fr.is_some() {
                            finish_reason = fr;
                        }
                        if !delta.is_empty() {
                            full_content.push_str(&delta);
                            on_event(StreamEventPayload {
                                request_id: req_id.clone(),
                                provider: ProviderId::Gemini,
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
                    Ok(None) => {}
                    Err(e) => return Err(emit_err(e)),
                }
            }
        }

        if !raw_buf.is_empty() {
            let line = String::from_utf8_lossy(&raw_buf);
            if let Ok(Some((delta, fr, mv))) = parse_gemini_sse_line(&line) {
                if let Some(m) = mv.filter(|s| !s.trim().is_empty()) {
                    active_model = m;
                }
                if fr.is_some() {
                    finish_reason = fr;
                }
                if !delta.is_empty() {
                    full_content.push_str(&delta);
                    on_event(StreamEventPayload {
                        request_id: req_id.clone(),
                        provider: ProviderId::Gemini,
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
        }

        on_event(StreamEventPayload {
            request_id: req_id.clone(),
            provider: ProviderId::Gemini,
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
            provider: ProviderId::Gemini,
            model: active_model,
            content: full_content,
            routed_via: None,
            finish_reason,
            citations: None,
        })
    }
}

impl LlmProvider for GeminiProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Gemini
    }

    fn display_name(&self) -> &'static str {
        "Google Gemini"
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
