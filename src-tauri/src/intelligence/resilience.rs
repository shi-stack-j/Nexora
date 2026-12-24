use super::provider::{CancelToken, StreamCallback};
use super::types::{
    CompletionRequest, ProviderError, ProviderId, ProviderInfo, StreamEventPayload,
};
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Normalized provider error categories exposed to the frontend and health tracker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    AuthenticationFailure,
    InvalidApiKey,
    InsufficientQuota,
    RateLimitExceeded,
    ModelNotFound,
    InvalidRequest,
    ContextLengthExceeded,
    NetworkFailure,
    ConnectionTimeout,
    RequestTimeout,
    ServerError,
    StreamingFailure,
    ProviderUnavailable,
    UserCancellation,
    UnknownProviderError,
}

impl ErrorCategory {
    pub fn as_label(&self) -> &'static str {
        match self {
            ErrorCategory::AuthenticationFailure => "Authentication failure",
            ErrorCategory::InvalidApiKey => "Invalid API key",
            ErrorCategory::InsufficientQuota => "Insufficient quota",
            ErrorCategory::RateLimitExceeded => "Rate limit exceeded",
            ErrorCategory::ModelNotFound => "Model not found",
            ErrorCategory::InvalidRequest => "Invalid request",
            ErrorCategory::ContextLengthExceeded => "Context length exceeded",
            ErrorCategory::NetworkFailure => "Network failure",
            ErrorCategory::ConnectionTimeout => "Connection timeout",
            ErrorCategory::RequestTimeout => "Request timeout",
            ErrorCategory::ServerError => "Server error",
            ErrorCategory::StreamingFailure => "Streaming failure",
            ErrorCategory::ProviderUnavailable => "Provider unavailable",
            ErrorCategory::UserCancellation => "Cancelled",
            ErrorCategory::UnknownProviderError => "Unknown provider error",
        }
    }

    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            ErrorCategory::RateLimitExceeded
                | ErrorCategory::NetworkFailure
                | ErrorCategory::ConnectionTimeout
                | ErrorCategory::RequestTimeout
                | ErrorCategory::ServerError
                | ErrorCategory::ProviderUnavailable
        )
    }
}

impl fmt::Display for ErrorCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_label())
    }
}

/// Redacts explicit API keys and common auth header patterns from error text.
pub fn sanitize_error_text(text: &str, api_key: Option<&str>) -> String {
    let mut cleaned = text.to_string();
    if let Some(key) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        cleaned = cleaned.replace(key, "[REDACTED]");
    }
    for prefix in ["Bearer ", "bearer ", "x-api-key: ", "x-goog-api-key: "] {
        let mut search_from = 0;
        while let Some(rel) = cleaned[search_from..].find(prefix) {
            let start = search_from + rel + prefix.len();
            let end = cleaned[start..]
                .find(|c: char| c.is_whitespace() || c == ',' || c == '"' || c == '\'' || c == ';')
                .map(|e| start + e)
                .unwrap_or(cleaned.len());
            if end > start && &cleaned[start..end] != "[REDACTED]" {
                cleaned.replace_range(start..end, "[REDACTED]");
                search_from = start + "[REDACTED]".len();
            } else {
                search_from = end;
            }
        }
    }
    cleaned.chars().take(360).collect()
}

/// Classifies an HTTP status + provider error message into a granular `ErrorCategory`.
pub fn classify_http_error(status: StatusCode, message: &str) -> ErrorCategory {
    let lower = message.to_lowercase();
    match status.as_u16() {
        401 => {
            if lower.contains("invalid")
                && (lower.contains("key") || lower.contains("token") || lower.contains("api_key"))
                || lower.contains("incorrect api key")
                || lower.contains("api key not valid")
                || lower.contains("malformed")
            {
                ErrorCategory::InvalidApiKey
            } else {
                ErrorCategory::AuthenticationFailure
            }
        }
        402 => ErrorCategory::InsufficientQuota,
        403 => {
            if lower.contains("quota")
                || lower.contains("billing")
                || lower.contains("credit")
                || lower.contains("insufficient")
            {
                ErrorCategory::InsufficientQuota
            } else {
                ErrorCategory::AuthenticationFailure
            }
        }
        404 => {
            if lower.contains("model")
                || lower.contains("not found")
                || lower.contains("does not exist")
            {
                ErrorCategory::ModelNotFound
            } else {
                ErrorCategory::InvalidRequest
            }
        }
        408 => ErrorCategory::RequestTimeout,
        413 => ErrorCategory::ContextLengthExceeded,
        429 => {
            if lower.contains("insufficient_quota")
                || lower.contains("exceeded your current quota")
                || lower.contains("billing")
                || lower.contains("out of credits")
                || lower.contains("credit balance")
            {
                ErrorCategory::InsufficientQuota
            } else {
                ErrorCategory::RateLimitExceeded
            }
        }
        400 | 422 => {
            if lower.contains("context length")
                || lower.contains("context_length")
                || lower.contains("maximum context")
                || lower.contains("too many tokens")
                || lower.contains("token limit")
                || lower.contains("exceeds the maximum")
                || lower.contains("prompt is too long")
            {
                ErrorCategory::ContextLengthExceeded
            } else if lower.contains("model")
                && (lower.contains("not found")
                    || lower.contains("does not exist")
                    || lower.contains("unknown model"))
            {
                ErrorCategory::ModelNotFound
            } else {
                ErrorCategory::InvalidRequest
            }
        }
        502 | 503 | 504 | 529 => ErrorCategory::ProviderUnavailable,
        500..=599 => ErrorCategory::ServerError,
        _ => ErrorCategory::UnknownProviderError,
    }
}

