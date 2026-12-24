use super::openai_compat::{build_client, extract_error_message, map_reqwest_err};
use super::provider::{BoxFuture, CancelToken, LlmProvider, StreamCallback};
use super::types::{
    ChatMessage, CompletionRequest, CompletionResponse, ConnectionTestResult, ProviderConfig,
    ProviderError, ProviderId, StreamEventPayload,
};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Local Ollama provider using its native REST & NDJSON streaming API:
/// - `GET  {base_url}/api/tags` (local model discovery — no API key required)
/// - `POST {base_url}/api/chat` (`stream: false | true`)
pub struct OllamaProvider;

impl Default for OllamaProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Serialize)]
struct OllamaOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_predict: Option<u32>,
}

#[derive(Debug, Serialize)]
struct OllamaChatRequest {
    model: String,
    messages: Vec<ChatMessage>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<OllamaOptions>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagEntry>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagEntry {
    name: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct OllamaChatMessage {
    #[serde(default)]
    content: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct OllamaChatChunk {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    message: Option<OllamaChatMessage>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    done_reason: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

fn friendly_connect_error(base_url: &str, err: ProviderError) -> ProviderError {
    match err {
        ProviderError::Network(msg) => ProviderError::Network(format!(
            "Could not connect to Ollama at {}. Make sure Ollama is installed and running (e.g., 'ollama serve'). Details: {}",
            base_url, msg
        )),
        ProviderError::Timeout(msg) => ProviderError::Timeout(format!(
            "Timed out connecting to Ollama at {}. Make sure Ollama is installed and running (e.g., 'ollama serve'). Details: {}",
            base_url, msg
        )),
        other => other,
    }
}

fn map_ollama_http_error(status: StatusCode, body: &str, model: Option<&str>) -> ProviderError {
    let message = extract_error_message(body, None);
    if status == StatusCode::NOT_FOUND {
        if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
            return ProviderError::HttpStatus {
                status: status.as_u16(),
                message: format!(
                    "Ollama model '{}' was not found. Pull it locally first (e.g., 'ollama pull {}').",
                    m, m
                ),
            };
        }
    }
    ProviderError::HttpStatus {
        status: status.as_u16(),
        message,
    }
}

pub(crate) fn parse_ollama_tags(body: &str) -> Result<Vec<String>, ProviderError> {
    let parsed: OllamaTagsResponse = serde_json::from_str(body).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Ollama /api/tags JSON: {}", e))
    })?;
    let mut models: Vec<String> = parsed
        .models
        .into_iter()
        .map(|m| m.name.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect();
    models.sort();
    models.dedup();
    Ok(models)
}

pub(crate) fn parse_ollama_stream_line(
    line: &str,
) -> Result<Option<OllamaChatChunk>, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let chunk: OllamaChatChunk = serde_json::from_str(trimmed).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Ollama stream JSON chunk: {}", e))
    })?;
    if let Some(err) = chunk.error.as_deref().filter(|s| !s.trim().is_empty()) {
        return Err(ProviderError::HttpStatus {
            status: 500,
            message: err.to_string(),
        });
    }
    Ok(Some(chunk))
}

impl OllamaProvider {
    pub fn new() -> Self {
        Self
    }

    fn request_id(req: &CompletionRequest) -> String {
        req.request_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("ollama-request")
            .to_string()
    }

    fn build_chat_body(
        config: &ProviderConfig,
        request: &CompletionRequest,
        stream: bool,
    ) -> Result<OllamaChatRequest, ProviderError> {
        let model = config.normalized_model(request.model_override.as_deref())?;
        let messages = request.build_messages()?;
        let options = if request.temperature.is_some() || request.max_tokens.is_some() {
            Some(OllamaOptions {
                temperature: request.temperature,
                num_predict: request.max_tokens,
            })
        } else {
            None
        };
        Ok(OllamaChatRequest {
            model,
            messages,
            stream,
            options,
        })
    }

