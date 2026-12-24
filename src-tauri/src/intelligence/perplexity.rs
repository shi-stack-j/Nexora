use super::openai_compat::{
    ChatCompletionsRequestBody, build_auth_headers_for, build_client, map_http_error,
    map_reqwest_err,
};
use super::provider::{BoxFuture, CancelToken, LlmProvider, StreamCallback};
use super::types::{
    ChatMessage, ChatRole, CompletionRequest, CompletionResponse, ConnectionTestResult,
    ProviderConfig, ProviderError, ProviderId, StreamEventPayload,
};
use reqwest::header::HeaderValue;
use serde::Deserialize;
use std::time::{Duration, Instant};

/// Official documented Perplexity Sonar model IDs.
/// Perplexity's standard Sonar chat completions API does not expose a public
/// `/models` listing endpoint, so connection tests run a 1-token auth ping
/// against `/chat/completions` and return this curated catalog.
pub const PERPLEXITY_MODELS: &[&str] = &[
    "sonar",
    "sonar-pro",
    "sonar-reasoning-pro",
    "sonar-deep-research",
];

#[derive(Default)]
pub struct PerplexityProvider;

impl PerplexityProvider {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct PerplexitySearchResult {
    #[serde(default)]
    title: Option<String>,
    url: String,
}

#[derive(Debug, Deserialize)]
struct PerplexityChoiceMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PerplexityChoice {
    message: PerplexityChoiceMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PerplexityCompletionBody {
    #[serde(default)]
    model: Option<String>,
    choices: Vec<PerplexityChoice>,
    #[serde(default)]
    citations: Vec<String>,
    #[serde(default)]
    search_results: Vec<PerplexitySearchResult>,
}

#[derive(Debug, Default, Deserialize)]
struct PerplexityStreamDelta {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PerplexityStreamChoice {
    #[serde(default)]
    delta: PerplexityStreamDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PerplexityStreamChunk {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    choices: Vec<PerplexityStreamChoice>,
    #[serde(default)]
    citations: Vec<String>,
    #[serde(default)]
    search_results: Vec<PerplexitySearchResult>,
}

/// Deduplicates URLs across `citations` and `search_results`, returning both
/// plain URL strings (for structured metadata) and formatted Markdown links.
fn collect_citations(
    urls: &[String],
    search_results: &[PerplexitySearchResult],
) -> (Vec<String>, Vec<String>) {
    let mut seen = Vec::<String>::new();
    let mut formatted = Vec::<String>::new();

    for sr in search_results {
        let u = sr.url.trim();
        if u.is_empty() || seen.iter().any(|x| x == u) {
            continue;
        }
        seen.push(u.to_string());
        let label = sr
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(u);
        formatted.push(format!("[{}] [{}]({})", seen.len(), label, u));
    }
    for raw in urls {
        let u = raw.trim();
        if u.is_empty() || seen.iter().any(|x| x == u) {
            continue;
        }
        seen.push(u.to_string());
        formatted.push(format!("[{}] <{}>", seen.len(), u));
    }
    (seen, formatted)
}

fn format_sources_appendix(formatted: &[String], existing_content: &str) -> String {
    if formatted.is_empty() {
        return String::new();
    }
    let lower = existing_content.to_lowercase();
    if lower.contains("\n### sources") || lower.contains("\n**sources**") {
        return String::new();
    }
    format!("\n\n### Sources\n{}", formatted.join("\n"))
}

pub(crate) fn parse_perplexity_completion(
    request_id: &str,
    fallback_model: &str,
    body: &str,
) -> Result<CompletionResponse, ProviderError> {
    let parsed: PerplexityCompletionBody = serde_json::from_str(body).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Perplexity completion JSON: {}", e))
    })?;
    let first = parsed.choices.into_iter().next().ok_or_else(|| {
        ProviderError::MalformedResponse("Perplexity response contained no choices.".to_string())
    })?;
    let mut content = first.message.content.unwrap_or_default();
    let (urls, formatted) = collect_citations(&parsed.citations, &parsed.search_results);
    let appendix = format_sources_appendix(&formatted, &content);
    if !appendix.is_empty() {
        content.push_str(&appendix);
    }
    Ok(CompletionResponse {
        request_id: request_id.to_string(),
        provider: ProviderId::Perplexity,
        model: parsed
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| fallback_model.to_string()),
        content,
        routed_via: None,
        finish_reason: first.finish_reason,
        citations: if urls.is_empty() { None } else { Some(urls) },
    })
}

pub(crate) enum PerplexitySseResult {
    Ignore,
    Done,
    Chunk {
        model: Option<String>,
        delta: Option<String>,
        finish_reason: Option<String>,
        citations: Vec<String>,
        search_results: Vec<PerplexitySearchResult>,
    },
}

pub(crate) fn parse_perplexity_sse_line(line: &str) -> Result<PerplexitySseResult, ProviderError> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return Ok(PerplexitySseResult::Ignore);
    }
    let Some(data) = trimmed.strip_prefix("data:") else {
        return Ok(PerplexitySseResult::Ignore);
    };
    let payload = data.trim();
    if payload.is_empty() {
        return Ok(PerplexitySseResult::Ignore);
    }
    if payload == "[DONE]" {
        return Ok(PerplexitySseResult::Done);
    }
    let parsed: PerplexityStreamChunk = serde_json::from_str(payload).map_err(|e| {
        ProviderError::MalformedResponse(format!("Invalid Perplexity SSE JSON: {}", e))
    })?;
    let (delta, finish_reason) = match parsed.choices.into_iter().next() {
        Some(c) => (c.delta.content, c.finish_reason),
        None => (None, None),
    };
    Ok(PerplexitySseResult::Chunk {
        model: parsed.model,
        delta,
        finish_reason,
        citations: parsed.citations,
        search_results: parsed.search_results,
    })
}

