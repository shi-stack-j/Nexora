use super::freellmapi::{
    FreeLlmApiProvider, SseLineResult, build_auth_headers, parse_completion_response,
    parse_sse_line, redact_secret,
};
use super::manager::IntelligenceState;
use super::provider::{LlmProvider, cancellation_pair};
use super::types::{
    ChatMessage, ChatRole, CompletionRequest, ProviderConfig, ProviderError, ProviderId,
    StreamEventPayload,
};
use reqwest::header::AUTHORIZATION;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_server<F, Fut>(handler: F) -> String
where
    F: FnOnce(tokio::net::TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            handler(stream).await;
        }
    });
    format!("http://127.0.0.1:{}/v1", addr.port())
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> String {
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).await.unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).to_string()
}

fn base_config(base_url: String) -> ProviderConfig {
    ProviderConfig {
        provider: ProviderId::FreeLlmApi,
        base_url,
        model: "auto".to_string(),
        api_key: Some("test-secret-key-123".to_string()),
        timeout_secs: Some(5),
    }
}

fn sample_request(id: Option<&str>) -> CompletionRequest {
    CompletionRequest {
        request_id: id.map(str::to_string),
        messages: vec![ChatMessage {
            role: ChatRole::User,
            content: "Hello FreeLLMAPI".to_string(),
        }],
        system_prompt: Some("You are concise.".to_string()),
        model_override: None,
        temperature: Some(0.2),
        max_tokens: Some(64),
        use_profile_context: None,
        context_mode: None,
        requires_vision: None,
        requires_tools: None,
        requires_structured_output: None,
        requires_web_search: None,
    }
}

#[test]
fn test_provider_config_validation_and_redaction() {
    let mut cfg = base_config("http://localhost:3001/".to_string());
    assert!(cfg.validate(true).is_ok());
    assert_eq!(
        cfg.normalized_base_url().unwrap(),
        "http://localhost:3001/v1"
    );

    // Debug output must never expose the raw API key.
    let debug = format!("{:?}", cfg);
    assert!(!debug.contains("test-secret-key-123"));
    assert!(debug.contains("[REDACTED]"));

    cfg.base_url = "ftp://invalid.host".to_string();
    assert!(matches!(
        cfg.validate(true),
        Err(ProviderError::InvalidConfig(_))
    ));

    cfg.base_url = "http://localhost:3001/v1".to_string();
    cfg.model = "   ".to_string();
    assert!(matches!(
        cfg.validate(true),
        Err(ProviderError::InvalidConfig(_))
    ));

    cfg.model = "auto".to_string();
    cfg.api_key = Some("   ".to_string());
    assert!(matches!(
        cfg.validate(true),
        Err(ProviderError::InvalidConfig(_))
    ));

    cfg.api_key = Some("bad\nkey".to_string());
    assert!(matches!(
        cfg.validate(true),
        Err(ProviderError::InvalidConfig(_))
    ));
}

#[test]
fn test_auth_header_construction_and_secret_redaction() {
    let headers = build_auth_headers(Some("freellmapi-abc"), true).unwrap();
    let auth = headers.get(AUTHORIZATION).unwrap();
    assert!(auth.is_sensitive());
    assert_eq!(auth.to_str().unwrap(), "Bearer freellmapi-abc");
    assert!(headers.get("content-type").is_some());

    assert!(matches!(
        build_auth_headers(None, false),
        Err(ProviderError::InvalidConfig(_))
    ));
    assert!(matches!(
        build_auth_headers(Some("bad\r\nheader"), false),
        Err(ProviderError::InvalidConfig(_))
    ));

    let sanitized = redact_secret("failed using key secret-xyz here", Some("secret-xyz"));
    assert!(!sanitized.contains("secret-xyz"));
    assert!(sanitized.contains("[REDACTED]"));
}

