use super::manager::IntelligenceState;
use super::ollama::{OllamaProvider, parse_ollama_stream_line, parse_ollama_tags};
use super::provider::{LlmProvider, cancellation_pair};
use super::types::{
    ChatMessage, ChatRole, CompletionRequest, DEFAULT_GROQ_BASE_URL, DEFAULT_OLLAMA_BASE_URL,
    DEFAULT_OPENAI_BASE_URL, DEFAULT_OPENROUTER_BASE_URL, ProviderConfig, ProviderError,
    ProviderId, StreamEventPayload,
};
use crate::storage::credentials::{CredentialError, CredentialStore, SecretString};
use crate::storage::settings::{AppSettings, SettingsStore};
use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_http<F, Fut>(handler: F) -> String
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
    format!("http://127.0.0.1:{}", addr.port())
}

async fn read_req(stream: &mut tokio::net::TcpStream) -> String {
    let mut buf = vec![0u8; 8192];
    let n = stream.read(&mut buf).await.unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).to_string()
}

fn req(content: &str) -> CompletionRequest {
    CompletionRequest {
        request_id: Some("req-test".to_string()),
        messages: vec![ChatMessage {
            role: ChatRole::User,
            content: content.to_string(),
        }],
        system_prompt: Some("Be helpful.".to_string()),
        model_override: None,
        temperature: Some(0.3),
        max_tokens: Some(128),
        use_profile_context: Some(false),
        context_mode: None,
        requires_vision: None,
        requires_tools: None,
        requires_structured_output: None,
        requires_web_search: None,
    }
}

struct MockVault(Mutex<HashMap<String, String>>);
impl MockVault {
    fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }
}
impl CredentialStore for MockVault {
    fn backend_name(&self) -> &'static str {
        "Mock Vault"
    }
    fn is_available(&self) -> bool {
        true
    }
    fn set_target(&self, target: &str, secret: &str) -> Result<(), CredentialError> {
        self.0
            .lock()
            .unwrap()
            .insert(target.to_string(), secret.to_string());
        Ok(())
    }
    fn get_target(&self, target: &str) -> Result<Option<SecretString>, CredentialError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(target)
            .cloned()
            .map(SecretString::new))
    }
    fn delete_target(&self, target: &str) -> Result<bool, CredentialError> {
        Ok(self.0.lock().unwrap().remove(target).is_some())
    }
}

#[test]
fn test_all_four_providers_and_freellmapi_registered() {
    let state = IntelligenceState::new();
    let infos = IntelligenceState::supported_providers();
    for (id, expected_url, needs_key) in [
        (ProviderId::FreeLlmApi, "http://localhost:3001/v1", true),
        (ProviderId::OpenAi, DEFAULT_OPENAI_BASE_URL, true),
        (ProviderId::Groq, DEFAULT_GROQ_BASE_URL, true),
        (ProviderId::OpenRouter, DEFAULT_OPENROUTER_BASE_URL, true),
        (ProviderId::Ollama, DEFAULT_OLLAMA_BASE_URL, false),
    ] {
        let info = infos.iter().find(|p| p.id == id).unwrap();
        assert!(info.implemented, "{:?} should be implemented", id);
        assert_eq!(info.default_base_url, expected_url);
        assert_eq!(info.requires_api_key, needs_key);
        assert!(state.provider_for(id).is_ok());
    }
    assert!(matches!(
        state.provider_for(ProviderId::OpenAiCompatible),
        Err(ProviderError::UnsupportedProvider(
            ProviderId::OpenAiCompatible
        ))
    ));
}

