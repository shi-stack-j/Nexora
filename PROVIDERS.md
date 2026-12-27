# VeilCopilot — AI Providers Guide

VeilCopilot supports **14 local and cloud AI providers**. API keys are stored exclusively in **Windows Credential Manager** (DPAPI-encrypted, per provider under `com.aidesktop.copilot/provider/<id>`). Non-secret endpoint URLs and model selections persist in `settings.json`. Keys are never logged, never stored in JSON/browser storage, and never silently forwarded to another provider.

## Existing Providers (Unchanged)

| Provider | ID | Default Base URL | Auth | Model Discovery |
| --- | --- | --- | --- | --- |
| FreeLLMAPI | `freellmapi` | `http://localhost:3001/v1` | Bearer API key | `GET /models` |
| OpenAI | `openai` | `https://api.openai.com/v1` | Bearer API key | `GET /v1/models` |
| Groq | `groq` | `https://api.groq.com/openai/v1` | Bearer API key | `GET /openai/v1/models` |
| OpenRouter | `openrouter` | `https://openrouter.ai/api/v1` | Bearer API key (no attribution headers) | `GET /api/v1/models` |
| Ollama | `ollama` | `http://127.0.0.1:11434` | None (local) | `GET /api/tags` |

## Newly Integrated Providers (9)

### Batch A — Native API Integrations

#### 1. Google Gemini (`gemini`)
- **Base URL:** `https://generativelanguage.googleapis.com/v1beta`
- **Auth:** `x-goog-api-key` HTTP header (never passed in query strings so keys cannot leak into logs/proxies).
- **Discovery:** `GET /models` (strips `models/` prefix; filters to models supporting `generateContent`).
- **Completion & Streaming:** `POST /models/{model}:generateContent` and `POST /models/{model}:streamGenerateContent?alt=sse`.
- **Capabilities:** Streaming (`true`), Live model discovery (`true`), Vision/Tools/Structured output (`model_dependent`), Citations (`false`), Context window (model-dependent, up to 1M+ tokens on supported Gemini models).
- **Notes:** Maps system prompts to `system_instruction`, maps assistant messages to role `model`, coalesces consecutive same-role messages, and omits internal `thought: true` reasoning parts from displayed output.

#### 2. Anthropic Claude (`anthropic`)
- **Base URL:** `https://api.anthropic.com` (trailing `/v1` is normalized automatically so `/v1/v1/messages` cannot occur).
- **Auth:** `x-api-key` header + `anthropic-version: 2023-06-01`.
- **Discovery:** `GET /v1/models`.
- **Completion & Streaming:** `POST /v1/messages` (named SSE events: `message_start`, `content_block_delta`, `message_delta`, `message_stop`, `error`).
- **Capabilities:** Streaming (`true`), Live model discovery (`true`), Vision/Tools/Structured output (`model_dependent`), Citations (`false`), Context window (model-dependent, typically 200K+ tokens).
- **Notes:** Extracts system prompts into the top-level `system` field, coalesces consecutive same-role messages, and defaults `max_tokens` to `4096` when unset.

### Batch B — Official OpenAI-Compatible Integrations

All six reuse the existing `OpenAiCompatibleProvider` HTTP + SSE adapter with Bearer auth and live `/models` discovery (no attribution headers):

| Provider | ID | Default Base URL | Discovery Endpoint | Vision | Tools | Structured Output |
| --- | --- | --- | --- | --- | --- | --- |
| DeepSeek | `deepseek` | `https://api.deepseek.com` | `GET /models` | Not supported | Model-dependent | Model-dependent |
| Mistral AI | `mistral` | `https://api.mistral.ai/v1` | `GET /v1/models` | Model-dependent | Model-dependent | Model-dependent |
| xAI (Grok) | `xai` | `https://api.x.ai/v1` | `GET /v1/models` | Model-dependent | Model-dependent | Model-dependent |
| Together AI | `together` | `https://api.together.xyz/v1` | `GET /v1/models` (supports both `{ data: [...] }` and bare JSON array `[...]`) | Model-dependent | Model-dependent | Model-dependent |
| Cerebras | `cerebras` | `https://api.cerebras.ai/v1` | `GET /v1/models` | Not supported | Model-dependent | Model-dependent |
| Fireworks AI | `fireworks` | `https://api.fireworks.ai/inference/v1` | `GET /inference/v1/models` | Model-dependent | Model-dependent | Model-dependent |

### Batch C — Specialized Search-Grounded Integration

#### 9. Perplexity AI (`perplexity`)
- **Base URL:** `https://api.perplexity.ai`
- **Auth:** Bearer API key.
- **Models (official curated Sonar catalog):** `sonar` (128K), `sonar-pro` (200K), `sonar-reasoning-pro` (128K), `sonar-deep-research` (128K).
- **Connection test:** Perplexity's standard Sonar chat completions API has no universal public `GET /models` list endpoint, so **Verify Connection** sends a minimal 1-token auth ping (`max_tokens: 1`) to `POST /chat/completions` to verify credentials live and returns the curated Sonar catalog.
- **Citations & search metadata:** Preserves `citations` (URL array) and `search_results` (`title`, `url`) in structured `CompletionResponse.citations` / `StreamEventPayload.citations` **and** appends a deduplicated Markdown `### Sources` section (when not already present in the response) so clickable citations render in Assistant Workspace, Live Assistance, copied replies, and saved conversations.
- **Capabilities:** Streaming (`true`), Live model discovery (`false`, curated catalog), Vision (`unsupported`), Tools (`unsupported`), Structured output (`model_dependent`), Web citations (`true`).

## Known Limitations

- **Live API connectivity:** Automated tests run against local mocked HTTP loopback servers and require no real API keys. Live connectivity against each vendor's production endpoint requires your own valid API key and billing quota.
- **Provider-specific features:** Vision attachments and function/tool-calling payloads are not yet sent by the chat composer; capability badges accurately indicate whether the provider/model supports them so users know what to expect.
- **Perplexity auth ping:** Clicking **Verify Connection** sends a 1-token request to `/chat/completions`, which may incur negligible token usage.
- **Context windows:** Exact context limits depend on the model selected from discovery or entered manually.

## Setup & Manual Testing

1. Run `npm run tauri dev`.
2. Open **AI Providers**, select any provider card, enter your API key, and click **Save Key** (stored in Windows Credential Manager).
3. Click **Test & Discover Models** (or **Verify Connection** for Perplexity) to validate auth and load available models.
4. Select a model (or type one manually), switch to **Assistant** or **Live Assistance**, send a message, verify streaming output (and `### Sources` links for Perplexity), test **Stop** cancellation, and switch providers to confirm conversation history and profile context stay intact.
