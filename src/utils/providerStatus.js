import { getProviderMeta } from "./providerConfig.js";

/**
 * Single authoritative provider status derivation shared by TopHeader,
 * AssistantWorkspace, ProvidersPage, and LiveAssistancePanel.
 *
 * Distinct states:
 * - "unimplemented": provider backend is not built yet
 * - "unconfigured":  provider is implemented, missing required API key or model
 * - "configured":    provider is ready (key present or keyless local + model set), untested
 * - "connected":     connection test or live LLM request succeeded
 * - "error":         connection test failed
 */
export function deriveProviderStatus({
  provider = "freellmapi",
  implemented,
  requiresApiKey,
  hasStoredKey = false,
  hasInlineKey = false,
  testStatus = "untested",
  model = "",
} = {}) {
  const meta = getProviderMeta(provider);
  const isImplemented =
    typeof implemented === "boolean" ? implemented : meta.implemented;
  const needsKey =
    typeof requiresApiKey === "boolean" ? requiresApiKey : meta.requiresApiKey;
  const trimmedModel = String(model || "").trim();

  if (!isImplemented) {
    return {
      state: "unimplemented",
      label: "Not implemented",
      headerLabel: "Provider unavailable",
      tone: "warning",
      badgeVariant: "warning",
      configured: false,
      connected: false,
      canSend: false,
      tooltip: `Provider "${provider}" is not implemented yet.`,
    };
  }

  const hasKey = Boolean(hasStoredKey || hasInlineKey);
  if (needsKey && !hasKey) {
    return {
      state: "unconfigured",
      label: "Key required",
      headerLabel: "API key required",
      tone: "warning",
      badgeVariant: "warning",
      configured: false,
      connected: false,
      canSend: false,
      tooltip: `Enter and save your ${meta.name} API key in AI Providers.`,
    };
  }

  if (!trimmedModel) {
    return {
      state: "unconfigured",
      label: "Model required",
      headerLabel: "Model required",
      tone: "warning",
      badgeVariant: "warning",
      configured: false,
      connected: false,
      canSend: false,
      tooltip: `Select or enter a ${meta.name} model in AI Providers (use Test Connection to discover available models).`,
    };
  }

  if (testStatus === "error") {
    return {
      state: "error",
      label: "Connection failed",
      headerLabel: "Connection failed",
      tone: "danger",
      badgeVariant: "danger",
      configured: true,
      connected: false,
      canSend: true,
      tooltip: `Last ${meta.name} connection test failed. Check AI Providers.`,
    };
  }

  if (testStatus === "connected") {
    return {
      state: "connected",
      label: "Connected",
      headerLabel: `Connected · ${trimmedModel}`,
      tone: "success",
      badgeVariant: "success",
      configured: true,
      connected: true,
      canSend: true,
      tooltip: `${meta.name} connected (${trimmedModel}).`,
    };
  }

  return {
    state: "configured",
    label: needsKey ? "Key stored · Ready" : "Local · Ready",
    headerLabel: `Ready · ${trimmedModel}`,
    tone: "success",
    badgeVariant: "info",
    configured: true,
    connected: false,
    canSend: true,
    tooltip: needsKey
      ? `${meta.name} configured (${trimmedModel}). Run Test Connection to verify.`
      : `${meta.name} local endpoint configured (${trimmedModel}). Run Test Connection to verify Ollama is running.`,
  };
}
