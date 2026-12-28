import test from "node:test";
import assert from "node:assert/strict";
import {
  INITIAL_OVERLAY_TX_STATE,
  applyPipelineDiagnosticsSnapshot,
  applyStreamingInitEvent,
  applyTranscriptionFinalizedEvent,
  applyTranscriptionStatusEvent,
  deriveLegacyTranscriptionState,
  formatOverlayStatusLabel,
} from "./overlayTranscriptionState.js";

test("streaming init intermediate stages transition to ready and clear errors", () => {
  let state = { ...INITIAL_OVERLAY_TX_STATE, error: "previous error", engineState: "error" };

  for (const stage of [
    "requested",
    "model_path_resolved",
    "model_files_validated",
    "recognizer_starting",
    "recognizer_ready",
    "stream_verified",
  ]) {
    state = applyStreamingInitEvent(state, {
      model_id: "zipformer-en-2023-06-26",
      stage,
      error: null,
    });
    assert.equal(state.engineState, "initializing");
    assert.equal(state.sessionState, "stopped");
    assert.equal(state.initStage, stage);
    assert.equal(state.error, null);
    assert.equal(deriveLegacyTranscriptionState(state), "initializing");
  }

  state = applyStreamingInitEvent(state, {
    model_id: "zipformer-en-2023-06-26",
    stage: "ready",
    error: null,
  });
  assert.equal(state.engineState, "ready");
  assert.equal(state.sessionState, "stopped");
  assert.equal(state.loadedModelId, "zipformer-en-2023-06-26");
  assert.equal(state.activeLanguage, "en");
  assert.equal(state.error, null);
  assert.equal(deriveLegacyTranscriptionState(state), "ready");
  assert.equal(formatOverlayStatusLabel(state, false), "Engine ready (English) · Audio idle");
});

test("streaming init failure preserves backend error message", () => {
  let state = applyStreamingInitEvent(INITIAL_OVERLAY_TX_STATE, {
    model_id: "indic-lekhan-hi",
    stage: "recognizer_starting",
    error: null,
  });
  state = applyStreamingInitEvent(state, {
    model_id: "indic-lekhan-hi",
    stage: "failed",
    error: "Streaming ASR initialization failed: missing encoder.int8.onnx",
  });

  assert.equal(state.engineState, "error");
  assert.equal(state.sessionState, "error");
  assert.equal(state.error, "Streaming ASR initialization failed: missing encoder.int8.onnx");
  assert.equal(formatOverlayStatusLabel(state, false), "Engine initialization failed");
});

test("late ready event never downgrades an actively running session", () => {
  const running = applyTranscriptionStatusEvent(INITIAL_OVERLAY_TX_STATE, {
    state: "running",
    active_engine: "sherpa_onnx_streaming",
    model_id: "indic-lekhan-hi",
    active_language: "hi",
  });
  assert.equal(running.sessionState, "running");
  assert.equal(running.engineState, "ready");

  const afterLateInitReady = applyStreamingInitEvent(running, {
    model_id: "indic-lekhan-hi",
    stage: "ready",
    error: null,
  });
  assert.equal(afterLateInitReady.sessionState, "running");
  assert.equal(afterLateInitReady.engineState, "ready");
  assert.equal(formatOverlayStatusLabel(afterLateInitReady, true), "Live transcribing (Hindi)");

  const afterLateStatusReady = applyTranscriptionStatusEvent(running, {
    state: "ready",
    active_engine: "sherpa_onnx_streaming",
    model_id: "indic-lekhan-hi",
    active_language: "hi",
  });
  assert.equal(afterLateStatusReady.sessionState, "running");
  assert.equal(afterLateStatusReady.engineState, "ready");
});

test("English and Hindi initialization both reach ready, and Hindi -> English switch refreshes overlays", () => {
  let state = applyStreamingInitEvent(INITIAL_OVERLAY_TX_STATE, {
    model_id: "zipformer-en-2023-06-26",
    stage: "ready",
    error: null,
  });
  assert.equal(state.engineState, "ready");
  assert.equal(state.loadedModelId, "zipformer-en-2023-06-26");
  assert.equal(state.activeLanguage, "en");
  assert.equal(formatOverlayStatusLabel(state, false), "Engine ready (English) · Audio idle");

  // Switch EN -> HI
  state = applyStreamingInitEvent(state, {
    model_id: "indic-lekhan-hi",
    stage: "recognizer_starting",
    error: null,
  });
  assert.equal(state.engineState, "initializing");
  state = applyStreamingInitEvent(state, {
    model_id: "indic-lekhan-hi",
    stage: "ready",
    error: null,
  });
  assert.equal(state.engineState, "ready");
  assert.equal(state.loadedModelId, "indic-lekhan-hi");
  assert.equal(state.activeLanguage, "hi");
  assert.equal(formatOverlayStatusLabel(state, false), "Engine ready (Hindi) · Audio idle");

  // Switch HI -> EN
  state = applyStreamingInitEvent(state, {
    model_id: "zipformer-en-2023-06-26",
    stage: "requested",
    error: null,
  });
  assert.equal(state.engineState, "initializing");
  state = applyStreamingInitEvent(state, {
    model_id: "zipformer-en-2023-06-26",
    stage: "ready",
    error: null,
  });
  assert.equal(state.engineState, "ready");
  assert.equal(state.loadedModelId, "zipformer-en-2023-06-26");
  assert.equal(state.activeLanguage, "en");
  assert.equal(formatOverlayStatusLabel(state, false), "Engine ready (English) · Audio idle");
});

test("overlay mount hydration restores ready state from pipeline diagnostics", () => {
  const hydrated = applyPipelineDiagnosticsSnapshot(INITIAL_OVERLAY_TX_STATE, {
    running: false,
    active_engine: "sherpa_onnx_streaming",
    loaded_streaming_model: "indic-lekhan-hi",
    loaded_whisper_model: null,
    active_language: "hi",
    last_inference_error: null,
  });
  assert.equal(hydrated.engineState, "ready");
  assert.equal(hydrated.sessionState, "stopped");
  assert.equal(hydrated.loadedModelId, "indic-lekhan-hi");
  assert.equal(hydrated.activeLanguage, "hi");
  assert.equal(formatOverlayStatusLabel(hydrated, false), "Engine ready (Hindi) · Audio idle");

  // After starting and stopping a session, engine remains ready.
  const started = applyTranscriptionStatusEvent(hydrated, {
    state: "running",
    active_engine: "sherpa_onnx_streaming",
    model_id: "indic-lekhan-hi",
    active_language: "hi",
  });
  assert.equal(started.sessionState, "running");
  assert.equal(formatOverlayStatusLabel(started, true), "Live transcribing (Hindi)");

  const stopped = applyTranscriptionFinalizedEvent(
    applyTranscriptionStatusEvent(started, { state: "stopped" }),
  );
  assert.equal(stopped.sessionState, "stopped");
  assert.equal(stopped.engineState, "ready");
  assert.equal(formatOverlayStatusLabel(stopped, false), "Engine ready (Hindi) · Audio idle");
});