/// Centralized timeout policy separating connect, request, stream stall, and overall deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutPolicy {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub stream_inactivity_timeout: Duration,
    pub overall_deadline: Duration,
}

impl TimeoutPolicy {
    pub fn from_request_secs(timeout_secs: u64) -> Self {
        let clamped = timeout_secs.clamp(1, 300);
        let connect = clamped.min(15).max(1);
        // Allow long-running healthy streams breathing room without hanging forever.
        let stream_inactivity = clamped.max(45).min(300);
        let overall = (clamped.saturating_mul(4)).clamp(clamped, 600);
        Self {
            connect_timeout: Duration::from_secs(connect),
            request_timeout: Duration::from_secs(clamped),
            stream_inactivity_timeout: Duration::from_secs(stream_inactivity),
            overall_deadline: Duration::from_secs(overall),
        }
    }
}

/// Process-wide reusable HTTP client pool shared across all 14 providers.
/// Avoids creating a new TLS/connection pool per request.
pub fn shared_http_client() -> Result<&'static Client, ProviderError> {
    static CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    match CLIENT.get_or_init(|| {
        Client::builder()
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .tcp_keepalive(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.to_string())
    }) {
        Ok(c) => Ok(c),
        Err(msg) => Err(ProviderError::Network(format!(
            "Failed to initialize shared HTTP client: {}",
            msg
        ))),
    }
}

/// Safe retry policy with exponential backoff, jitter, and Retry-After support.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    /// Deterministic jitter factor [0.0..=0.5] derived from attempt index when no RNG is passed.
    pub jitter_ratio: f64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            base_delay: Duration::from_millis(250),
            max_delay: Duration::from_secs(8),
            jitter_ratio: 0.2,
        }
    }
}

impl RetryPolicy {
    pub fn compute_delay(&self, attempt: u32, retry_after: Option<Duration>) -> Duration {
        let exp = self
            .base_delay
            .saturating_mul(1u32.checked_shl(attempt.min(8)).unwrap_or(u32::MAX));
        let capped = exp.min(self.max_delay);
        if let Some(ra) = retry_after {
            return ra.min(self.max_delay);
        }
        // Lightweight deterministic spread to avoid synchronized retries without extra crates.
        let spread = ((attempt as f64 + 1.0) * 0.618_033_988_7).fract(); // [0, 1)
        let factor = 1.0 + (spread - 0.5) * 2.0 * self.jitter_ratio.clamp(0.0, 0.5);
        let millis = (capped.as_millis() as f64 * factor).max(1.0);
        Duration::from_millis(millis.round() as u64).min(self.max_delay)
    }

    pub fn should_retry(&self, attempt: u32, err: &ProviderError) -> bool {
        if attempt >= self.max_retries {
            return false;
        }
        err.category().is_retryable()
    }
}

/// Extracts numeric Retry-After seconds from HTTP headers, clamped safely.
pub fn parse_retry_after_header(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(secs) = raw.parse::<u64>() {
        return Some(Duration::from_secs(secs.min(60)));
    }
    None
}

