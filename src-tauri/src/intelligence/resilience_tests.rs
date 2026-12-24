use super::manager::IntelligenceState;
use super::provider::cancellation_pair;
use super::resilience::{
    ErrorCategory, ProviderAvailability, ProviderHealthMonitor, RetryPolicy, StreamGuard,
    TimeoutPolicy, classify_http_error, execute_with_retry, parse_retry_after_header,
    sanitize_error_text, shared_http_client, validate_request_capabilities,
};
use super::types::{
    ChatMessage, ChatRole, CompletionRequest, ProviderError, ProviderId, StreamEventPayload,
};
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn basic_request() -> CompletionRequest {
    CompletionRequest {
        request_id: Some("res-test".into()),
        messages: vec![ChatMessage {
            role: ChatRole::User,
            content: "Hello".into(),
        }],
        system_prompt: None,
        model_override: None,
        temperature: None,
        max_tokens: Some(32),
        use_profile_context: Some(false),
        context_mode: None,
        requires_vision: None,
        requires_tools: None,
        requires_structured_output: None,
        requires_web_search: None,
    }
}

#[test]
fn test_error_classification_covers_all_categories() {
    assert_eq!(
        classify_http_error(StatusCode::UNAUTHORIZED, "Invalid API key provided"),
        ErrorCategory::InvalidApiKey
    );
    assert_eq!(
        classify_http_error(StatusCode::UNAUTHORIZED, "Missing authorization"),
        ErrorCategory::AuthenticationFailure
    );
    assert_eq!(
        classify_http_error(StatusCode::PAYMENT_REQUIRED, "Payment required"),
        ErrorCategory::InsufficientQuota
    );
    assert_eq!(
        classify_http_error(StatusCode::FORBIDDEN, "Quota exceeded for project"),
        ErrorCategory::InsufficientQuota
    );
    assert_eq!(
        classify_http_error(StatusCode::FORBIDDEN, "Access denied"),
        ErrorCategory::AuthenticationFailure
    );
    assert_eq!(
        classify_http_error(StatusCode::NOT_FOUND, "The model 'foo' does not exist"),
        ErrorCategory::ModelNotFound
    );
    assert_eq!(
        classify_http_error(StatusCode::REQUEST_TIMEOUT, "Timed out"),
        ErrorCategory::RequestTimeout
    );
    assert_eq!(
        classify_http_error(StatusCode::TOO_MANY_REQUESTS, "Rate limit reached"),
        ErrorCategory::RateLimitExceeded
    );
    assert_eq!(
        classify_http_error(
            StatusCode::TOO_MANY_REQUESTS,
            "You exceeded your current quota, please check billing"
        ),
        ErrorCategory::InsufficientQuota
    );
    assert_eq!(
        classify_http_error(StatusCode::BAD_REQUEST, "maximum context length is 8192"),
        ErrorCategory::ContextLengthExceeded
    );
    assert_eq!(
        classify_http_error(StatusCode::BAD_REQUEST, "Invalid temperature"),
        ErrorCategory::InvalidRequest
    );
    assert_eq!(
        classify_http_error(StatusCode::INTERNAL_SERVER_ERROR, "boom"),
        ErrorCategory::ServerError
    );
    assert_eq!(
        classify_http_error(StatusCode::SERVICE_UNAVAILABLE, "overloaded"),
        ErrorCategory::ProviderUnavailable
    );
    assert_eq!(
        ProviderError::Network("reset".into()).category(),
        ErrorCategory::NetworkFailure
    );
    assert_eq!(
        ProviderError::Timeout("Timed out connecting".into()).category(),
        ErrorCategory::ConnectionTimeout
    );
    assert_eq!(
        ProviderError::MalformedResponse("Invalid SSE chunk".into()).category(),
        ErrorCategory::StreamingFailure
    );
    assert_eq!(
        ProviderError::Cancelled.category(),
        ErrorCategory::UserCancellation
    );
    assert_eq!(
        ProviderError::MalformedResponse("weird json".into()).category(),
        ErrorCategory::UnknownProviderError
    );
}

#[test]
fn test_sanitize_error_text_redacts_keys_and_auth_headers() {
    let raw = "Failed with sk-secret-123, Bearer eyJhbGciOiJIUzI1NiJ9, x-api-key: ant-xyz, x-goog-api-key: AIza999";
    let clean = sanitize_error_text(raw, Some("sk-secret-123"));
    assert!(!clean.contains("sk-secret-123"));
    assert!(!clean.contains("eyJhbGciOiJIUzI1NiJ9"));
    assert!(!clean.contains("ant-xyz"));
    assert!(!clean.contains("AIza999"));
    assert!(clean.contains("[REDACTED]"));
}

