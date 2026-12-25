import { useEffect, useState } from "react";
import {
  EyeOff,
  GripVertical,
  Mic,
  MicOff,
  Sparkles,
  Square,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { BrandMark } from "./BrandLogo";
import { useOverlayBridge } from "../hooks/useOverlayBridge";
import { usePointerWindowDrag } from "../hooks/usePointerWindowDrag";
import {
  focusMainWindow,
  hideWidgetWindow,
  toggleLivePanel,
} from "../services/tauri";

function formatDuration(startedAtMs) {
  if (!startedAtMs || startedAtMs <= 0) return "00:00";
  const elapsedSec = Math.max(0, Math.floor((Date.now() - startedAtMs) / 1000));
  const hrs = Math.floor(elapsedSec / 3600);
  const mins = Math.floor((elapsedSec % 3600) / 60);
  const secs = elapsedSec % 60;
  const pad = (n) => String(n).padStart(2, "0");
  return hrs > 0 ? `${pad(hrs)}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`;
}

export function FloatingWidget() {
  const {
    micActive,
    systemAudioActive,
    sessionActive,
    sessionBusy,
    micBusy,
    systemBusy,
    sessionStartedAtMs,
    actionError,
    toggleSession,
    toggleMic,
    toggleSystemAudio,
    latestSegment,
    transcriptionState,
  } = useOverlayBridge({ withAssistant: false });

  const dragHandlers = usePointerWindowDrag();
  const [elapsedLabel, setElapsedLabel] = useState(() => formatDuration(sessionStartedAtMs));

  useEffect(() => {
    setElapsedLabel(formatDuration(sessionStartedAtMs));
    if (!sessionActive && !sessionStartedAtMs) return;
    const timer = setInterval(() => {
      setElapsedLabel(formatDuration(sessionStartedAtMs));
    }, 1000);
    return () => clearInterval(timer);
  }, [sessionActive, sessionStartedAtMs]);

  return (
    <div className="ow-root">
      <div
        className="ow-bar"
        role="toolbar"
        aria-label="Nexora floating bar"
        title={actionError || undefined}
      >
        {/* 6-dot drag grip */}
        <button
          type="button"
          className="ow-grip"
          {...dragHandlers}
          aria-label="Drag floating widget"
          title="Drag to move"
        >
          <GripVertical size={14} strokeWidth={1.8} />
        </button>

        {/* Brand emblem -> opens/focuses main dashboard */}
        <button
          type="button"
          className="ow-brand"
          onClick={() => focusMainWindow().catch(() => {})}
          title="Open main dashboard"
        >
          <span className="ow-logo" aria-hidden="true">
            <BrandMark size={14} />
          </span>
          <span className="ow-brand-text">Nexora</span>
        </button>

        <span className="ow-sep" aria-hidden="true" />

        {/* Existing microphone & speaker buttons — independent ON/OFF capture toggles */}
        <div className="ow-audio-status" role="group" aria-label="Independent audio capture controls">
          <button
            type="button"
            disabled={micBusy || sessionBusy}
            aria-pressed={micActive}
            onClick={toggleMic}
            className={`ow-indicator ${micActive ? "ow-indicator--live" : ""}`}
            title={
              micActive
                ? "Microphone ON — click to turn off"
                : "Microphone OFF — click to turn on"
            }
            aria-label={micActive ? "Turn microphone off" : "Turn microphone on"}
          >
            {micActive ? <Mic size={12} strokeWidth={2} /> : <MicOff size={12} strokeWidth={1.9} />}
          </button>
          <button
            type="button"
            disabled={systemBusy || sessionBusy}
            aria-pressed={systemAudioActive}
            onClick={toggleSystemAudio}
            className={`ow-indicator ${systemAudioActive ? "ow-indicator--live" : ""}`}
            title={
              systemAudioActive
                ? "System audio ON — click to turn off"
                : "System audio OFF — click to turn on"
            }
            aria-label={systemAudioActive ? "Turn system audio off" : "Turn system audio on"}
          >
            {systemAudioActive ? (
              <Volume2 size={12} strokeWidth={2} />
            ) : (
              <VolumeX size={12} strokeWidth={1.9} />
            )}
          </button>
        </div>

        <div className="ow-drag-spacer" {...dragHandlers} />

        {/* Session Start / Active Timer Stop Pill (Cluely-style primary action) */}
        <button
          type="button"
          disabled={sessionBusy}
          onClick={toggleSession}
          className={`ow-session-btn ${sessionActive ? "ow-session-btn--active" : ""}`}
          title={sessionActive ? "Stop audio session" : "Start audio session"}
        >
          {sessionActive ? (
            <>
              <span className="ow-pulse-dot" aria-hidden="true" />
              <span className="mono ow-timer-text">{elapsedLabel}</span>
              <Square size={9} fill="currentColor" aria-hidden="true" />
            </>
          ) : (
            <span>{sessionBusy ? "Starting…" : "Start"}</span>
          )}
        </button>

        {/* Live Assistance toggle */}
        <button
          type="button"
          className="ow-assist-btn"
          onClick={() => toggleLivePanel().catch(() => {})}
          title="Open or hide Live Assistance"
        >
          <Sparkles size={12} strokeWidth={2} />
          <span>Assist</span>
        </button>

        <span className="ow-sep" aria-hidden="true" />

        {/* Hide & Close (both preserve session state) */}
        <button
          type="button"
          className="ow-icon-btn"
          onClick={() => hideWidgetWindow().catch(() => {})}
          title="Hide widget"
          aria-label="Hide floating widget"
        >
          <EyeOff size={13} strokeWidth={1.9} />
        </button>
        <button
          type="button"
          className="ow-icon-btn"
          onClick={() => hideWidgetWindow().catch(() => {})}
          title="Close widget (keeps session alive)"
          aria-label="Close floating widget"
        >
          <X size={13} strokeWidth={2} />
        </button>
      </div>

      {(transcriptionState === "finalizing" || latestSegment) && (
        <div
          className="ow-preview"
          role="status"
          aria-live="polite"
          onClick={() => toggleLivePanel().catch(() => {})}
          title="Click to open Live Assistance transcript"
        >
          <span
            className={`ow-preview__source ${
              transcriptionState === "finalizing"
                ? ""
                : latestSegment?.source === "microphone"
                  ? "ow-preview__source--mic"
                  : "ow-preview__source--sys"
            }`}
          >
            {transcriptionState === "finalizing"
              ? "Finalizing"
              : latestSegment && !latestSegment.is_final
                ? "Live"
                : latestSegment?.source === "microphone"
                  ? "Mic"
                  : "Sys"}
          </span>
          <span className="ow-preview__text">
            {transcriptionState === "finalizing"
              ? "Finishing pending speech…"
              : latestSegment?.text}
          </span>
        </div>
      )}
    </div>
  );
}