#[test]
fn test_request_serialization_and_response_parsing() {
    let cfg = base_config("http://localhost:3001/v1".to_string());
    let req = sample_request(Some("req-1"));
    let body = FreeLlmApiProvider::build_chat_body(&cfg, &req, true).unwrap();
    let json = serde_json::to_value(&body).unwrap();

    assert_eq!(json["model"], "auto");
    assert_eq!(json["stream"], true);
    assert!((json["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-5);
    assert_eq!(json["max_tokens"], 64);
    assert_eq!(json["messages"].as_array().unwrap().len(), 2);
    assert_eq!(json["messages"][0]["role"], "system");
    assert_eq!(json["messages"][1]["role"], "user");

    let ok_json = r#"{"model":"gemini-2.5-flash","choices":[{"message":{"role":"assistant","content":"Hi there"},"finish_reason":"stop"}]}"#;
    let parsed = parse_completion_response(
        "req-1",
        "auto",
        Some("gemini/2.5-flash".to_string()),
        ok_json,
    )
    .unwrap();
    assert_eq!(parsed.content, "Hi there");
    assert_eq!(parsed.model, "gemini-2.5-flash");
    assert_eq!(parsed.routed_via.as_deref(), Some("gemini/2.5-flash"));
    assert_eq!(parsed.finish_reason.as_deref(), Some("stop"));

    assert!(matches!(
        parse_completion_response("req-1", "auto", None, "not json"),
        Err(ProviderError::MalformedResponse(_))
    ));
    assert!(matches!(
        parse_completion_response("req-1", "auto", None, r#"{"choices":[]}"#),
        Err(ProviderError::MalformedResponse(_))
    ));

    assert!(matches!(
        parse_sse_line(": keepalive"),
        Ok(SseLineResult::Ignore)
    ));
    assert!(matches!(
        parse_sse_line("data: [DONE]"),
        Ok(SseLineResult::Done)
    ));
    assert!(matches!(
        parse_sse_line("data: {bad"),
        Err(ProviderError::MalformedResponse(_))
    ));
}

#[tokio::test]
async fn test_mock_test_connection_and_non_streaming_completion() {
    let models_url = spawn_mock_server(|mut stream| async move {
        let req = read_http_request(&mut stream).await;
        assert!(req.contains("GET /v1/models"));
        assert!(req.to_ascii_lowercase().contains("authorization: bearer test-secret-key-123"));
        let body = r#"{"data":[{"id":"auto"},{"id":"gemini-2.5-flash"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let provider = FreeLlmApiProvider::new();
    let (_, token) = cancellation_pair();
    let test_res = provider
        .test_connection(&base_config(models_url), token)
        .await
        .unwrap();
    assert!(test_res.ok);
    assert_eq!(test_res.available_models, vec!["auto", "gemini-2.5-flash"]);

    let chat_url = spawn_mock_server(|mut stream| async move {
        let req = read_http_request(&mut stream).await;
        assert!(req.contains("POST /v1/chat/completions"));
        assert!(req.contains("\"stream\":false"));
        let body = r#"{"model":"llama-3.3-70b","choices":[{"message":{"role":"assistant","content":"Mock reply"},"finish_reason":"stop"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Routed-Via: groq/llama-3.3-70b\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let (_, token2) = cancellation_pair();
    let completion = provider
        .complete(&base_config(chat_url), &sample_request(Some("c-1")), token2)
        .await
        .unwrap();
    assert_eq!(completion.request_id, "c-1");
    assert_eq!(completion.content, "Mock reply");
    assert_eq!(completion.routed_via.as_deref(), Some("groq/llama-3.3-70b"));
}

#[tokio::test]
async fn test_http_errors_redact_api_key_and_handle_401() {
    let url_401 = spawn_mock_server(|mut stream| async move {
        let _ = read_http_request(&mut stream).await;
        let body = r#"{"error":{"message":"Invalid key test-secret-key-123"}}"#;
        let resp = format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let provider = FreeLlmApiProvider::new();
    let (_, token) = cancellation_pair();
    let err = provider
        .test_connection(&base_config(url_401), token)
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Unauthorized(_)));
    let msg = err.to_string();
    assert!(!msg.contains("test-secret-key-123"));
    assert!(msg.contains("[REDACTED]"));

    let url_500 = spawn_mock_server(|mut stream| async move {
        let _ = read_http_request(&mut stream).await;
        let body = r#"{"error":{"message":"upstream down"}}"#;
        let resp = format!(
            "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let (_, token2) = cancellation_pair();
    let err_500 = provider
        .complete(&base_config(url_500), &sample_request(None), token2)
        .await
        .unwrap_err();
    assert!(matches!(
        err_500,
        ProviderError::HttpStatus { status: 500, .. }
    ));
}

#[tokio::test]
async fn test_request_timeout_returns_timeout_error() {
    let url = spawn_mock_server(|mut stream| async move {
        let _ = read_http_request(&mut stream).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    })
    .await;

    let mut cfg = base_config(url);
    cfg.timeout_secs = Some(1);
    let provider = FreeLlmApiProvider::new();
    let (_, token) = cancellation_pair();
    let err = provider
        .complete(&cfg, &sample_request(None), token)
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Timeout(_)));
}

#[tokio::test]
async fn test_sse_streaming_events_and_chunk_reassembly() {
    let url = spawn_mock_server(|mut stream| async move {
        let _ = read_http_request(&mut stream).await;
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Routed-Via: google/gemini-2.5-flash\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.flush().await;

        // Split one SSE line across two TCP writes to verify line buffering.
        let part1 = b"data: {\"model\":\"gemini-2.5-flash\",\"choices\":[{\"delta\":{\"content\":\"Hel";
        let part2 = b"lo \"}}]}\n\n";
        let part3 = b"data: {\"choices\":[{\"delta\":{\"content\":\"world!\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let _ = stream.write_all(part1).await;
        let _ = stream.flush().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        let _ = stream.write_all(part2).await;
        let _ = stream.write_all(part3).await;
        let _ = stream.flush().await;
    })
    .await;

    let events: Arc<Mutex<Vec<StreamEventPayload>>> = Arc::new(Mutex::new(Vec::new()));
    let events_cb = Arc::clone(&events);
    let on_event = Arc::new(move |ev: StreamEventPayload| {
        events_cb.lock().unwrap().push(ev);
    });

    let provider = FreeLlmApiProvider::new();
    let (_, token) = cancellation_pair();
    let res = provider
        .stream_complete(
            &base_config(url),
            &sample_request(Some("s-1")),
            token,
            on_event,
        )
        .await
        .unwrap();

    assert_eq!(res.content, "Hello world!");
    assert_eq!(res.routed_via.as_deref(), Some("google/gemini-2.5-flash"));
    assert_eq!(res.finish_reason.as_deref(), Some("stop"));

    let recorded = events.lock().unwrap();
    let statuses: Vec<&str> = recorded.iter().map(|e| e.status.as_str()).collect();
    assert_eq!(statuses, vec!["started", "delta", "delta", "completed"]);
    assert_eq!(recorded[1].delta, "Hello ");
    assert_eq!(recorded[2].delta, "world!");
    assert!(recorded.iter().all(|e| e.request_id == "s-1"));
}

#[tokio::test]
async fn test_mid_stream_cancellation_emits_cancelled() {
    let url = spawn_mock_server(|mut stream| async move {
        let _ = read_http_request(&mut stream).await;
        let head =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes()).await;
        let first = b"data: {\"choices\":[{\"delta\":{\"content\":\"Start\"}}]}\n\n";
        let _ = stream.write_all(first).await;
        let _ = stream.flush().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    })
    .await;

    let (cancel_handle, cancel_token) = cancellation_pair();
    let events: Arc<Mutex<Vec<StreamEventPayload>>> = Arc::new(Mutex::new(Vec::new()));
    let events_cb = Arc::clone(&events);
    let cancel_after_first = cancel_handle.clone();
    let on_event = Arc::new(move |ev: StreamEventPayload| {
        if ev.status == "delta" {
            cancel_after_first.cancel();
        }
        events_cb.lock().unwrap().push(ev);
    });

    let provider = FreeLlmApiProvider::new();
    let err = provider
        .stream_complete(
            &base_config(url),
            &sample_request(Some("cancel-1")),
            cancel_token,
            on_event,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Cancelled));

    let recorded = events.lock().unwrap();
    assert_eq!(recorded.last().unwrap().status, "cancelled");
}

#[test]
fn test_concurrent_request_isolation_and_provider_registry() {
    let state = IntelligenceState::new();
    assert!(state.provider_for(ProviderId::FreeLlmApi).is_ok());
    assert!(state.provider_for(ProviderId::OpenAi).is_ok());
    assert!(state.provider_for(ProviderId::Groq).is_ok());
    assert!(state.provider_for(ProviderId::OpenRouter).is_ok());
    assert!(state.provider_for(ProviderId::Ollama).is_ok());
    assert!(matches!(
        state.provider_for(ProviderId::OpenAiCompatible),
        Err(ProviderError::UnsupportedProvider(
            ProviderId::OpenAiCompatible
        ))
    ));

    let (id1, tok1, guard1) = state.register_request(None).unwrap();
    let (id2, tok2, guard2) = state.register_request(None).unwrap();
    assert_ne!(id1, id2);
    assert_eq!(state.active_request_count(), 2);

    // Duplicate ID rejected.
    assert!(matches!(
        state.register_request(Some(&id1)),
        Err(ProviderError::InvalidConfig(_))
    ));

    // Cancelling request 1 must not affect request 2.
    assert!(state.cancel_request(&id1).unwrap());
    assert!(tok1.is_cancelled());
    assert!(!tok2.is_cancelled());

    drop(guard1);
    assert_eq!(state.active_request_count(), 1);
    drop(guard2);
    assert_eq!(state.active_request_count(), 0);
}