fn request_id(req: &CompletionRequest) -> String {
    req.request_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("perplexity-request")
        .to_string()
}

fn chat_url(base_url: &str) -> String {
    if base_url.ends_with("/chat/completions") {
        base_url.to_string()
    } else {
        format!("{}/chat/completions", base_url)
    }
}

impl PerplexityProvider {
    async fn test_connection_impl(
        &self,
        config: &ProviderConfig,
        mut cancel: CancelToken,
    ) -> Result<ConnectionTestResult, ProviderError> {
        let base_url = config.normalized_base_url()?;
        let headers =
            build_auth_headers_for("Perplexity AI", config.api_key.as_deref(), true, true)?;
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = build_client(timeout)?;
        let ping_model = config
            .normalized_model(None)
            .unwrap_or_else(|_| "sonar".to_string());
        let body = ChatCompletionsRequestBody {
            model: ping_model.clone(),
            messages: vec![ChatMessage {
                role: ChatRole::User,
                content: "ping".to_string(),
            }],
            stream: false,
            temperature: Some(0.0),
            max_tokens: Some(1),
        };
        let url = chat_url(&base_url);
        let started = Instant::now();

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, client.post(&url).headers(headers).json(&body).send()) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out verifying Perplexity AI after {}s.",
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
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Perplexity response.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                "Perplexity AI",
                status,
                &resp_headers,
                &text,
                config.api_key.as_deref(),
            ));
        }

        let latency_ms = started.elapsed().as_millis() as u64;
        let available_models: Vec<String> =
            PERPLEXITY_MODELS.iter().map(|s| s.to_string()).collect();
        Ok(ConnectionTestResult {
            ok: true,
            provider: ProviderId::Perplexity,
            base_url,
            latency_ms,
            message: format!(
                "Verified Perplexity AI via {} ({} ms; {} curated Sonar models loaded).",
                ping_model,
                latency_ms,
                available_models.len()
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
        let messages = request.build_messages()?;
        let body = ChatCompletionsRequestBody {
            model: model.clone(),
            messages,
            stream: false,
            temperature: request.temperature,
            max_tokens: request.max_tokens,
        };
        let headers =
            build_auth_headers_for("Perplexity AI", config.api_key.as_deref(), true, true)?;
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = build_client(timeout)?;
        let url = chat_url(&base_url);
        let req_id = request_id(request);

        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            res = tokio::time::timeout(timeout, client.post(&url).headers(headers).json(&body).send()) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(map_reqwest_err(e, config.api_key.as_deref())),
                    Err(_) => return Err(ProviderError::Timeout(format!(
                        "Timed out waiting for Perplexity response after {}s.",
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
                    Err(_) => return Err(ProviderError::Timeout("Timed out reading Perplexity body.".to_string())),
                }
            }
        };

        if !status.is_success() {
            return Err(map_http_error(
                "Perplexity AI",
                status,
                &resp_headers,
                &text,
                config.api_key.as_deref(),
            ));
        }

        parse_perplexity_completion(&req_id, &model, &text)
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
                provider: ProviderId::Perplexity,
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
        let messages = match request.build_messages() {
            Ok(m) => m,
            Err(e) => return Err(emit_err(e)),
        };
        let body = ChatCompletionsRequestBody {
            model: model_hint.clone(),
            messages,
            stream: true,
            temperature: request.temperature,
            max_tokens: request.max_tokens,
        };
        let mut headers =
            match build_auth_headers_for("Perplexity AI", config.api_key.as_deref(), true, true) {
                Ok(h) => h,
                Err(e) => return Err(emit_err(e)),
            };
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );
        let timeout = Duration::from_secs(config.effective_timeout_secs());
        let client = match build_client(timeout) {
            Ok(c) => c,
            Err(e) => return Err(emit_err(e)),
        };
        let url = chat_url(&base_url);

        let mut response = tokio::select! {
            _ = cancel.cancelled() => return Err(emit_err(ProviderError::Cancelled)),
            res = tokio::time::timeout(timeout, client.post(&url).headers(headers).json(&body).send()) => {
                match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(e)) => return Err(emit_err(map_reqwest_err(e, config.api_key.as_deref()))),
                    Err(_) => return Err(emit_err(ProviderError::Timeout(format!(
                        "Timed out opening Perplexity stream after {}s.",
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
                "Perplexity AI",
                status,
                &resp_headers,
                &err_body,
                config.api_key.as_deref(),
            )));
        }

        let mut active_model = model_hint.clone();
        let mut full_content = String::new();
        let mut finish_reason: Option<String> = None;
        let mut all_urls = Vec::<String>::new();
        let mut all_results = Vec::<PerplexitySearchResult>::new();
        let mut raw_buf = Vec::<u8>::new();
        let mut saw_done = false;

        on_event(StreamEventPayload {
            request_id: req_id.clone(),
            provider: ProviderId::Perplexity,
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
                            "Perplexity stream stalled for {}s.",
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
                match parse_perplexity_sse_line(&line) {
                    Ok(PerplexitySseResult::Ignore) => {}
                    Ok(PerplexitySseResult::Done) => {
                        saw_done = true;
                        break;
                    }
                    Ok(PerplexitySseResult::Chunk {
                        model,
                        delta,
                        finish_reason: fr,
                        citations,
                        search_results,
                    }) => {
                        if let Some(m) = model.filter(|s| !s.trim().is_empty()) {
                            active_model = m;
                        }
                        if fr.is_some() {
                            finish_reason = fr;
                        }
                        all_urls.extend(citations);
                        all_results.extend(search_results);
                        if let Some(d) = delta.filter(|s| !s.is_empty()) {
                            full_content.push_str(&d);
                            on_event(StreamEventPayload {
                                request_id: req_id.clone(),
                                provider: ProviderId::Perplexity,
                                model: active_model.clone(),
                                delta: d,
                                routed_via: None,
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

        let (urls, formatted) = collect_citations(&all_urls, &all_results);
        let appendix = format_sources_appendix(&formatted, &full_content);
        if !appendix.is_empty() {
            full_content.push_str(&appendix);
            on_event(StreamEventPayload {
                request_id: req_id.clone(),
                provider: ProviderId::Perplexity,
                model: active_model.clone(),
                delta: appendix,
                routed_via: None,
                status: "delta".to_string(),
                error: None,
                finish_reason: None,
                citations: Some(urls.clone()),
            });
        }

        let citations_opt = if urls.is_empty() { None } else { Some(urls) };
        on_event(StreamEventPayload {
            request_id: req_id.clone(),
            provider: ProviderId::Perplexity,
            model: active_model.clone(),
            delta: String::new(),
            routed_via: None,
            status: "completed".to_string(),
            error: None,
            finish_reason: finish_reason.clone(),
            citations: citations_opt.clone(),
        });

        Ok(CompletionResponse {
            request_id: req_id,
            provider: ProviderId::Perplexity,
            model: active_model,
            content: full_content,
            routed_via: None,
            finish_reason,
            citations: citations_opt,
        })
    }
}

impl LlmProvider for PerplexityProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Perplexity
    }

    fn display_name(&self) -> &'static str {
        "Perplexity AI"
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