#[test]
fn test_timeout_policy_and_shared_client_reuse() {
    let policy = TimeoutPolicy::from_request_secs(30);
    assert_eq!(policy.connect_timeout, Duration::from_secs(15));
    assert_eq!(policy.request_timeout, Duration::from_secs(30));
    assert_eq!(policy.stream_inactivity_timeout, Duration::from_secs(45));
    assert_eq!(policy.overall_deadline, Duration::from_secs(120));

    let c1 = shared_http_client().unwrap();
    let c2 = shared_http_client().unwrap();
    assert!(std::ptr::eq(c1, c2));
}

#[test]
fn test_retry_policy_backoff_and_retry_after() {
    let policy = RetryPolicy::default();
    let d0 = policy.compute_delay(0, None);
    let d1 = policy.compute_delay(1, None);
    assert!(d0 > Duration::ZERO);
    assert!(d1 >= d0);

    let mut headers = HeaderMap::new();
    headers.insert(RETRY_AFTER, HeaderValue::from_static("3"));
    let ra = parse_retry_after_header(&headers);
    assert_eq!(ra, Some(Duration::from_secs(3)));
    assert_eq!(policy.compute_delay(0, ra), Duration::from_secs(3));
    // Capped at max_delay
    assert_eq!(
        policy.compute_delay(0, Some(Duration::from_secs(120))),
        policy.max_delay
    );

    // Retryability
    assert!(policy.should_retry(
        0,
        &ProviderError::HttpStatus {
            status: 503,
            message: "down".into()
        }
    ));
    assert!(!policy.should_retry(0, &ProviderError::Unauthorized("invalid key".into())));
    assert!(!policy.should_retry(0, &ProviderError::Cancelled));
    assert!(!policy.should_retry(
        0,
        &ProviderError::HttpStatus {
            status: 400,
            message: "bad".into()
        }
    ));
    assert!(!policy.should_retry(
        2,
        &ProviderError::HttpStatus {
            status: 503,
            message: "down".into()
        }
    ));
}