/// Executes an idempotent async provider operation with bounded exponential backoff
/// and immediate cancellation responsiveness. Never retries non-retryable or cancelled errors.
pub async fn execute_with_retry<T, F, Fut>(
    policy: RetryPolicy,
    cancel: &mut CancelToken,
    mut op: F,
) -> Result<T, ProviderError>
where
    F: FnMut(u32) -> Fut,
    Fut: std::future::Future<Output = Result<T, (ProviderError, Option<Duration>)>>,
{
    let mut attempt = 0u32;
    loop {
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        match op(attempt).await {
            Ok(val) => return Ok(val),
            Err((err, retry_after)) => {
                if !policy.should_retry(attempt, &err) {
                    return Err(err);
                }
                let delay = policy.compute_delay(attempt, retry_after);
                attempt += 1;
                tokio::select! {
                    _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                    _ = tokio::time::sleep(delay) => {}
                }
            }
        }
    }
}

/// Guarantees at most ONE terminal streaming event (`completed` | `cancelled` | `error`)
/// across duplicate `[DONE]` / `message_stop` / EOF / cancellation paths.
pub struct StreamGuard {
    request_id: String,
    provider: ProviderId,
    on_event: StreamCallback,
    started: bool,
    terminal_emitted: bool,
    emitted_delta: bool,
    chunk_count: u64,
}

impl StreamGuard {
    pub fn new(request_id: String, provider: ProviderId, on_event: StreamCallback) -> Self {
        Self {
            request_id,
            provider,
            on_event,
            started: false,
            terminal_emitted: false,
            emitted_delta: false,
            chunk_count: 0,
        }
    }

    pub fn has_emitted_delta(&self) -> bool {
        self.emitted_delta
    }

    pub fn has_terminal(&self) -> bool {
        self.terminal_emitted
    }

    pub fn chunk_count(&self) -> u64 {
        self.chunk_count
    }

    pub fn emit_started(&mut self, model: &str, routed_via: Option<String>) {
        if self.started || self.terminal_emitted {
            return;
        }
        self.started = true;
        (self.on_event)(StreamEventPayload {
            request_id: self.request_id.clone(),
            provider: self.provider,
            model: model.to_string(),
            delta: String::new(),
            routed_via,
            status: "started".to_string(),
            error: None,
            finish_reason: None,
            citations: None,
        });
    }

    pub fn emit_delta(
        &mut self,
        model: &str,
        delta: String,
        routed_via: Option<String>,
        citations: Option<Vec<String>>,
    ) {
        if self.terminal_emitted || delta.is_empty() {
            return;
        }
        self.emitted_delta = true;
        self.chunk_count += 1;
        (self.on_event)(StreamEventPayload {
            request_id: self.request_id.clone(),
            provider: self.provider,
            model: model.to_string(),
            delta,
            routed_via,
            status: "delta".to_string(),
            error: None,
            finish_reason: None,
            citations,
        });
    }

    pub fn emit_completed(
        &mut self,
        model: &str,
        routed_via: Option<String>,
        finish_reason: Option<String>,
        citations: Option<Vec<String>>,
    ) {
        if self.terminal_emitted {
            return;
        }
        self.terminal_emitted = true;
        (self.on_event)(StreamEventPayload {
            request_id: self.request_id.clone(),
            provider: self.provider,
            model: model.to_string(),
            delta: String::new(),
            routed_via,
            status: "completed".to_string(),
            error: None,
            finish_reason,
            citations,
        });
    }

    pub fn emit_error(&mut self, model: &str, err: ProviderError) -> ProviderError {
        if !self.terminal_emitted {
            self.terminal_emitted = true;
            let status = if matches!(err, ProviderError::Cancelled) {
                "cancelled"
            } else {
                "error"
            };
            (self.on_event)(StreamEventPayload {
                request_id: self.request_id.clone(),
                provider: self.provider,
                model: model.to_string(),
                delta: String::new(),
                routed_via: None,
                status: status.to_string(),
                error: Some(err.to_string()),
                finish_reason: None,
                citations: None,
            });
        }
        err
    }
}

/// Validates optional requested features against verified provider capabilities.
/// Text-only chat is always allowed; unsupported explicit requests fail loudly
/// instead of silently stripping user-requested capabilities.
pub fn validate_request_capabilities(
    info: &ProviderInfo,
    request: &CompletionRequest,
) -> Result<(), ProviderError> {
    if request.requires_vision == Some(true) && info.capabilities.vision == "unsupported" {
        return Err(ProviderError::InvalidConfig(format!(
            "{} does not support vision inputs.",
            info.name
        )));
    }
    if request.requires_tools == Some(true) && info.capabilities.tool_calling == "unsupported" {
        return Err(ProviderError::InvalidConfig(format!(
            "{} does not support tool/function calling.",
            info.name
        )));
    }
    if request.requires_structured_output == Some(true)
        && info.capabilities.structured_output == "unsupported"
    {
        return Err(ProviderError::InvalidConfig(format!(
            "{} does not support structured JSON output.",
            info.name
        )));
    }
    if request.requires_web_search == Some(true) && !info.capabilities.citations_web_search {
        return Err(ProviderError::InvalidConfig(format!(
            "{} does not support built-in web search and citations.",
            info.name
        )));
    }
    Ok(())
}