    async fn test_connection_impl(
        &self,
        config: &ProviderConfig,
        mut cancel: CancelToken,
    ) -> Result<ConnectionTestResult, ProviderError> {
        let base_url = config.normalized_base_url()?;
        let url = format!("{}/api/tags", base_url);
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = build_client(timeout)?;
        let started = Instant::now();

        let send_fut = client.get(&url).send();
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, send_fut) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(friendly_connect_error(&base_url, map_reqwest_err(e, None))),
                    Err(_) => return Err(friendly_connect_error(&base_url, ProviderError::Timeout(format!(
                        "Timed out connecting to Ollama at {} after {}s.",
                        base_url,
                        timeout.as_secs()
                    )))),
                }
            }
        };

        let status = response.status();
        let body = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, response.text()) => {
                match res {
                    Ok(Ok(t)) => t,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, None)),
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Ollama model list.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_ollama_http_error(status, &body, None));
        }

        let available_models = parse_ollama_tags(&body)?;
        let latency_ms = started.elapsed().as_millis() as u64;
        let message = if available_models.is_empty() {
            format!(
                "Connected to Ollama at {} ({} ms), but no local models are installed yet. Pull one with 'ollama pull <model>'.",
                base_url, latency_ms
            )
        } else {
            format!(
                "Connected to Ollama ({} local model{} installed, {} ms).",
                available_models.len(),
                if available_models.len() == 1 { "" } else { "s" },
                latency_ms
            )
        };

        Ok(ConnectionTestResult {
            ok: true,
            provider: ProviderId::Ollama,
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
        config.validate(false)?;
        let base_url = config.normalized_base_url()?;
        let url = format!("{}/api/chat", base_url);
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let body = Self::build_chat_body(config, request, false)?;
        let request_id = Self::request_id(request);
        let client = build_client(timeout)?;

        let send_fut = client.post(&url).json(&body).send();
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, send_fut) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(friendly_connect_error(&base_url, map_reqwest_err(e, None))),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out waiting for Ollama response after {}s.",
                        timeout.as_secs()
                    ))),
                }
            }
        };

        let status = response.status();
        let text = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, response.text()) => {
                match res {
                    Ok(Ok(t)) => t,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, None)),
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Ollama response body.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_ollama_http_error(status, &text, Some(&body.model)));
        }

        let parsed = parse_ollama_stream_line(&text)?.ok_or_else(|| {
            ProviderError::MalformedResponse("Ollama returned an empty response.".to_string())
        })?;
        Ok(CompletionResponse {
            request_id,
            provider: ProviderId::Ollama,
            model: parsed
                .model
                .filter(|m| !m.trim().is_empty())
                .unwrap_or(body.model),
            content: parsed.message.map(|m| m.content).unwrap_or_default(),
            routed_via: Some("ollama/local".to_string()),
            finish_reason: parsed.done_reason,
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
                provider: ProviderId::Ollama,
                model: model_hint.clone(),
                delta: String::new(),
                routed_via: Some("ollama/local".to_string()),
                status: status.to_string(),
                error: Some(err.to_string()),
                finish_reason: None,
                citations: None,
            });
            err
        };

        if let Err(e) = config.validate(false) {
            return Err(emit_err(e));
        }
        let base_url = match config.normalized_base_url() {
            Ok(u) => u,
            Err(e) => return Err(emit_err(e)),
        };
        let url = format!("{}/api/chat", base_url);
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let body = match Self::build_chat_body(config, request, true) {
            Ok(b) => b,
            Err(e) => return Err(emit_err(e)),
        };
        let client = match build_client(timeout) {
            Ok(c) => c,
            Err(e) => return Err(emit_err(e)),
        };

        let send_fut = client.post(&url).json(&body).send();
        let mut response = tokio::select! {
            _ = cancel.cancelled() => return Err(emit_err(ProviderError::Cancelled)),
            res = tokio::time::timeout(timeout, send_fut) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(emit_err(friendly_connect_error(&base_url, map_reqwest_err(e, None)))),
                    Err(_) => return Err(emit_err(friendly_connect_error(&base_url, ProviderError::Timeout(format!(
                        "Timed out opening Ollama stream after {}s.",
                        timeout.as_secs()
                    ))))),
                }
            }
        };

        let status = response.status();
        if !status.is_success() {
            let err_body = tokio::time::timeout(timeout, response.text())
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or_default();
            return Err(emit_err(map_ollama_http_error(
                status,
                &err_body,
                Some(&body.model),
            )));
        }

        let mut active_model = body.model.clone();
        let mut full_content = String::new();
        let mut finish_reason: Option<String> = None;
        let mut raw_buf = Vec::<u8>::new();
        let mut saw_done = false;

        on_event(StreamEventPayload {
            request_id: request_id.clone(),
            provider: ProviderId::Ollama,
            model: active_model.clone(),
            delta: String::new(),
            routed_via: Some("ollama/local".to_string()),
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
                        Ok(Err(e)) => return Err(emit_err(map_reqwest_err(e, None))),
                        Err(_) => return Err(emit_err(ProviderError::Timeout(format!(
                            "Ollama stream stalled for {}s.",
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
                match parse_ollama_stream_line(&line) {
                    Ok(None) => {}
                    Ok(Some(item)) => {
                        if let Some(m) = item.model.filter(|s| !s.trim().is_empty()) {
                            active_model = m;
                        }
                        if let Some(delta) =
                            item.message.map(|m| m.content).filter(|d| !d.is_empty())
                        {
                            full_content.push_str(&delta);
                            on_event(StreamEventPayload {
                                request_id: request_id.clone(),
                                provider: ProviderId::Ollama,
                                model: active_model.clone(),
                                delta,
                                routed_via: Some("ollama/local".to_string()),
                                status: "delta".to_string(),
                                error: None,
                                finish_reason: None,
                                citations: None,
                            });
                        }
                        if item.done {
                            finish_reason = item.done_reason;
                            saw_done = true;
                            break;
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
            match parse_ollama_stream_line(&line) {
                Ok(Some(item)) => {
                    if let Some(delta) = item.message.map(|m| m.content).filter(|d| !d.is_empty()) {
                        full_content.push_str(&delta);
                        on_event(StreamEventPayload {
                            request_id: request_id.clone(),
                            provider: ProviderId::Ollama,
                            model: active_model.clone(),
                            delta,
                            routed_via: Some("ollama/local".to_string()),
                            status: "delta".to_string(),
                            error: None,
                            finish_reason: None,
                            citations: None,
                        });
                    }
                    if item.done_reason.is_some() {
                        finish_reason = item.done_reason;
                    }
                }
                Ok(None) => {}
                Err(e) => return Err(emit_err(e)),
            }
        }

        on_event(StreamEventPayload {
            request_id: request_id.clone(),
            provider: ProviderId::Ollama,
            model: active_model.clone(),
            delta: String::new(),
            routed_via: Some("ollama/local".to_string()),
            status: "completed".to_string(),
            error: None,
            finish_reason: finish_reason.clone(),
            citations: None,
        });

        Ok(CompletionResponse {
            request_id,
            provider: ProviderId::Ollama,
            model: active_model,
            content: full_content,
            routed_via: Some("ollama/local".to_string()),
            finish_reason,
            citations: None,
        })
    }
}

impl LlmProvider for OllamaProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Ollama
    }

    fn display_name(&self) -> &'static str {
        "Ollama"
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