#[tokio::test]
async fn test_execute_with_retry_handles_transient_non_retryable_and_cancel() {
    let policy = RetryPolicy {
        max_retries: 2,
        base_delay: Duration::from_millis(5),
        max_delay: Duration::from_millis(20),
        jitter_ratio: 0.0,
    };

    // Transient failures recover on attempt 2.
    let attempts = Arc::new(AtomicU32::new(0));
    let att_clone = Arc::clone(&attempts);
    let (_, mut tok) = cancellation_pair();
    let res = execute_with_retry(policy, &mut tok, |_| {
        let a = att_clone.fetch_add(1, Ordering::SeqCst);
        async move {
            if a < 2 {
                Err((ProviderError::Network("blip".into()), None))
            } else {
                Ok("ok")
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(res, "ok");
    assert_eq!(attempts.load(Ordering::SeqCst), 3);

    // Non-retryable error stops immediately on attempt 0.
    let nr_attempts = Arc::new(AtomicU32::new(0));
    let nr_clone = Arc::clone(&nr_attempts);
    let (_, mut tok2) = cancellation_pair();
    let err = execute_with_retry(policy, &mut tok2, |_| {
        nr_clone.fetch_add(1, Ordering::SeqCst);
        async { Err::<&str, _>((ProviderError::Unauthorized("bad api key".into()), None)) }
    })
    .await
    .unwrap_err();
    assert!(matches!(err, ProviderError::Unauthorized(_)));
    assert_eq!(nr_attempts.load(Ordering::SeqCst), 1);

    // Pre-cancelled token exits immediately without invoking op.
    let c_attempts = Arc::new(AtomicU32::new(0));
    let c_clone = Arc::clone(&c_attempts);
    let (handle, mut tok3) = cancellation_pair();
    handle.cancel();
    let err = execute_with_retry(policy, &mut tok3, |_| {
        c_clone.fetch_add(1, Ordering::SeqCst);
        async { Ok::<&str, _>("nope") }
    })
    .await
    .unwrap_err();
    assert!(matches!(err, ProviderError::Cancelled));
    assert_eq!(c_attempts.load(Ordering::SeqCst), 0);
}

#[test]
fn test_stream_guard_prevents_duplicate_terminal_events() {
    let events = Arc::new(Mutex::new(Vec::<StreamEventPayload>::new()));
    let ev_clone = Arc::clone(&events);
    let mut guard = StreamGuard::new(
        "sg-1".into(),
        ProviderId::OpenAi,
        Arc::new(move |e| ev_clone.lock().unwrap().push(e)),
    );

    guard.emit_started("gpt", None);
    guard.emit_started("gpt", None); // duplicate ignored
    guard.emit_delta("gpt", String::new(), None, None); // empty ignored
    guard.emit_delta("gpt", "Hello".into(), None, None);
    guard.emit_completed("gpt", None, Some("stop".into()), None);
    guard.emit_completed("gpt", None, Some("stop".into()), None); // duplicate ignored
    let _ = guard.emit_error("gpt", ProviderError::Network("late".into())); // suppressed after terminal

    let captured = events.lock().unwrap();
    let statuses: Vec<&str> = captured.iter().map(|e| e.status.as_str()).collect();
    assert_eq!(statuses, vec!["started", "delta", "completed"]);
    assert!(guard.has_emitted_delta());
    assert!(guard.has_terminal());
    assert_eq!(guard.chunk_count(), 1);
}

#[test]
fn test_provider_health_monitor_lifecycle_and_reset() {
    let monitor = ProviderHealthMonitor::new();
    let initial = monitor.snapshot(ProviderId::Gemini);
    assert_eq!(initial.availability, ProviderAvailability::Unknown);

    // First failure -> Degraded
    monitor.record_failure(ProviderId::Gemini, &ProviderError::Network("down".into()));
    let s1 = monitor.snapshot(ProviderId::Gemini);
    assert_eq!(s1.availability, ProviderAvailability::Degraded);
    assert_eq!(s1.consecutive_failures, 1);

    // User cancellation must NOT degrade health
    monitor.record_failure(ProviderId::Gemini, &ProviderError::Cancelled);
    assert_eq!(monitor.snapshot(ProviderId::Gemini).consecutive_failures, 1);

    // Second consecutive network failure -> Unavailable
    monitor.record_failure(ProviderId::Gemini, &ProviderError::Network("down".into()));
    assert_eq!(
        monitor.snapshot(ProviderId::Gemini).availability,
        ProviderAvailability::Unavailable
    );

    // Recovery after success
    monitor.record_success(ProviderId::Gemini, 142);
    let rec = monitor.snapshot(ProviderId::Gemini);
    assert_eq!(rec.availability, ProviderAvailability::Healthy);
    assert_eq!(rec.consecutive_failures, 0);
    assert_eq!(rec.last_latency_ms, Some(142));
    assert!(rec.last_error_category.is_none());

    // Reset restores Unknown
    monitor.reset(Some(ProviderId::Gemini));
    assert_eq!(
        monitor.snapshot(ProviderId::Gemini).availability,
        ProviderAvailability::Unknown
    );
}

#[test]
fn test_model_capability_validation_fails_loudly_on_unsupported_features() {
    let perplexity = IntelligenceState::provider_info(ProviderId::Perplexity).unwrap();
    let mut vision_req = basic_request();
    vision_req.requires_vision = Some(true);
    assert!(validate_request_capabilities(&perplexity, &vision_req).is_err());

    let mut tools_req = basic_request();
    tools_req.requires_tools = Some(true);
    assert!(validate_request_capabilities(&perplexity, &tools_req).is_err());

    let mut web_req = basic_request();
    web_req.requires_web_search = Some(true);
    assert!(validate_request_capabilities(&perplexity, &web_req).is_ok());

    let deepseek = IntelligenceState::provider_info(ProviderId::DeepSeek).unwrap();
    let mut ds_web = basic_request();
    ds_web.requires_web_search = Some(true);
    assert!(validate_request_capabilities(&deepseek, &ds_web).is_err());

    // Text-only requests always pass.
    assert!(validate_request_capabilities(&perplexity, &basic_request()).is_ok());
    assert!(validate_request_capabilities(&deepseek, &basic_request()).is_ok());
}

// Opt-in live connectivity test (skipped in normal test runs).
// Run explicitly with: `cargo test --lib live_ -- --ignored`
#[tokio::test]
#[ignore = "Optional live API test; requires GEMINI_API_KEY env var"]
async fn live_gemini_discovery_opt_in() {
    let Ok(key) = std::env::var("GEMINI_API_KEY") else {
        return;
    };
    let state = IntelligenceState::new();
    let cfg = super::types::ProviderConfig {
        provider: ProviderId::Gemini,
        base_url: super::types::DEFAULT_GEMINI_BASE_URL.into(),
        model: String::new(),
        api_key: Some(key),
        timeout_secs: Some(15),
    };
    let (_, tok) = cancellation_pair();
    let res = state
        .provider_for(ProviderId::Gemini)
        .unwrap()
        .test_connection(&cfg, tok)
        .await
        .unwrap();
    assert!(res.ok);
    assert!(!res.available_models.is_empty());
}