/// Provider availability state derived strictly from real request outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAvailability {
    Unknown,
    Healthy,
    Degraded,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderHealthSnapshot {
    pub provider: ProviderId,
    pub availability: ProviderAvailability,
    pub last_success_ms: Option<u64>,
    pub last_failure_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub last_latency_ms: Option<u64>,
    pub last_error_category: Option<ErrorCategory>,
    pub last_error_message: Option<String>,
    pub total_requests: u64,
    pub total_failures: u64,
}

impl ProviderHealthSnapshot {
    pub fn unknown(provider: ProviderId) -> Self {
        Self {
            provider,
            availability: ProviderAvailability::Unknown,
            last_success_ms: None,
            last_failure_ms: None,
            consecutive_failures: 0,
            last_latency_ms: None,
            last_error_category: None,
            last_error_message: None,
            total_requests: 0,
            total_failures: 0,
        }
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Lightweight, lock-protected health monitor recording real request outcomes
/// without storing API keys, prompts, transcripts, or running background polling.
#[derive(Clone, Default)]
pub struct ProviderHealthMonitor {
    inner: Arc<Mutex<HashMap<ProviderId, ProviderHealthSnapshot>>>,
}

impl ProviderHealthMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_success(&self, provider: ProviderId, latency_ms: u64) {
        if let Ok(mut map) = self.inner.lock() {
            let entry = map
                .entry(provider)
                .or_insert_with(|| ProviderHealthSnapshot::unknown(provider));
            entry.availability = ProviderAvailability::Healthy;
            entry.last_success_ms = Some(now_epoch_ms());
            entry.consecutive_failures = 0;
            entry.last_latency_ms = Some(latency_ms);
            entry.last_error_category = None;
            entry.last_error_message = None;
            entry.total_requests = entry.total_requests.saturating_add(1);
        }
    }

    pub fn record_failure(&self, provider: ProviderId, err: &ProviderError) {
        let category = err.category();
        // User cancellations are intentional actions, not provider outages.
        if matches!(category, ErrorCategory::UserCancellation) {
            return;
        }
        if let Ok(mut map) = self.inner.lock() {
            let entry = map
                .entry(provider)
                .or_insert_with(|| ProviderHealthSnapshot::unknown(provider));
            entry.last_failure_ms = Some(now_epoch_ms());
            entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
            entry.last_error_category = Some(category);
            entry.last_error_message = Some(sanitize_error_text(&err.to_string(), None));
            entry.total_requests = entry.total_requests.saturating_add(1);
            entry.total_failures = entry.total_failures.saturating_add(1);
            entry.availability = match category {
                ErrorCategory::ProviderUnavailable | ErrorCategory::NetworkFailure => {
                    if entry.consecutive_failures >= 2 {
                        ProviderAvailability::Unavailable
                    } else {
                        ProviderAvailability::Degraded
                    }
                }
                _ => {
                    if entry.consecutive_failures >= 3 {
                        ProviderAvailability::Unavailable
                    } else {
                        ProviderAvailability::Degraded
                    }
                }
            };
        }
    }

    pub fn snapshot(&self, provider: ProviderId) -> ProviderHealthSnapshot {
        self.inner
            .lock()
            .ok()
            .and_then(|map| map.get(&provider).cloned())
            .unwrap_or_else(|| ProviderHealthSnapshot::unknown(provider))
    }

    pub fn all_snapshots(&self) -> Vec<ProviderHealthSnapshot> {
        let Ok(map) = self.inner.lock() else {
            return Vec::new();
        };
        let mut out: Vec<ProviderHealthSnapshot> = map.values().cloned().collect();
        out.sort_by_key(|s| s.provider.to_string());
        out
    }

    pub fn reset(&self, provider: Option<ProviderId>) {
        if let Ok(mut map) = self.inner.lock() {
            match provider {
                Some(id) => {
                    map.remove(&id);
                }
                None => map.clear(),
            }
        }
    }
}