#[test]
fn test_config_validation_and_ollama_normalization() {
    let ollama_cfg = ProviderConfig {
        provider: ProviderId::Ollama,
        base_url: "http://127.0.0.1:11434/api/".to_string(),
        model: "qwen2.5:7b".to_string(),
        api_key: None,
        timeout_secs: Some(10),
    };
    assert_eq!(
        ollama_cfg.normalized_base_url().unwrap(),
        "http://127.0.0.1:11434"
    );
    assert!(ollama_cfg.validate(false).is_ok());

    let openai_missing_key = ProviderConfig {
        provider: ProviderId::OpenAi,
        base_url: DEFAULT_OPENAI_BASE_URL.to_string(),
        model: "test-model".to_string(),
        api_key: None,
        timeout_secs: Some(10),
    };
    assert!(matches!(
        openai_missing_key.validate(true),
        Err(ProviderError::InvalidConfig(_))
    ));
}

#[tokio::test]
async fn test_openai_groq_openrouter_models_auth_no_attribution_and_rate_limits() {
    let state = IntelligenceState::new();
    let cases = [
        (ProviderId::OpenAi, "sk-openai-secret"),
        (ProviderId::Groq, "gsk-groq-secret"),
        (ProviderId::OpenRouter, "sk-or-secret"),
    ];

    for (provider_id, secret) in cases {
        let seen_req = Arc::new(Mutex::new(String::new()));
        let seen_clone = Arc::clone(&seen_req);
        let base = spawn_mock_http(move |mut stream| async move {
            let raw = read_req(&mut stream).await;
            *seen_clone.lock().unwrap() = raw;
            let body = r#"{"data":[{"id":"z-model"},{"id":"a-model"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        })
        .await;

        let provider = state.provider_for(provider_id).unwrap();
        let cfg = ProviderConfig {
            provider: provider_id,
            base_url: format!("{}/v1", base),
            // Empty model allowed during discovery!
            model: String::new(),
            api_key: Some(secret.to_string()),
            timeout_secs: Some(5),
        };
        let (_h, tok) = cancellation_pair();
        let result = provider.test_connection(&cfg, tok).await.unwrap();
        assert!(result.ok);
        assert_eq!(result.available_models, vec!["a-model", "z-model"]);

        let raw = seen_req.lock().unwrap().to_ascii_lowercase();
        assert!(raw.contains(&format!("authorization: bearer {}", secret)));
        // OpenRouter must NEVER receive personal attribution headers
        assert!(!raw.contains("http-referer:"));
        assert!(!raw.contains("x-title:"));
    }

    // 429 rate limit handling + secret redaction
    let base_429 = spawn_mock_http(|mut stream| async move {
        let _ = read_req(&mut stream).await;
        let body = r#"{"error":{"message":"Too many requests for key sk-or-leak"}}"#;
        let resp = format!(
            "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nRetry-After: 12\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;
    let or_provider = state.provider_for(ProviderId::OpenRouter).unwrap();
    let cfg_429 = ProviderConfig {
        provider: ProviderId::OpenRouter,
        base_url: base_429,
        model: "test-model".to_string(),
        api_key: Some("sk-or-leak".to_string()),
        timeout_secs: Some(5),
    };
    let (_h, tok) = cancellation_pair();
    let err = or_provider
        .complete(&cfg_429, &req("hi"), tok)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("429"));
    assert!(msg.contains("rate limit"));
    assert!(msg.contains("Retry after 12s"));
    assert!(!msg.contains("sk-or-leak"));
    assert!(msg.contains("[REDACTED]"));
}

#[tokio::test]
async fn test_openai_compat_sse_streaming_and_cancellation() {
    let state = IntelligenceState::new();
    let base = spawn_mock_http(|mut stream| async move {
        let _ = read_req(&mut stream).await;
        let sse = concat!(
            "data: {\"model\":\"groq-fast\",\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n",
            "data: {\"model\":\"groq-fast\",\"choices\":[{\"delta\":{\"content\":\"Groq!\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{}",
            sse.len(),
            sse
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let provider = state.provider_for(ProviderId::Groq).unwrap();
    let cfg = ProviderConfig {
        provider: ProviderId::Groq,
        base_url: base,
        model: "groq-fast".to_string(),
        api_key: Some("gsk_test".to_string()),
        timeout_secs: Some(5),
    };
    let events = Arc::new(Mutex::new(Vec::<StreamEventPayload>::new()));
    let ev_clone = Arc::clone(&events);
    let (_h, tok) = cancellation_pair();
    let done = provider
        .stream_complete(
            &cfg,
            &req("hi"),
            tok,
            Arc::new(move |ev| ev_clone.lock().unwrap().push(ev)),
        )
        .await
        .unwrap();
    assert_eq!(done.provider, ProviderId::Groq);
    assert_eq!(done.content, "Hello Groq!");
    let list = events.lock().unwrap();
    assert_eq!(list.first().unwrap().status, "started");
    assert_eq!(list.last().unwrap().status, "completed");

    // Immediate cancellation
    let (handle, tok_cancel) = cancellation_pair();
    handle.cancel();
    let cancel_err = provider
        .stream_complete(&cfg, &req("hi"), tok_cancel, Arc::new(|_| {}))
        .await
        .unwrap_err();
    assert!(matches!(cancel_err, ProviderError::Cancelled));
}

#[tokio::test]
async fn test_ollama_discovery_completion_streaming_and_unavailable() {
    let provider = OllamaProvider::new();

    // Unit parse helpers
    let tags =
        parse_ollama_tags(r#"{"models":[{"name":"mistral:latest"},{"name":"llama3.2:3b"}]}"#)
            .unwrap();
    assert_eq!(tags, vec!["llama3.2:3b", "mistral:latest"]);
    assert!(parse_ollama_stream_line(r#"{"error":"model crashed"}"#).is_err());

    // Discovery returns local models without Authorization header
    let seen = Arc::new(Mutex::new(String::new()));
    let seen_c = Arc::clone(&seen);
    let tags_url = spawn_mock_http(move |mut stream| async move {
        *seen_c.lock().unwrap() = read_req(&mut stream).await;
        let body = r#"{"models":[{"name":"phi4:latest"},{"name":"gemma2:2b"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;
    let cfg = ProviderConfig {
        provider: ProviderId::Ollama,
        base_url: tags_url,
        model: String::new(),
        api_key: None,
        timeout_secs: Some(5),
    };
    let (_h, tok) = cancellation_pair();
    let res = provider.test_connection(&cfg, tok).await.unwrap();
    assert!(res.ok);
    assert_eq!(res.available_models, vec!["gemma2:2b", "phi4:latest"]);
    assert!(
        !seen
            .lock()
            .unwrap()
            .to_ascii_lowercase()
            .contains("authorization:")
    );

    // Non-streaming completion
    let chat_url = spawn_mock_http(|mut stream| async move {
        let _ = read_req(&mut stream).await;
        let body = r#"{"model":"gemma2:2b","message":{"role":"assistant","content":"Local reply"},"done":true,"done_reason":"stop"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;
    let chat_cfg = ProviderConfig {
        provider: ProviderId::Ollama,
        base_url: chat_url,
        model: "gemma2:2b".to_string(),
        api_key: None,
        timeout_secs: Some(5),
    };
    let (_h, tok) = cancellation_pair();
    let comp = provider
        .complete(&chat_cfg, &req("hello"), tok)
        .await
        .unwrap();
    assert_eq!(comp.provider, ProviderId::Ollama);
    assert_eq!(comp.content, "Local reply");

    // NDJSON streaming
    let stream_url = spawn_mock_http(|mut stream| async move {
        let _ = read_req(&mut stream).await;
        let ndjson = concat!(
            "{\"model\":\"gemma2:2b\",\"message\":{\"content\":\"Hi \"},\"done\":false}\n",
            "{\"model\":\"gemma2:2b\",\"message\":{\"content\":\"local!\"},\"done\":true,\"done_reason\":\"stop\"}\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\n\r\n{}",
            ndjson.len(),
            ndjson
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;
    let stream_cfg = ProviderConfig {
        provider: ProviderId::Ollama,
        base_url: stream_url,
        model: "gemma2:2b".to_string(),
        api_key: None,
        timeout_secs: Some(5),
    };
    let events = Arc::new(Mutex::new(Vec::<StreamEventPayload>::new()));
    let ev_c = Arc::clone(&events);
    let (_h, tok) = cancellation_pair();
    let s_done = provider
        .stream_complete(
            &stream_cfg,
            &req("hi"),
            tok,
            Arc::new(move |ev| ev_c.lock().unwrap().push(ev)),
        )
        .await
        .unwrap();
    assert_eq!(s_done.content, "Hi local!");
    assert_eq!(events.lock().unwrap().last().unwrap().status, "completed");

    // Ollama unavailable returns clear guidance
    let down_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = down_listener.local_addr().unwrap().port();
    drop(down_listener);
    let dead_cfg = ProviderConfig {
        provider: ProviderId::Ollama,
        base_url: format!("http://127.0.0.1:{}", dead_port),
        model: "gemma2:2b".to_string(),
        api_key: None,
        timeout_secs: Some(2),
    };
    let (_h, tok) = cancellation_pair();
    let err = provider.test_connection(&dead_cfg, tok).await.unwrap_err();
    assert!(err.to_string().contains("ollama serve"));
}

#[test]
fn test_credential_isolation_and_settings_switching_persistence() {
    let vault = MockVault::new();
    vault
        .set_api_key(ProviderId::FreeLlmApi, "free-key")
        .unwrap();
    vault.set_api_key(ProviderId::OpenAi, "openai-key").unwrap();
    vault.set_api_key(ProviderId::Groq, "groq-key").unwrap();
    vault.set_api_key(ProviderId::OpenRouter, "or-key").unwrap();

    assert_eq!(
        vault
            .get_api_key(ProviderId::OpenAi)
            .unwrap()
            .unwrap()
            .expose(),
        "openai-key"
    );
    assert_eq!(
        vault
            .get_api_key(ProviderId::Groq)
            .unwrap()
            .unwrap()
            .expose(),
        "groq-key"
    );
    assert_eq!(
        vault
            .get_api_key(ProviderId::OpenRouter)
            .unwrap()
            .unwrap()
            .expose(),
        "or-key"
    );
    assert!(vault.get_api_key(ProviderId::Ollama).unwrap().is_none());

    vault.delete_api_key(ProviderId::Groq).unwrap();
    assert!(vault.get_api_key(ProviderId::Groq).unwrap().is_none());
    assert!(vault.get_api_key(ProviderId::OpenAi).unwrap().is_some());

    // Settings persistence for switching across all providers without storing secrets
    let dir = std::env::temp_dir().join(format!("copilot-prov-settings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let store = SettingsStore::new(dir.clone());
    let mut settings = AppSettings::default();
    settings.provider = ProviderId::Groq;
    settings.openai_model = "custom-openai-model".into();
    settings.groq_model = "custom-groq-model".into();
    settings.openrouter_model = "custom-or-model".into();
    settings.ollama_model = "local-model".into();
    store.save(settings).unwrap();

    let raw_json = fs::read_to_string(store.path()).unwrap();
    assert!(!raw_json.contains("api_key"));
    assert!(!raw_json.contains("secret"));

    let reloaded = store.load().unwrap().settings;
    assert_eq!(reloaded.provider, ProviderId::Groq);
    assert_eq!(reloaded.openai_model, "custom-openai-model");
    assert_eq!(reloaded.groq_model, "custom-groq-model");
    assert_eq!(reloaded.openrouter_model, "custom-or-model");
    assert_eq!(reloaded.ollama_model, "local-model");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_all_nine_new_providers_registered_with_defaults_and_capabilities() {
    use super::types::{
        DEFAULT_ANTHROPIC_BASE_URL, DEFAULT_CEREBRAS_BASE_URL, DEFAULT_DEEPSEEK_BASE_URL,
        DEFAULT_FIREWORKS_BASE_URL, DEFAULT_GEMINI_BASE_URL, DEFAULT_MISTRAL_BASE_URL,
        DEFAULT_PERPLEXITY_BASE_URL, DEFAULT_TOGETHER_BASE_URL, DEFAULT_XAI_BASE_URL,
    };

    let state = IntelligenceState::new();
    let infos = IntelligenceState::supported_providers();
    for (id, expected_url, expected_discovery, expected_citations) in [
        (ProviderId::Gemini, DEFAULT_GEMINI_BASE_URL, true, false),
        (
            ProviderId::Anthropic,
            DEFAULT_ANTHROPIC_BASE_URL,
            true,
            false,
        ),
        (ProviderId::DeepSeek, DEFAULT_DEEPSEEK_BASE_URL, true, false),
        (ProviderId::Mistral, DEFAULT_MISTRAL_BASE_URL, true, false),
        (ProviderId::XAi, DEFAULT_XAI_BASE_URL, true, false),
        (ProviderId::Together, DEFAULT_TOGETHER_BASE_URL, true, false),
        (ProviderId::Cerebras, DEFAULT_CEREBRAS_BASE_URL, true, false),
        (
            ProviderId::Fireworks,
            DEFAULT_FIREWORKS_BASE_URL,
            true,
            false,
        ),
        (
            ProviderId::Perplexity,
            DEFAULT_PERPLEXITY_BASE_URL,
            false,
            true,
        ),
    ] {
        let info = infos.iter().find(|p| p.id == id).unwrap();
        assert!(info.implemented, "{:?} must be implemented", id);
        assert_eq!(info.default_base_url, expected_url);
        assert!(info.requires_api_key);
        assert!(info.supports_streaming);
        assert_eq!(info.capabilities.model_discovery, expected_discovery);
        assert_eq!(info.capabilities.citations_web_search, expected_citations);
        assert!(state.provider_for(id).is_ok());
    }
}

#[tokio::test]
async fn test_gemini_discovery_header_auth_completion_streaming_and_redaction() {
    use super::gemini::GeminiProvider;

    let provider = GeminiProvider::new();
    let secret = "AIza-super-secret-test-key";

    // Discovery: verifies x-goog-api-key header, NO ?key= query param, strips models/, filters generateContent
    let captured_req = Arc::new(Mutex::new(String::new()));
    let cap_clone = Arc::clone(&captured_req);
    let base = spawn_mock_http(move |mut stream| async move {
        let raw = read_req(&mut stream).await;
        *cap_clone.lock().unwrap() = raw;
        let body = r#"{"models":[{"name":"models/gemini-2.5-flash","supportedGenerationMethods":["generateContent","countTokens"]},{"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent"]}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let cfg = ProviderConfig {
        provider: ProviderId::Gemini,
        base_url: base,
        model: "gemini-2.5-flash".into(),
        api_key: Some(secret.into()),
        timeout_secs: Some(5),
    };
    let (_, token) = cancellation_pair();
    let disc = provider.test_connection(&cfg, token).await.unwrap();
    assert!(disc.ok);
    assert_eq!(disc.available_models, vec!["gemini-2.5-flash"]);
    let raw_disc = captured_req.lock().unwrap().to_lowercase();
    assert!(raw_disc.contains("get /models "));
    assert!(raw_disc.contains(&format!("x-goog-api-key: {}", secret.to_lowercase())));
    assert!(!raw_disc.contains("?key="));

    // Non-streaming completion: coalesces roles, skips thought=true parts
    let comp_req = Arc::new(Mutex::new(String::new()));
    let comp_clone = Arc::clone(&comp_req);
    let comp_base = spawn_mock_http(move |mut stream| async move {
        let raw = read_req(&mut stream).await;
        *comp_clone.lock().unwrap() = raw;
        let body = r#"{"modelVersion":"gemini-2.5-flash","candidates":[{"finishReason":"STOP","content":{"parts":[{"text":"internal thought","thought":true},{"text":"Hello from Gemini!"}]}}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;
    let cfg_comp = ProviderConfig {
        base_url: comp_base,
        ..cfg.clone()
    };
    let (_, token2) = cancellation_pair();
    let multi = CompletionRequest {
        request_id: Some("gem-1".into()),
        messages: vec![
            ChatMessage {
                role: ChatRole::User,
                content: "Part 1".into(),
            },
            ChatMessage {
                role: ChatRole::User,
                content: "Part 2".into(),
            },
        ],
        system_prompt: Some("System rule".into()),
        model_override: None,
        temperature: Some(0.2),
        max_tokens: Some(64),
        use_profile_context: Some(false),
        context_mode: None,
        requires_vision: None,
        requires_tools: None,
        requires_structured_output: None,
        requires_web_search: None,
    };
    let comp = provider.complete(&cfg_comp, &multi, token2).await.unwrap();
    assert_eq!(comp.content, "Hello from Gemini!");
    assert_eq!(comp.finish_reason.as_deref(), Some("STOP"));
    let sent = comp_req.lock().unwrap().clone();
    assert!(sent.contains("POST /models/gemini-2.5-flash:generateContent"));
    assert!(sent.contains("\"system_instruction\""));
    assert!(sent.contains("Part 1\\n\\nPart 2"));

    // SSE Streaming
    let sse_base = spawn_mock_http(|mut stream| async move {
        let _ = read_req(&mut stream).await;
        let payload = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hi \"}]}}]}\n\n",
            "data: {\"candidates\":[{\"finishReason\":\"STOP\",\"content\":{\"parts\":[{\"text\":\"there\"}]}}]}\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;
    let events = Arc::new(Mutex::new(Vec::<StreamEventPayload>::new()));
    let ev_clone = Arc::clone(&events);
    let (_, token3) = cancellation_pair();
    let streamed = provider
        .stream_complete(
            &ProviderConfig {
                base_url: sse_base,
                ..cfg.clone()
            },
            &req("hi"),
            token3,
            Arc::new(move |e| ev_clone.lock().unwrap().push(e)),
        )
        .await
        .unwrap();
    assert_eq!(streamed.content, "Hi there");
    assert_eq!(events.lock().unwrap().last().unwrap().status, "completed");

    // 401 error redacts secret
    let err_base = spawn_mock_http(move |mut stream| async move {
        let _ = read_req(&mut stream).await;
        let body = format!(r#"{{"error":{{"message":"Invalid key {}"}}}}"#, secret);
        let resp = format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;
    let (_, token4) = cancellation_pair();
    let err = provider
        .test_connection(
            &ProviderConfig {
                base_url: err_base,
                ..cfg
            },
            token4,
        )
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, ProviderError::Unauthorized(_)));
    assert!(!msg.contains(secret));
    assert!(msg.contains("[REDACTED]"));
}

#[tokio::test]
async fn test_anthropic_headers_normalization_completion_streaming_and_cancellation() {
    use super::anthropic::AnthropicProvider;

    let provider = AnthropicProvider::new();
    let secret = "sk-ant-super-secret-99";

    // Trailing /v1 must NOT become /v1/v1/models
    let captured = Arc::new(Mutex::new(String::new()));
    let cap_clone = Arc::clone(&captured);
    let base = spawn_mock_http(move |mut stream| async move {
        let raw = read_req(&mut stream).await;
        *cap_clone.lock().unwrap() = raw;
        let body = r#"{"data":[{"id":"claude-sonnet-4-20250514"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let cfg = ProviderConfig {
        provider: ProviderId::Anthropic,
        base_url: format!("{}/v1", base),
        model: "claude-sonnet-4-20250514".into(),
        api_key: Some(secret.into()),
        timeout_secs: Some(5),
    };
    let (_, token) = cancellation_pair();
    let disc = provider.test_connection(&cfg, token).await.unwrap();
    assert_eq!(disc.available_models, vec!["claude-sonnet-4-20250514"]);
    let raw_lower = captured.lock().unwrap().to_lowercase();
    assert!(raw_lower.contains("get /v1/models "));
    assert!(!raw_lower.contains("/v1/v1/"));
    assert!(raw_lower.contains(&format!("x-api-key: {}", secret)));
    assert!(raw_lower.contains("anthropic-version: 2023-06-01"));

    // Streaming named SSE events
    let sse_base = spawn_mock_http(|mut stream| async move {
        let _ = read_req(&mut stream).await;
        let payload = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-sonnet-4-20250514\"}}\n\n",
            "event: ping\n",
            "data: {\"type\":\"ping\"}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello \"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Claude!\"}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let events = Arc::new(Mutex::new(Vec::<StreamEventPayload>::new()));
    let ev_clone = Arc::clone(&events);
    let (_, token2) = cancellation_pair();
    let res = provider
        .stream_complete(
            &ProviderConfig {
                base_url: sse_base,
                ..cfg.clone()
            },
            &req("hi"),
            token2,
            Arc::new(move |e| ev_clone.lock().unwrap().push(e)),
        )
        .await
        .unwrap();
    assert_eq!(res.content, "Hello Claude!");
    assert_eq!(res.finish_reason.as_deref(), Some("end_turn"));
    assert_eq!(events.lock().unwrap().last().unwrap().status, "completed");

    // Pre-cancelled token returns Cancelled immediately
    let (handle, cancel_tok) = cancellation_pair();
    handle.cancel();
    let err = provider
        .complete(&cfg, &req("cancel"), cancel_tok)
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Cancelled));
}

#[tokio::test]
async fn test_together_bare_array_models_and_batch_b_streaming() {
    use super::openai_compat::parse_models_list;

    // Together AI returns a bare JSON array instead of { data: [...] }.
    let bare =
        parse_models_list(r#"[{"id":"meta-llama/Llama-3.3-70B"},{"id":"Qwen/Qwen2.5-72B"}]"#)
            .unwrap();
    assert_eq!(bare, vec!["Qwen/Qwen2.5-72B", "meta-llama/Llama-3.3-70B"]);

    // Verify all 6 Batch B providers execute real HTTP requests through IntelligenceState.
    let state = IntelligenceState::new();
    for id in [
        ProviderId::DeepSeek,
        ProviderId::Mistral,
        ProviderId::XAi,
        ProviderId::Together,
        ProviderId::Cerebras,
        ProviderId::Fireworks,
    ] {
        let base = spawn_mock_http(move |mut stream| async move {
            let _ = read_req(&mut stream).await;
            let body = r#"{"model":"mock-model","choices":[{"message":{"role":"assistant","content":"batch-b-ok"},"finish_reason":"stop"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        })
        .await;
        let cfg = ProviderConfig {
            provider: id,
            base_url: base,
            model: "mock-model".into(),
            api_key: Some("test-key".into()),
            timeout_secs: Some(5),
        };
        let (_, token) = cancellation_pair();
        let resp = state
            .provider_for(id)
            .unwrap()
            .complete(&cfg, &req("hi"), token)
            .await
            .unwrap();
        assert_eq!(resp.provider, id);
        assert_eq!(resp.content, "batch-b-ok");
    }
}

#[tokio::test]
async fn test_perplexity_citations_streaming_and_auth_ping() {
    use super::perplexity::PerplexityProvider;

    let provider = PerplexityProvider::new();
    let ping_base = spawn_mock_http(|mut stream| async move {
        let raw = read_req(&mut stream).await;
        assert!(raw.contains("POST /chat/completions"));
        assert!(raw.contains("\"max_tokens\":1"));
        let body = r#"{"model":"sonar","choices":[{"message":{"content":"ok"},"finish_reason":"length"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let cfg = ProviderConfig {
        provider: ProviderId::Perplexity,
        base_url: ping_base,
        model: "sonar".into(),
        api_key: Some("pplx-secret-key".into()),
        timeout_secs: Some(5),
    };
    let (_, token) = cancellation_pair();
    let tested = provider.test_connection(&cfg, token).await.unwrap();
    assert!(tested.ok);
    assert!(tested.available_models.contains(&"sonar-pro".to_string()));

    // Streaming response with citations + search_results metadata
    let sse_base = spawn_mock_http(|mut stream| async move {
        let _ = read_req(&mut stream).await;
        let payload = concat!(
            "data: {\"model\":\"sonar-pro\",\"choices\":[{\"delta\":{\"content\":\"Fact [1].\"}}]}\n\n",
            "data: {\"model\":\"sonar-pro\",\"citations\":[\"https://example.com/a\"],\"search_results\":[{\"title\":\"Example A\",\"url\":\"https://example.com/a\"},{\"title\":\"Example B\",\"url\":\"https://example.com/b\"}],\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            payload.len(),
            payload
        );
        let _ = stream.write_all(resp.as_bytes()).await;
    })
    .await;

    let events = Arc::new(Mutex::new(Vec::<StreamEventPayload>::new()));
    let ev_clone = Arc::clone(&events);
    let (_, token2) = cancellation_pair();
    let res = provider
        .stream_complete(
            &ProviderConfig {
                base_url: sse_base,
                ..cfg
            },
            &req("latest news"),
            token2,
            Arc::new(move |e| ev_clone.lock().unwrap().push(e)),
        )
        .await
        .unwrap();

    assert_eq!(
        res.citations,
        Some(vec![
            "https://example.com/a".to_string(),
            "https://example.com/b".to_string(),
        ])
    );
    assert!(res.content.contains("Fact [1]."));
    assert!(res.content.contains("### Sources"));
    assert!(res.content.contains("[Example A](https://example.com/a)"));
    assert_eq!(
        events.lock().unwrap().last().unwrap().citations,
        res.citations
    );
}

#[test]
fn test_all_nine_new_providers_persist_non_secret_settings_and_isolate_vault_keys() {
    let vault = MockVault::new();
    for id in [
        ProviderId::Gemini,
        ProviderId::Anthropic,
        ProviderId::DeepSeek,
        ProviderId::Mistral,
        ProviderId::XAi,
        ProviderId::Together,
        ProviderId::Cerebras,
        ProviderId::Fireworks,
        ProviderId::Perplexity,
    ] {
        let key = format!("key-for-{}", id);
        vault.set_api_key(id, &key).unwrap();
        assert_eq!(vault.get_api_key(id).unwrap().unwrap().expose(), key);
    }

    let dir = std::env::temp_dir().join(format!("copilot-9-prov-settings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let store = SettingsStore::new(dir.clone());
    let mut settings = AppSettings::default();
    settings.provider = ProviderId::Anthropic;
    settings.gemini_model = "gemini-2.5-flash".into();
    settings.anthropic_model = "claude-sonnet-4-20250514".into();
    settings.deepseek_model = "deepseek-chat".into();
    settings.mistral_model = "mistral-large-latest".into();
    settings.xai_model = "grok-3".into();
    settings.together_model = "Qwen/Qwen2.5-72B".into();
    settings.cerebras_model = "llama-3.3-70b".into();
    settings.fireworks_model = "accounts/fireworks/models/llama-v3p3-70b-instruct".into();
    settings.perplexity_model = "sonar-pro".into();
    store.save(settings).unwrap();

    let raw = fs::read_to_string(store.path()).unwrap();
    assert!(!raw.contains("key-for-"));
    assert!(!raw.contains("api_key"));

    let reloaded = store.load().unwrap().settings;
    assert_eq!(reloaded.provider, ProviderId::Anthropic);
    assert_eq!(reloaded.gemini_model, "gemini-2.5-flash");
    assert_eq!(reloaded.anthropic_model, "claude-sonnet-4-20250514");
    assert_eq!(reloaded.deepseek_model, "deepseek-chat");
    assert_eq!(reloaded.mistral_model, "mistral-large-latest");
    assert_eq!(reloaded.xai_model, "grok-3");
    assert_eq!(reloaded.together_model, "Qwen/Qwen2.5-72B");
    assert_eq!(reloaded.cerebras_model, "llama-3.3-70b");
    assert_eq!(
        reloaded.fireworks_model,
        "accounts/fireworks/models/llama-v3p3-70b-instruct"
    );
    assert_eq!(reloaded.perplexity_model, "sonar-pro");
    let _ = fs::remove_dir_all(&dir);
}
