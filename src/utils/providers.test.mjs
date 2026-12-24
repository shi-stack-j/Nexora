import test from "node:test";
import assert from "node:assert/strict";
import {
  buildProviderConfigFromAiSettings,
  getProviderMeta,
  PROVIDER_CATALOG,
  readProviderConfigFromStoredSettings,
} from "./providerConfig.js";
import { deriveProviderStatus } from "./providerStatus.js";

test("catalog registers all 14 providers with official defaults and capabilities", () => {
  const ids = PROVIDER_CATALOG.map((p) => p.id);
  assert.deepEqual(ids, [
    "freellmapi",
    "openai",
    "groq",
    "openrouter",
    "ollama",
    "gemini",
    "anthropic",
    "deepseek",
    "mistral",
    "xai",
    "together",
    "cerebras",
    "fireworks",
    "perplexity",
  ]);
  assert.equal(getProviderMeta("openai").defaultBaseUrl, "https://api.openai.com/v1");
  assert.equal(getProviderMeta("groq").defaultBaseUrl, "https://api.groq.com/openai/v1");
  assert.equal(getProviderMeta("openrouter").defaultBaseUrl, "https://openrouter.ai/api/v1");
  assert.equal(getProviderMeta("ollama").defaultBaseUrl, "http://127.0.0.1:11434");
  assert.equal(getProviderMeta("ollama").requiresApiKey, false);

  assert.equal(
    getProviderMeta("gemini").defaultBaseUrl,
    "https://generativelanguage.googleapis.com/v1beta",
  );
  assert.equal(getProviderMeta("anthropic").defaultBaseUrl, "https://api.anthropic.com");
  assert.equal(getProviderMeta("deepseek").defaultBaseUrl, "https://api.deepseek.com");
  assert.equal(getProviderMeta("mistral").defaultBaseUrl, "https://api.mistral.ai/v1");
  assert.equal(getProviderMeta("xai").defaultBaseUrl, "https://api.x.ai/v1");
  assert.equal(getProviderMeta("together").defaultBaseUrl, "https://api.together.xyz/v1");
  assert.equal(getProviderMeta("cerebras").defaultBaseUrl, "https://api.cerebras.ai/v1");
  assert.equal(getProviderMeta("fireworks").defaultBaseUrl, "https://api.fireworks.ai/inference/v1");
  assert.equal(getProviderMeta("perplexity").defaultBaseUrl, "https://api.perplexity.ai");
  assert.equal(getProviderMeta("perplexity").capabilities.citationsWebSearch, true);
  assert.equal(getProviderMeta("perplexity").capabilities.modelDiscovery, false);
  assert.equal(getProviderMeta("deepseek").capabilities.vision, "unsupported");
  assert.equal(getProviderMeta("cerebras").capabilities.vision, "unsupported");

  for (const p of PROVIDER_CATALOG) {
    assert.equal(p.implemented, true);
    assert.ok(p.capabilities, `${p.id} must define capabilities`);
    assert.equal(p.capabilities.streaming, true);
  }
});

test("Ollama status works without an API key and requires model selection", () => {
  const noModel = deriveProviderStatus({
    provider: "ollama",
    hasStoredKey: false,
    model: "",
  });
  assert.equal(noModel.state, "unconfigured");
  assert.equal(noModel.label, "Model required");
  assert.equal(noModel.canSend, false);

  const ready = deriveProviderStatus({
    provider: "ollama",
    hasStoredKey: false,
    model: "my-local-model",
    testStatus: "untested",
  });
  assert.equal(ready.state, "configured");
  assert.equal(ready.label, "Local · Ready");
  assert.equal(ready.canSend, true);

  const connected = deriveProviderStatus({
    provider: "ollama",
    hasStoredKey: false,
    model: "my-local-model",
    testStatus: "connected",
  });
  assert.equal(connected.state, "connected");
  assert.equal(connected.connected, true);
});

test("OpenAI, Groq, and OpenRouter require API key and model before sending", () => {
  for (const provider of ["openai", "groq", "openrouter"]) {
    const missingKey = deriveProviderStatus({
      provider,
      hasStoredKey: false,
      model: "some-model",
    });
    assert.equal(missingKey.state, "unconfigured");
    assert.equal(missingKey.label, "Key required");

    const missingModel = deriveProviderStatus({
      provider,
      hasStoredKey: true,
      model: "",
    });
    assert.equal(missingModel.state, "unconfigured");
    assert.equal(missingModel.label, "Model required");

    const ready = deriveProviderStatus({
      provider,
      hasStoredKey: true,
      model: "some-model",
    });
    assert.equal(ready.state, "configured");
    assert.equal(ready.canSend, true);
  }
});

test("all 9 new keyed providers require API key and model before sending", () => {
  for (const provider of [
    "gemini",
    "anthropic",
    "deepseek",
    "mistral",
    "xai",
    "together",
    "cerebras",
    "fireworks",
    "perplexity",
  ]) {
    const missingKey = deriveProviderStatus({
      provider,
      hasStoredKey: false,
      model: "some-model",
    });
    assert.equal(missingKey.state, "unconfigured");
    assert.equal(missingKey.label, "Key required");

    const missingModel = deriveProviderStatus({
      provider,
      hasStoredKey: true,
      model: "",
    });
    assert.equal(missingModel.state, "unconfigured");
    assert.equal(missingModel.label, "Model required");

    const ready = deriveProviderStatus({
      provider,
      hasStoredKey: true,
      model: "some-model",
    });
    assert.equal(ready.state, "configured");
    assert.equal(ready.canSend, true);

    const cfg = buildProviderConfigFromAiSettings({
      provider,
      [getProviderMeta(provider).endpointField]: getProviderMeta(provider).defaultBaseUrl,
      [getProviderMeta(provider).modelField]: "some-model",
      [getProviderMeta(provider).keyField]: "",
    });
    assert.equal(cfg.provider, provider);
    assert.equal(cfg.api_key, null);

    const stored = readProviderConfigFromStoredSettings({
      provider,
      [getProviderMeta(provider).settingsBaseUrlKey]: getProviderMeta(provider).defaultBaseUrl,
      [getProviderMeta(provider).settingsModelKey]: "persisted-model",
    });
    assert.equal(stored.provider, provider);
    assert.equal(stored.model, "persisted-model");
    assert.equal(stored.requires_api_key, true);
  }
});

test("buildProviderConfigFromAiSettings never attaches keys to Ollama and reads stored settings accurately", () => {
  const ollamaCfg = buildProviderConfigFromAiSettings({
    provider: "ollama",
    ollamaEndpoint: "http://127.0.0.1:11434",
    ollamaModel: "local-tag",
    openaiKey: "sk-should-not-leak",
  });
  assert.equal(ollamaCfg.provider, "ollama");
  assert.equal(ollamaCfg.api_key, null);

  const stored = readProviderConfigFromStoredSettings({
    provider: "openrouter",
    openrouter_base_url: "https://openrouter.ai/api/v1",
    openrouter_model: "vendor/model",
  });
  assert.equal(stored.provider, "openrouter");
  assert.equal(stored.model, "vendor/model");
  assert.equal(stored.requires_api_key, true);
});
