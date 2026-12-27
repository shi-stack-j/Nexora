import { useState } from "react";
import {
  Activity,
  Cloud,
  Cpu,
  Eye,
  EyeOff,
  Flame,
  Globe,
  HardDrive,
  KeyRound,
  Lock,
  PlugZap,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  Server,
  Sparkles,
  Trash2,
  Zap,
} from "lucide-react";
import { useApp } from "../context/AppContext";
import { PROVIDER_CATALOG, getProviderMeta } from "../utils/providerConfig";
import {
  Badge,
  Button,
  Callout,
  Card,
  IconButton,
  Input,
  StatusIndicator,
} from "./ui";

const PROVIDER_ICONS = {
  freellmapi: Cloud,
  openai: Cpu,
  groq: Zap,
  openrouter: Cloud,
  ollama: HardDrive,
  gemini: Sparkles,
  anthropic: Sparkles,
  deepseek: Cpu,
  mistral: Zap,
  xai: Zap,
  together: Globe,
  cerebras: Zap,
  fireworks: Flame,
  perplexity: Search,
};

function capLabel(value) {
  if (value === true || value === "supported") return "Supported";
  if (value === "model_dependent") return "Model-dependent";
  return "Not supported";
}

function formatHealthTime(epochMs) {
  if (!epochMs) return "Never";
  try {
    return new Date(epochMs).toLocaleTimeString([], {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  } catch {
    return "Unknown";
  }
}

function availabilityMeta(avail) {
  switch (avail) {
    case "healthy":
      return { label: "Healthy", variant: "success" };
    case "degraded":
      return { label: "Degraded", variant: "warning" };
    case "unavailable":
      return { label: "Unavailable", variant: "danger" };
    default:
      return { label: "Untested", variant: "neutral" };
  }
}

export function ProvidersPage() {
  const {
    aiSettings,
    updateAiSettings,
    providerStatus,
    llmProviders,
    credentialStatuses,
    credentialBusy,
    saveProviderApiKey,
    deleteProviderApiKey,
    providerTesting,
    providerTestResult,
    providerHealth,
    refreshProviderHealth,
    resetProviderHealth,
    discoveredModels,
    testProviderConnection,
    setProviderTestStatus,
  } = useApp();
  const [showKey, setShowKey] = useState(false);

  const selectedId = aiSettings.provider;
  const selectedHealth = providerHealth?.[selectedId] || {
    availability: "unknown",
    last_success_ms: null,
    last_failure_ms: null,
    consecutive_failures: 0,
    last_latency_ms: null,
    last_error_category: null,
    last_error_message: null,
    total_requests: 0,
    total_failures: 0,
  };
  const healthBadge = availabilityMeta(selectedHealth.availability);
  const selectedMeta = getProviderMeta(selectedId);
  const providerBackendInfo = llmProviders.find((p) => p.id === selectedId);
  const credStatus = credentialStatuses?.[selectedId] || {
    has_key: false,
    available: true,
    storage_backend: "Windows Credential Manager",
    message: null,
  };
  const isImplemented = providerBackendInfo
    ? providerBackendInfo.implemented
    : selectedMeta.implemented;
  const needsKey = selectedMeta.requiresApiKey;
  const typedKey = selectedMeta.keyField ? aiSettings[selectedMeta.keyField] || "" : "";
  const endpointValue = aiSettings[selectedMeta.endpointField] ?? selectedMeta.defaultBaseUrl;
  const modelValue = aiSettings[selectedMeta.modelField] ?? selectedMeta.defaultModel;
  const modelsForSelected =
    discoveredModels?.[selectedId]?.length > 0
      ? discoveredModels[selectedId]
      : selectedMeta.curatedModels || [];
  const caps = selectedMeta.capabilities || {};

  const canSaveKey =
    needsKey && Boolean(typedKey.trim()) && credStatus.available && !credentialBusy;
  const canTest =
    isImplemented &&
    !providerTesting &&
    Boolean(endpointValue.trim()) &&
    (!needsKey || Boolean(typedKey.trim()) || credStatus.has_key);

  const statusTone = providerStatus.badgeVariant;
  const statusLabel = providerStatus.label;

  return (
    <div className="page-scroll">
      <div className="page-inner">
        <div className="page-header">
          <div>
            <h2 className="page-header__title">AI Providers</h2>
            <p className="page-header__subtitle">
              Select your active provider and model. Non-secret settings persist locally; API keys are stored only in Windows Credential Manager. Switching providers never deletes chats, profile context, or transcription state.
            </p>
          </div>
          <Badge variant={statusTone}>{statusLabel}</Badge>
        </div>

        <Callout
          tone={credStatus.available ? "info" : "danger"}
          title={
            credStatus.available
              ? "Windows Credential Manager active"
              : "Windows Credential Manager unavailable"
          }
        >
          {credStatus.available ? (
            <>
              API keys for all cloud providers are stored exclusively in{" "}
              <strong>Windows Credential Manager</strong> by Rust and never written to JSON settings, browser storage, or logs. Ollama runs locally and requires no API key.
            </>
          ) : (
            <>
              {credStatus.message || "Secure credential storage is unavailable."} VeilCopilot will{" "}
              <strong>not</strong> fall back to plaintext storage. Local Ollama still works without credentials.
            </>
          )}
        </Callout>

        {/* Provider Selector Cards */}
        <div className="provider-grid" role="radiogroup" aria-label="AI provider selection">
          {PROVIDER_CATALOG.map((p) => {
            const Icon = PROVIDER_ICONS[p.id] || Cloud;
            const isSelected = selectedId === p.id;
            const pCred = credentialStatuses?.[p.id];
            const badgeText = isSelected
              ? "Active"
              : p.requiresApiKey
                ? pCred?.has_key
                  ? "Key stored"
                  : "Standby"
                : "Local";
            return (
              <button
                key={p.id}
                type="button"
                role="radio"
                aria-checked={isSelected}
                onClick={() => {
                  updateAiSettings({ provider: p.id });
                  setShowKey(false);
                }}
                className={`provider-tile ${isSelected ? "provider-tile--selected" : ""}`}
              >
                <div className="provider-tile__top">
                  <span className="provider-tile__icon" aria-hidden="true">
                    <Icon size={16} strokeWidth={1.85} />
                  </span>
                  <Badge variant={isSelected ? "accent" : "neutral"}>{badgeText}</Badge>
                </div>
                <div>
                  <div className="provider-tile__name">{p.name}</div>
                  <div className="provider-tile__desc">{p.desc}</div>
                </div>
              </button>
            );
          })}
        </div>

        {/* Active Provider Configuration Card */}
        <Card
          title={`${selectedMeta.name} Configuration`}
          subtitle={selectedMeta.apiHint}
          action={<StatusIndicator label={statusLabel} tone={statusTone} />}
        >
          <div className="form-stack">
            {needsKey ? (
              <>
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 8,
                    flexWrap: "wrap",
                  }}
                >
                  <StatusIndicator
                    label={
                      credStatus.has_key
                        ? `API key stored in Windows Credential Manager for ${selectedMeta.name}`
                        : `No API key stored for ${selectedMeta.name} yet`
                    }
                    tone={credStatus.has_key ? "success" : "neutral"}
                  />
                  <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={Save}
                      loading={credentialBusy}
                      disabled={!canSaveKey}
                      onClick={() => saveProviderApiKey(selectedId, typedKey)}
                    >
                      {credStatus.has_key ? "Update Key" : "Save Key"}
                    </Button>
                    {credStatus.has_key && (
                      <Button
                        variant="ghost"
                        size="sm"
                        icon={Trash2}
                        disabled={credentialBusy}
                        onClick={() => deleteProviderApiKey(selectedId)}
                      >
                        Remove Key
                      </Button>
                    )}
                  </div>
                </div>

                <Input
                  label={credStatus.has_key ? "Replace API Key (optional)" : "API Key"}
                  type={showKey ? "text" : "password"}
                  placeholder={
                    credStatus.has_key
                      ? "Stored securely — enter new key to replace"
                      : selectedMeta.keyPlaceholder
                  }
                  leadingIcon={KeyRound}
                  value={typedKey}
                  onChange={(e) => {
                    updateAiSettings({ [selectedMeta.keyField]: e.target.value });
                    setProviderTestStatus(selectedId, "untested");
                  }}
                  hint="Encrypted by Windows DPAPI via Credential Manager. The input clears after saving and is never sent to other providers."
                  trailing={
                    <IconButton
                      icon={showKey ? EyeOff : Eye}
                      label={showKey ? "Hide API key" : "Show API key"}
                      size="sm"
                      onClick={() => setShowKey((v) => !v)}
                    />
                  }
                />
              </>
            ) : (
              <Callout tone="info" title="No API key required">
                Ollama connects to your local daemon (default <code>http://127.0.0.1:11434</code>). Make sure Ollama is installed and running, then click{" "}
                <strong>Test &amp; Discover Models</strong> to list locally installed models.
              </Callout>
            )}

            <div className="form-grid-2">
              <Input
                label="Base URL"
                placeholder={selectedMeta.defaultBaseUrl}
                leadingIcon={Server}
                value={endpointValue}
                onChange={(e) => {
                  updateAiSettings({ [selectedMeta.endpointField]: e.target.value });
                  setProviderTestStatus(selectedId, "untested");
                }}
                hint={`Persisted locally. Default: ${selectedMeta.defaultBaseUrl}`}
              />
              <Input
                label="Model ID (manual entry always allowed)"
                placeholder={selectedMeta.modelPlaceholder}
                value={modelValue}
                onChange={(e) =>
                  updateAiSettings({ [selectedMeta.modelField]: e.target.value })
                }
                hint={
                  modelsForSelected.length > 0
                    ? "Pick a discovered model below or enter any valid model ID manually."
                    : "Run Test & Discover Models to fetch live models, or enter a model ID manually."
                }
              />
            </div>

            {modelsForSelected.length > 0 && (
              <div className="ui-field">
                <label htmlFor={`discovered-models-${selectedId}`} className="ui-field__label">
                  {discoveredModels?.[selectedId]?.length > 0
                    ? `Discovered Models (${modelsForSelected.length})`
                    : `Official Curated Models (${modelsForSelected.length})`}
                </label>
                <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                  <select
                    id={`discovered-models-${selectedId}`}
                    value={modelsForSelected.includes(modelValue) ? modelValue : ""}
                    onChange={(e) => {
                      if (e.target.value) {
                        updateAiSettings({ [selectedMeta.modelField]: e.target.value });
                      }
                    }}
                    className="ui-input"
                    style={{ flex: 1, minWidth: 200, cursor: "pointer" }}
                  >
                    <option value="">Select a model…</option>
                    {modelsForSelected.map((id) => (
                      <option key={id} value={id}>
                        {id}
                      </option>
                    ))}
                  </select>
                  <Button
                    variant="ghost"
                    size="sm"
                    icon={RefreshCw}
                    loading={providerTesting}
                    disabled={!canTest}
                    onClick={testProviderConnection}
                  >
                    {selectedId === "perplexity" ? "Verify Key" : "Refresh"}
                  </Button>
                </div>
              </div>
            )}

            <div className="ui-field" style={{ gap: 6 }}>
              <span className="ui-field__label">Provider Capabilities</span>
              <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
                <Badge variant={caps.streaming ? "success" : "neutral"}>
                  Streaming: {caps.streaming ? "Yes" : "No"}
                </Badge>
                <Badge variant={caps.modelDiscovery ? "success" : "neutral"}>
                  Discovery: {caps.modelDiscovery ? "Live API" : "Curated catalog"}
                </Badge>
                <Badge variant={caps.vision === "unsupported" ? "neutral" : "accent"}>
                  Vision: {capLabel(caps.vision)}
                </Badge>
                <Badge variant={caps.toolCalling === "unsupported" ? "neutral" : "accent"}>
                  Tools: {capLabel(caps.toolCalling)}
                </Badge>
                <Badge variant={caps.structuredOutput === "unsupported" ? "neutral" : "accent"}>
                  JSON/Structured: {capLabel(caps.structuredOutput)}
                </Badge>
                <Badge variant={caps.citationsWebSearch ? "success" : "neutral"}>
                  Web Citations: {caps.citationsWebSearch ? "Supported" : "No"}
                </Badge>
              </div>
              {caps.contextWindow && (
                <span className="ui-field__hint">Context window: {caps.contextWindow}</span>
              )}
            </div>

            {providerTestResult && providerTestResult.provider === selectedId && (
              <Callout
                tone={providerTestResult.ok ? "success" : "danger"}
                title={providerTestResult.ok ? "Connection verified" : "Connection / discovery failed"}
              >
                <div>{providerTestResult.message}</div>
                {!providerTestResult.ok && (
                  <div style={{ marginTop: 4, fontSize: 12, opacity: 0.9 }}>
                    You can still enter a model ID manually above while troubleshooting connectivity.
                  </div>
                )}
              </Callout>
            )}

            <div className="ui-divider" style={{ margin: "2px 0" }} />

            <details
              style={{
                border: "1px solid var(--border-subtle)",
                borderRadius: "var(--radius-md)",
                padding: "8px 12px",
                background: "var(--bg-surface-elevated)",
              }}
              onToggle={(e) => {
                if (e.currentTarget.open) refreshProviderHealth(selectedId);
              }}
            >
              <summary
                style={{
                  cursor: "pointer",
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 8,
                  fontSize: "var(--text-xs)",
                  fontWeight: 600,
                  color: "var(--text-secondary)",
                  listStyle: "none",
                }}
              >
                <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                  <Activity size={13} aria-hidden="true" />
                  <span>Diagnostics &amp; Health</span>
                </span>
                <Badge variant={healthBadge.variant}>{healthBadge.label}</Badge>
              </summary>

              <div style={{ marginTop: 10, display: "flex", flexDirection: "column", gap: 8 }}>
                <div
                  style={{
                    display: "grid",
                    gridTemplateColumns: "repeat(auto-fit, minmax(140px, 1fr))",
                    gap: 8,
                    fontSize: "var(--text-xs)",
                  }}
                >
                  <div>
                    <div style={{ color: "var(--text-muted)" }}>Last success</div>
                    <div>{formatHealthTime(selectedHealth.last_success_ms)}</div>
                  </div>
                  <div>
                    <div style={{ color: "var(--text-muted)" }}>Last failure</div>
                    <div>{formatHealthTime(selectedHealth.last_failure_ms)}</div>
                  </div>
                  <div>
                    <div style={{ color: "var(--text-muted)" }}>Recent latency</div>
                    <div className="mono">
                      {selectedHealth.last_latency_ms != null
                        ? `${selectedHealth.last_latency_ms} ms`
                        : "—"}
                    </div>
                  </div>
                  <div>
                    <div style={{ color: "var(--text-muted)" }}>Consecutive failures</div>
                    <div className="mono">{selectedHealth.consecutive_failures || 0}</div>
                  </div>
                </div>

                {selectedHealth.last_error_message && (
                  <div
                    style={{
                      fontSize: "var(--text-xs)",
                      color: "var(--danger-text)",
                      background: "var(--danger-soft)",
                      border: "1px solid var(--danger-border)",
                      borderRadius: "var(--radius-sm)",
                      padding: "6px 9px",
                      wordBreak: "break-word",
                    }}
                  >
                    <strong>{selectedHealth.last_error_category || "error"}:</strong>{" "}
                    {selectedHealth.last_error_message}
                  </div>
                )}

                <div style={{ display: "flex", gap: 6, justifyContent: "flex-end" }}>
                  <Button
                    variant="ghost"
                    size="sm"
                    icon={RefreshCw}
                    onClick={() => refreshProviderHealth(selectedId)}
                  >
                    Refresh Health
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    icon={RotateCcw}
                    onClick={() => resetProviderHealth(selectedId)}
                  >
                    Reset Health
                  </Button>
                </div>
              </div>
            </details>

            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 12,
                flexWrap: "wrap",
              }}
            >
              <span className="inline-meta-row">
                <Lock size={13} aria-hidden="true" />
                <span>
                  {needsKey
                    ? credStatus.available
                      ? `Credentials scoped strictly to ${selectedMeta.name}`
                      : "Credential Manager unavailable — no plaintext fallback"
                    : "Local endpoint — no credentials transmitted"}
                </span>
              </span>
              <Button
                variant="outline"
                size="sm"
                icon={PlugZap}
                loading={providerTesting}
                disabled={!canTest}
                onClick={testProviderConnection}
                title={
                  selectedId === "ollama"
                    ? "Calls GET /api/tags to verify Ollama and list local models"
                    : selectedId === "perplexity"
                      ? "Sends a 1-token auth ping to POST /chat/completions and loads the curated Sonar catalog"
                      : "Queries the provider's models endpoint to verify credentials and discover available models"
                }
              >
                {providerTesting
                  ? "Testing…"
                  : isImplemented
                    ? selectedId === "perplexity"
                      ? "Verify Connection"
                      : "Test & Discover Models"
                    : "Unavailable"}
              </Button>
            </div>
          </div>
        </Card>
      </div>
    </div>
  );
}
