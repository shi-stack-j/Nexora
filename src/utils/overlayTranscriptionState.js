export const INITIAL_OVERLAY_TX_STATE = Object.freeze({
  // Pipeline / session lifecycle: "stopped" | "running" | "finalizing" | "error"
  sessionState: "stopped",
  // Model / engine readiness: "idle" | "initializing" | "ready" | "error"
  engineState: "idle",
  initStage: null,
  activeEngine: null,
  loadedModelId: null,
  activeLanguage: null,
  error: null,
});

function inferStreamingLanguage(modelId) {
  if (!modelId || typeof modelId !== "string") return null;
  const trimmed = modelId.trim();
  if (!trimmed) return null;
  return trimmed === "indic-lekhan-hi" ? "hi" : "en";
}

function normalizeModelId(value) {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

export function deriveLegacyTranscriptionState(state) {
  if (!state) return "stopped";
  if (state.sessionState === "running" || state.sessionState === "finalizing") {
    return state.sessionState;
  }
  if (state.engineState === "initializing") return "initializing";
  if (state.engineState === "error" || state.sessionState === "error") return "error";
  if (state.engineState === "ready") return "ready";
  return "stopped";
}

/**
 * Applies a `streaming-init-status` event without conflating model readiness
 * with an actively running transcription session.
 */
export function applyStreamingInitEvent(prev, payload) {
  if (!payload || typeof payload.stage !== "string" || !payload.stage) {
    return prev;
  }
  const stage = payload.stage;
  const modelId = normalizeModelId(payload.model_id);

  if (stage === "failed") {
    return {
      ...prev,
      engineState: "error",
      sessionState: prev.sessionState === "running" ? "running" : "error",
      initStage: "failed",
      activeEngine: "sherpa_onnx_streaming",
      error: payload.error || prev.error || "Engine initialization failed",
    };
  }

  if (stage === "ready") {
    const nextModelId = modelId || prev.loadedModelId;
    return {
      ...prev,
      engineState: "ready",
      // A late ready event must never downgrade an actively running session.
      sessionState: prev.sessionState === "running" ? "running" : "stopped",
      initStage: "ready",
      activeEngine: "sherpa_onnx_streaming",
      loadedModelId: nextModelId,
      activeLanguage: inferStreamingLanguage(nextModelId) || prev.activeLanguage,
      error: null,
    };
  }

  // Intermediate initialization stages.
  if (prev.sessionState === "running") {
    return prev;
  }
  return {
    ...prev,
    engineState: "initializing",
    sessionState: "stopped",
    initStage: stage,
    activeEngine: "sherpa_onnx_streaming",
    error: null,
  };
}

/**
 * Applies a `transcription-status` event while keeping engine readiness and
 * session lifecycle distinct.
 */
export function applyTranscriptionStatusEvent(prev, payload) {
  const st = payload?.state;
  if (!st || typeof st !== "string") return prev;

  const nextEngine =
    payload.active_engine === "sherpa_onnx_streaming" || payload.active_engine === "whisper"
      ? payload.active_engine
      : prev.activeEngine;
  const nextModelId = normalizeModelId(payload.model_id) || prev.loadedModelId;
  const nextLang = normalizeModelId(payload.active_language) || prev.activeLanguage;

  if (st === "initializing") {
    return {
      ...prev,
      engineState: "initializing",
      sessionState: prev.sessionState === "running" ? "running" : "stopped",
      activeEngine: nextEngine,
      loadedModelId: normalizeModelId(payload.model_id) || prev.loadedModelId,
      activeLanguage: nextLang,
      error: null,
    };
  }

  if (st === "ready") {
    return {
      ...prev,
      engineState: "ready",
      // Never downgrade an actively running session.
      sessionState: prev.sessionState === "running" ? "running" : "stopped",
      initStage: "ready",
      activeEngine: nextEngine,
      loadedModelId: nextModelId,
      activeLanguage:
        nextEngine === "sherpa_onnx_streaming"
          ? inferStreamingLanguage(nextModelId) || nextLang
          : nextLang,
      error: null,
    };
  }

  if (st === "running") {
    return {
      ...prev,
      sessionState: "running",
      engineState: "ready",
      initStage: null,
      activeEngine: nextEngine,
      loadedModelId: nextModelId,
      activeLanguage: nextLang,
      error: null,
    };
  }

  if (st === "finalizing") {
    return {
      ...prev,
      sessionState: "finalizing",
    };
  }

  if (st === "stopped") {
    return {
      ...prev,
      sessionState: "stopped",
      initStage: null,
      // Keep engineState "ready" when a loaded model stays resident after stopping.
      engineState:
        prev.engineState === "initializing"
          ? prev.loadedModelId
            ? "ready"
            : "idle"
          : prev.engineState,
    };
  }

  if (st === "error") {
    return {
      ...prev,
      sessionState: "error",
      engineState: prev.engineState === "initializing" ? "error" : prev.engineState,
    };
  }

  return prev;
}

export function applyTranscriptionFinalizedEvent(prev) {
  return {
    ...prev,
    sessionState: "stopped",
    initStage: null,
    engineState:
      prev.engineState === "initializing"
        ? prev.loadedModelId
          ? "ready"
          : "idle"
        : prev.engineState,
  };
}

/**
 * Hydrates overlay state from `get_pipeline_diagnostics_command` so an overlay
 * mounted or reopened after initialization reflects the real backend state.
 */
export function applyPipelineDiagnosticsSnapshot(prev, diag) {
  if (!diag || typeof diag !== "object") return prev;

  const activeEngine =
    diag.active_engine === "sherpa_onnx_streaming" || diag.active_engine === "whisper"
      ? diag.active_engine
      : prev.activeEngine;

  const streamingModel = normalizeModelId(diag.loaded_streaming_model);
  const whisperModel = normalizeModelId(diag.loaded_whisper_model);
  const loadedModelId =
    activeEngine === "sherpa_onnx_streaming"
      ? streamingModel
      : activeEngine === "whisper"
        ? whisperModel
        : streamingModel || whisperModel;

  const hasLoadedEngine = Boolean(loadedModelId);
  const activeLanguage =
    activeEngine === "sherpa_onnx_streaming" && loadedModelId
      ? inferStreamingLanguage(loadedModelId)
      : normalizeModelId(diag.active_language) || prev.activeLanguage;

  const sessionState = diag.running
    ? "running"
    : prev.sessionState === "finalizing"
      ? "finalizing"
      : "stopped";

  const engineState = diag.running || hasLoadedEngine
    ? "ready"
    : prev.engineState === "initializing"
      ? "initializing"
      : prev.engineState === "error"
        ? "error"
        : "idle";

  return {
    ...prev,
    sessionState,
    engineState,
    initStage: diag.running ? null : hasLoadedEngine ? "ready" : prev.initStage,
    activeEngine,
    loadedModelId,
    activeLanguage,
    error: diag.last_inference_error || (engineState === "ready" ? null : prev.error),
  };
}

export function formatEngineLanguageTag({ activeEngine, loadedModelId, activeLanguage }) {
  if (activeEngine === "sherpa_onnx_streaming" && loadedModelId) {
    return loadedModelId === "indic-lekhan-hi" ? "Hindi" : "English";
  }
  if (activeEngine === "whisper" && loadedModelId) {
    if (loadedModelId === "hinglish-swift-q5_1") return "Hinglish";
    if (activeLanguage === "hi" || activeLanguage === "hindi") return "Hindi";
    if (activeLanguage === "en" || activeLanguage === "english") return "English";
  }
  return null;
}

export function formatOverlayStatusLabel(state, sessionActive = false) {
  if (!state) return sessionActive ? "Audio active" : "Audio idle";
  if (state.sessionState === "finalizing") return "Finalizing…";
  if (state.sessionState === "running") {
    const tag = formatEngineLanguageTag(state);
    return tag ? `Live transcribing (${tag})` : "Live transcribing";
  }
  if (state.engineState === "initializing") return "Initializing engine…";
  if (state.engineState === "error") return "Engine initialization failed";
  if (state.engineState === "ready") {
    const tag = formatEngineLanguageTag(state);
    const engineLabel = tag ? `Engine ready (${tag})` : "Engine ready";
    const audioLabel = sessionActive ? "Audio active" : "Audio idle";
    return `${engineLabel} · ${audioLabel}`;
  }
  return sessionActive ? "Audio active" : "Audio idle";
}
