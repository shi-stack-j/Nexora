import { useEffect, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  AudioLines,
  Check,
  CheckSquare,
  Copy,
  FileText,
  GripVertical,
  Layers,
  MessageSquareText,
  Mic,
  MicOff,
  Minus,
  RotateCcw,
  SlidersHorizontal,
  Sparkles,
  Square,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { BrandMark } from "./BrandLogo";
import { useOverlayBridge } from "../hooks/useOverlayBridge";
import { usePointerWindowDrag } from "../hooks/usePointerWindowDrag";
import { MarkdownRenderer } from "./MarkdownRenderer";
import {
  DEFAULT_LIVE_TRANSPARENCY,
  applyLiveGlassVars,
  normalizeLiveTransparency,
  resetLiveTransparency,
} from "../utils/liveTransparency";
import {
  buildSpokenAiPrompt,
  createMergeDraft,
  isUsableChunk,
  reconcileSelection,
  selectAllTranscriptIds,
  toggleSelectedId,
} from "../utils/transcriptChunkActions";
import {
  focusMainWindow,
  hideLivePanel,
  minimizeCurrentWindow,
} from "../services/tauri";

const QUICK_ACTIONS = [
  {
    key: "next",
    label: "What should I say next?",
    primary: true,
    prompt:
      "Based on the ongoing conversation and recent transcript, suggest the single best, concise, natural thing I should say next.",
  },
  {
    key: "followup",
    label: "Follow-up questions",
    prompt:
      "Suggest 3 sharp, relevant follow-up questions I can ask right now based on the transcript.",
  },
  {
    key: "recap",
    label: "Recap",
    prompt:
      "Provide a concise bullet-point recap of the key points, decisions, and open items from the conversation so far.",
  },
  {
    key: "explain",
    label: "Explain last question",
    prompt:
      "Identify and briefly explain the last question asked in the transcript, then outline a clear answer.",
  },
  {
    key: "factcheck",
    label: "Fact check",
    prompt:
      "Review the latest technical claims in the transcript and flag anything inaccurate, imprecise, or worth double-checking.",
  },
];

function formatDuration(startedAtMs) {
  if (!startedAtMs || startedAtMs <= 0) return "00:00";
  const elapsedSec = Math.max(0, Math.floor((Date.now() - startedAtMs) / 1000));
  const hrs = Math.floor(elapsedSec / 3600);
  const mins = Math.floor((elapsedSec % 3600) / 60);
  const secs = elapsedSec % 60;
  const pad = (n) => String(n).padStart(2, "0");
  return hrs > 0 ? `${pad(hrs)}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`;
}

export function LiveAssistancePanel() {
  const {
    micActive,
    systemAudioActive,
    sessionActive,
    sessionStartedAtMs,
    transcripts,
    transcriptionState,
    transcriptionError,
    messages,
    streaming,
    providerStatus,
    providerReady,
    profileSummary,
    theme,
    liveTransparency,
    setLiveTransparencyValue,
    persistLiveTransparency,
    sendQuestion,
    stopGeneration,
  } = useOverlayBridge({ withAssistant: true });

  const [elapsedLabel, setElapsedLabel] = useState(() => formatDuration(sessionStartedAtMs));
  const [activeTab, setActiveTab] = useState("insights");
  const [appearanceOpen, setAppearanceOpen] = useState(false);
  const [inputValue, setInputValue] = useState("");
  const [showJumpBtn, setShowJumpBtn] = useState(false);
  const [copiedId, setCopiedId] = useState(null);
  const [selectedIds, setSelectedIds] = useState(() => new Set());
  const [askingChunkId, setAskingChunkId] = useState(null);
  const [chunkActionError, setChunkActionError] = useState(null);
  const [mergeDraft, setMergeDraft] = useState(null);
  const [mergeError, setMergeError] = useState(null);
  const [mergeSubmitting, setMergeSubmitting] = useState(false);

  const rootRef = useRef(null);
  const appearanceBtnRef = useRef(null);
  const appearancePopoverRef = useRef(null);
  const txScrollRef = useRef(null);
  const txStickRef = useRef(true);
  const aiScrollRef = useRef(null);
  const aiStickRef = useRef(true);
  const inputRef = useRef(null);
  const submittingRef = useRef(false);

  const showTranscript = activeTab === "transcript";
  const isDefaultTransparency =
    normalizeLiveTransparency(liveTransparency) === DEFAULT_LIVE_TRANSPARENCY;

  // Apply centralized CSS custom properties directly to the Live Assistant root
  // for zero-flicker, real-time glass adjustment without touching native HWND state.
  useEffect(() => {
    applyLiveGlassVars(rootRef.current, liveTransparency, theme);
  }, [liveTransparency, theme]);

  // Close the Appearance popover on outside click or Escape key.
  useEffect(() => {
    if (!appearanceOpen) return;
    const handlePointerDown = (event) => {
      if (
        appearancePopoverRef.current?.contains(event.target) ||
        appearanceBtnRef.current?.contains(event.target)
      ) {
        return;
      }
      setAppearanceOpen(false);
    };
    const handleKeyDown = (event) => {
      if (event.key === "Escape") {
        setAppearanceOpen(false);
      }
    };
    document.addEventListener("mousedown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [appearanceOpen]);
  const usableTranscripts = transcripts.filter(isUsableChunk);
  const selectedCount = selectedIds.size;
  const allSelected = usableTranscripts.length > 0 && selectedCount === usableTranscripts.length;
  const micSegmentCount = transcripts.filter((s) => s.source === "microphone").length;
  const sysSegmentCount = transcripts.filter((s) => s.source === "system").length;
  const latestTranscript = transcripts.length > 0 ? transcripts[transcripts.length - 1] : null;

  // Keep selections valid across live updates without ever auto-selecting new chunks.
  useEffect(() => {
    setSelectedIds((prev) => reconcileSelection(prev, transcripts));
  }, [transcripts]);

  useEffect(() => {
    setElapsedLabel(formatDuration(sessionStartedAtMs));
    if (!sessionActive && !sessionStartedAtMs) return;
    const timer = setInterval(() => {
      setElapsedLabel(formatDuration(sessionStartedAtMs));
    }, 1000);
    return () => clearInterval(timer);
  }, [sessionActive, sessionStartedAtMs]);

  useEffect(() => {
    if (!showTranscript || !txStickRef.current) return;
    const el = txScrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [showTranscript, transcripts.length]);

  useEffect(() => {
    if (showTranscript || !aiStickRef.current) return;
    const el = aiScrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [messages, showTranscript]);

  const handleAiScroll = () => {
    const el = aiScrollRef.current;
    if (!el) return;
    aiStickRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 64;
  };

  const handleTxScroll = () => {
    const el = txScrollRef.current;
    if (!el) return;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
    txStickRef.current = nearBottom;
    setShowJumpBtn(!nearBottom);
  };

  const jumpToLatestTx = () => {
    const el = txScrollRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
      txStickRef.current = true;
      setShowJumpBtn(false);
    }
  };

  const buildContextPrompt = (instruction) => {
    const recent = transcripts.slice(-16);
    if (recent.length === 0) return instruction;
    const formatted = recent.map((seg) => {
      const speaker = seg.source === "microphone" ? "Me" : "Other";
      return `[${seg.timestamp}] ${speaker}: ${seg.text}`;
    });
    return `${instruction}\n\nRecent live transcript:\n${formatted.join("\n")}`;
  };

  const runQuickAction = (action) => {
    if (streaming) return;
    sendQuestion(buildContextPrompt(action.prompt), { label: action.label });
  };

  const handleToggleChunk = (id) => {
    setSelectedIds((prev) => toggleSelectedId(prev, id));
  };

  const handleSelectAllToggle = () => {
    if (allSelected) setSelectedIds(new Set());
    else setSelectedIds(selectAllTranscriptIds(transcripts));
  };

  const handleClearSelection = () => {
    setSelectedIds(new Set());
  };

  const handleOpenMergePreview = () => {
    setMergeError(null);
    const draft = createMergeDraft(transcripts, selectedIds);
    if (!draft.text || draft.sourceCount === 0) {
      setChunkActionError("Select at least one non-empty transcript chunk to merge.");
      return;
    }
    setChunkActionError(null);
    setMergeDraft(draft);
  };

  const handleAskChunk = async (seg) => {
    if (!isUsableChunk(seg) || streaming || submittingRef.current) return;
    const prompt = buildSpokenAiPrompt(seg.text);
    if (!prompt) return;
    submittingRef.current = true;
    setAskingChunkId(seg.id);
    setChunkActionError(null);
    try {
      const res = await sendQuestion(prompt, { label: seg.text.trim() });
      if (res?.ok) {
        setActiveTab("insights");
      } else if (res?.error) {
        setChunkActionError(res.error);
      }
    } finally {
      submittingRef.current = false;
      setAskingChunkId(null);
    }
  };

  const handleSubmitMergedDraft = async () => {
    if (!mergeDraft || streaming || submittingRef.current) return;
    const trimmed = mergeDraft.text.trim();
    if (!trimmed) {
      setMergeError("Draft is empty. Enter or restore text before asking AI.");
      return;
    }
    const prompt = buildSpokenAiPrompt(trimmed);
    if (!prompt) {
      setMergeError("Draft is empty. Enter or restore text before asking AI.");
      return;
    }
    submittingRef.current = true;
    setMergeSubmitting(true);
    setMergeError(null);
    try {
      const res = await sendQuestion(prompt, { label: trimmed });
      if (res?.ok) {
        setSelectedIds(new Set());
        setMergeDraft(null);
        setActiveTab("insights");
      } else {
        // Preserve edited draft on failure so the user never loses edits.
        setMergeError(res?.error || "Failed to send request. Your draft has been preserved.");
      }
    } finally {
      submittingRef.current = false;
      setMergeSubmitting(false);
    }
  };

  const handleSend = () => {
    const trimmed = inputValue.trim();
    if (!trimmed || streaming) return;
    sendQuestion(buildContextPrompt(trimmed), { label: trimmed });
    setInputValue("");
    if (inputRef.current) inputRef.current.style.height = "auto";
  };

  const handleCopy = async (id, text) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1400);
    } catch {
      // Ignore clipboard permission errors
    }
  };

  const dragHandlers = usePointerWindowDrag();

  const handleInputKeyDown = (e) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      handleSend();
    } else if (e.key === "Tab" && !inputValue.trim() && !streaming) {
      e.preventDefault();
      runQuickAction(QUICK_ACTIONS[0]);
    }
  };

  return (
    <div ref={rootRef} className="ol-root">
      <div className="ol-shell" role="region" aria-label="Live Assistance">
        {/* Cluely-inspired compact floating navigation header */}
        <header className="ol-header">
          <button
            type="button"
            className="ow-grip"
            {...dragHandlers}
            aria-label="Drag Live Assistance panel"
            title="Drag to move"
          >
            <GripVertical size={14} strokeWidth={1.8} />
          </button>

          <button
            type="button"
            className="ow-brand"
            onClick={() => focusMainWindow().catch(() => {})}
            title="Open main dashboard"
          >
            <span className="ow-logo" aria-hidden="true">
              <BrandMark size={14} />
            </span>
            <span className="ow-brand-text">Live Assistance</span>
          </button>

          <div className="ol-header-drag" {...dragHandlers} />

          {/* Audio indicators + shared session timer */}
          <div className="ow-audio-status">
            <span
              className={`ow-indicator ${micActive ? "ow-indicator--live" : ""}`}
              title={micActive ? "Microphone active" : "Microphone off"}
            >
              {micActive ? <Mic size={11} /> : <MicOff size={11} />}
            </span>
            <span
              className={`ow-indicator ${systemAudioActive ? "ow-indicator--live" : ""}`}
              title={systemAudioActive ? "System audio active" : "System audio off"}
            >
              {systemAudioActive ? <Volume2 size={11} /> : <VolumeX size={11} />}
            </span>
          </div>

          <span
            className={`ol-timer mono ${sessionActive ? "ol-timer--live" : ""}`}
            aria-label="Session duration"
          >
            {sessionActive && <span className="ow-pulse-dot" aria-hidden="true" />}
            <span>{elapsedLabel}</span>
          </span>

          {/* Explicit 2-tab switcher: Insights vs Live Transcript */}
          <div className="ol-tabs" role="tablist" aria-label="Live Assistance views">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "insights"}
              className={`ol-tab ${activeTab === "insights" ? "ol-tab--active" : ""}`}
              onClick={() => setActiveTab("insights")}
              title="View live audio insights and AI suggestions"
            >
              <Sparkles size={11} />
              <span>Insights</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "transcript"}
              className={`ol-tab ${activeTab === "transcript" ? "ol-tab--active" : ""}`}
              onClick={() => setActiveTab("transcript")}
              title="View live Whisper audio transcript"
            >
              <FileText size={11} />
              <span>Transcript</span>
              {transcripts.length > 0 && (
                <span className="ol-count mono">{transcripts.length}</span>
              )}
            </button>
          </div>

          <button
            ref={appearanceBtnRef}
            type="button"
            className={`ow-icon-btn ${appearanceOpen ? "ow-icon-btn--active" : ""}`}
            onClick={() => setAppearanceOpen((open) => !open)}
            title="Appearance & transparency"
            aria-label="Appearance & transparency"
            aria-expanded={appearanceOpen}
            aria-haspopup="dialog"
          >
            <SlidersHorizontal size={13} />
          </button>
          <button
            type="button"
            className="ow-icon-btn"
            onClick={() => minimizeCurrentWindow().catch(() => {})}
            title="Minimize"
            aria-label="Minimize panel"
          >
            <Minus size={13} />
          </button>
          <button
            type="button"
            className="ow-icon-btn"
            onClick={() => hideLivePanel().catch(() => {})}
            title="Hide panel (keeps session alive)"
            aria-label="Hide panel"
          >
            <X size={13} />
          </button>
        </header>

        {appearanceOpen && (
          <div
            ref={appearancePopoverRef}
            className="ol-appearance-popover"
            role="dialog"
            aria-label="Live Assistant appearance settings"
          >
            <div className="ol-appearance-popover__head">
              <span className="ol-appearance-popover__title">Appearance</span>
              <button
                type="button"
                className="ol-appearance-reset"
                disabled={isDefaultTransparency}
                onClick={() => setLiveTransparencyValue(resetLiveTransparency(), { immediate: true })}
                title={`Reset transparency to default (${DEFAULT_LIVE_TRANSPARENCY}%)`}
              >
                <RotateCcw size={10} aria-hidden="true" />
                <span>Reset</span>
              </button>
            </div>

            <div className="ol-appearance-row">
              <label htmlFor="ol-transparency-slider" className="ol-appearance-label">
                Transparency
              </label>
              <span className="ol-appearance-value mono" aria-live="polite">
                {normalizeLiveTransparency(liveTransparency)}%
              </span>
            </div>

            <input
              id="ol-transparency-slider"
              type="range"
              min={0}
              max={100}
              step={1}
              value={normalizeLiveTransparency(liveTransparency)}
              onChange={(e) => {
                const next = Number(e.target.value);
                applyLiveGlassVars(rootRef.current, next, theme);
                setLiveTransparencyValue(next);
              }}
              onPointerUp={(e) => persistLiveTransparency(Number(e.currentTarget.value))}
              onKeyUp={(e) => {
                if (
                  e.key.startsWith("Arrow") ||
                  e.key === "Home" ||
                  e.key === "End" ||
                  e.key === "PageUp" ||
                  e.key === "PageDown"
                ) {
                  persistLiveTransparency(Number(e.currentTarget.value));
                }
              }}
              aria-label="Live Assistant transparency"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={normalizeLiveTransparency(liveTransparency)}
              aria-valuetext={`${normalizeLiveTransparency(liveTransparency)}% transparent`}
              className="ol-slider"
              style={{ "--ol-slider-pct": `${normalizeLiveTransparency(liveTransparency)}%` }}
            />

            <div className="ol-appearance-endpoints">
              <span>Less transparent</span>
              <span>More transparent</span>
            </div>

            <p className="ol-appearance-hint">
              Adjusts glass tint only; text and icons remain fully opaque.
            </p>
          </div>
        )}

        {/* Sub-status strip */}
        <div className="ol-subbar">
          <span className="ol-subbar__item" title={providerStatus.tooltip}>
            <span
              className={`ol-status-dot ${
                providerStatus.state === "error"
                  ? "ol-status-dot--err"
                  : providerStatus.configured
                    ? "ol-status-dot--ok"
                    : "ol-status-dot--warn"
              }`}
            />
            <span>{providerStatus.headerLabel}</span>
            {profileSummary?.enabled && profileSummary.active_sections?.length > 0 && (
              <span
                className="mono"
                style={{ opacity: 0.72, fontSize: 10 }}
                title={`Active context: ${profileSummary.active_sections.join(", ")}`}
              >
                · Context ({profileSummary.active_sections.length})
              </span>
            )}
          </span>
          <span className="ol-subbar__item mono">
            {transcriptionState === "initializing"
              ? "Initializing engine…"
              : transcriptionState === "error"
                ? "Engine error"
                : transcriptionState === "finalizing"
                  ? "Finalizing…"
                  : transcriptionState === "running"
                    ? "Live transcribing"
                    : sessionActive
                      ? "Audio active"
                      : "Audio idle"}{" "}
            · {transcripts.length} segment
            {transcripts.length === 1 ? "" : "s"}
          </span>
        </div>

        {/* Main body: switches cleanly between Live Insights cards and Live Transcript */}
        <div className="ol-body">
          {showTranscript ? (
            <div className="ol-pane ol-pane--transcript">
              {usableTranscripts.length > 0 && (
                <div className="ol-tx-toolbar" role="toolbar" aria-label="Transcript selection actions">
                  <div className="ol-tx-toolbar__left">
                    <button
                      type="button"
                      className="ol-tx-tool-btn"
                      onClick={handleSelectAllToggle}
                      title={allSelected ? "Deselect all transcript chunks" : "Select all transcript chunks"}
                    >
                      <CheckSquare size={11} />
                      <span>{allSelected ? "Deselect All" : "Select All"}</span>
                    </button>
                    {selectedCount > 0 && (
                      <button
                        type="button"
                        className="ol-tx-tool-btn"
                        onClick={handleClearSelection}
                        title="Clear selected chunks"
                      >
                        <X size={11} />
                        <span>Clear</span>
                      </button>
                    )}
                    <span className="ol-tx-selected-count mono">
                      {selectedCount} selected
                    </span>
                  </div>
                  <button
                    type="button"
                    disabled={selectedCount === 0}
                    className="ol-tx-merge-btn"
                    onClick={handleOpenMergePreview}
                    title="Combine selected chunks into an editable draft before sending to AI"
                  >
                    <Layers size={11} />
                    <span>Merge Selected</span>
                  </button>
                </div>
              )}

              <div ref={txScrollRef} onScroll={handleTxScroll} className="ol-scroll">
                {transcriptionError && (
                  <div className="ol-card ol-card--notice">{transcriptionError}</div>
                )}
                {chunkActionError && (
                  <div className="ol-card ol-card--notice ol-tx-inline-error">
                    <span>{chunkActionError}</span>
                    <button
                      type="button"
                      className="ow-icon-btn"
                      onClick={() => setChunkActionError(null)}
                      aria-label="Dismiss error"
                    >
                      <X size={11} />
                    </button>
                  </div>
                )}

                {transcripts.length === 0 ? (
                  <div className="ol-empty">
                    <div className="ol-empty__icon">
                      <MessageSquareText size={18} />
                    </div>
                    <div className="ol-empty__title">No transcript segments yet</div>
                    <div className="ol-empty__desc">
                      Click Start in the floating bar or dashboard to initialize the selected speech engine and stream live microphone and system audio here.
                    </div>
                  </div>
                ) : (
                  transcripts.map((seg) => {
                    const usable = isUsableChunk(seg);
                    const isSelected = selectedIds.has(seg.id);
                    const isAskingThis = askingChunkId === seg.id;
                    return (
                      <div
                        key={seg.id}
                        className={`ol-tx-row ${seg.is_final ? "" : "ol-tx-row--provisional"} ${
                          isSelected ? "ol-tx-row--selected" : ""
                        }`}
                      >
                        <div className="ol-tx-row__head">
                          <div className="ol-tx-row__meta">
                            {usable && (
                              <input
                                type="checkbox"
                                checked={isSelected}
                                onChange={() => handleToggleChunk(seg.id)}
                                className="ol-tx-check"
                                aria-label={`Select transcript chunk from ${seg.source === "microphone" ? "Microphone" : "System Audio"} at ${seg.timestamp}`}
                              />
                            )}
                            <span
                              className={`ol-speaker ${
                                seg.source === "microphone" ? "ol-speaker--mic" : "ol-speaker--sys"
                              }`}
                            >
                              {seg.source === "microphone" ? "You · Mic" : "Other · System"}
                              {!seg.is_final ? " · Live" : ""}
                            </span>
                            <span className="ol-tx-row__time mono">{seg.timestamp}</span>
                          </div>
                          {usable && (
                            <button
                              type="button"
                              disabled={streaming || Boolean(askingChunkId)}
                              onClick={() => handleAskChunk(seg)}
                              className="ol-tx-ask-btn"
                              title={
                                streaming
                                  ? "Wait for the current AI response to finish"
                                  : "Send this transcript chunk directly to AI"
                              }
                            >
                              <Sparkles size={10} />
                              <span>{isAskingThis ? "Sending…" : "Ask AI"}</span>
                            </button>
                          )}
                        </div>
                        <p className="ol-tx-row__text">
                          {!seg.is_final && (seg.confirmed_text || seg.provisional_text) ? (
                            <>
                              {seg.confirmed_text && <span>{seg.confirmed_text}</span>}
                              {seg.confirmed_text && seg.provisional_text && " "}
                              {seg.provisional_text && (
                                <span style={{ opacity: 0.72, fontStyle: "italic" }}>
                                  {seg.provisional_text}
                                </span>
                              )}
                            </>
                          ) : (
                            seg.text
                          )}
                        </p>
                      </div>
                    );
                  })
                )}
              </div>

              {mergeDraft && (
                <div className="ol-merge-overlay" role="dialog" aria-modal="true" aria-label="Edit merged transcript">
                  <div className="ol-merge-card">
                    <div className="ol-merge-card__head">
                      <div className="ol-merge-card__title-group">
                        <Layers size={13} />
                        <span>Merge &amp; Edit</span>
                        <span className="ol-count mono">
                          {mergeDraft.sourceCount} chunk{mergeDraft.sourceCount === 1 ? "" : "s"}
                        </span>
                      </div>
                      <button
                        type="button"
                        className="ow-icon-btn"
                        onClick={() => {
                          setMergeDraft(null);
                          setMergeError(null);
                        }}
                        aria-label="Cancel merge preview"
                      >
                        <X size={13} />
                      </button>
                    </div>
                    <p className="ol-merge-card__hint">
                      Review and fix any transcription errors before sending. Original transcript chunks remain unchanged.
                    </p>
                    <textarea
                      value={mergeDraft.text}
                      onChange={(e) => {
                        const val = e.target.value;
                        setMergeDraft((prev) => (prev ? { ...prev, text: val } : prev));
                        if (mergeError) setMergeError(null);
                      }}
                      rows={5}
                      aria-label="Merged transcript draft"
                      placeholder="Edit combined text…"
                      className="ol-merge-textarea"
                      autoComplete="off"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      writingsuggestions="false"
                    />
                    {mergeError && (
                      <div className="ol-merge-error" role="alert">
                        {mergeError}
                      </div>
                    )}
                    <div className="ol-merge-card__foot">
                      <span className="mono ol-tx-row__time">
                        {mergeDraft.text.trim().length} chars
                      </span>
                      <div className="ol-merge-card__actions">
                        <button
                          type="button"
                          className="ol-tx-tool-btn"
                          onClick={() => {
                            setMergeDraft(null);
                            setMergeError(null);
                          }}
                          disabled={mergeSubmitting}
                        >
                          Cancel
                        </button>
                        <button
                          type="button"
                          className="ol-tx-merge-btn"
                          disabled={
                            mergeSubmitting || streaming || !mergeDraft.text.trim()
                          }
                          onClick={handleSubmitMergedDraft}
                        >
                          <Sparkles size={11} />
                          <span>{mergeSubmitting ? "Sending…" : "Ask AI"}</span>
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              )}

              {showJumpBtn && (
                <button type="button" className="ol-jump" onClick={jumpToLatestTx}>
                  <ArrowDown size={11} />
                  <span>Jump to latest</span>
                </button>
              )}
            </div>
          ) : (
            <div ref={aiScrollRef} onScroll={handleAiScroll} className="ol-scroll">
              {/* Live Audio Context derived strictly from TranscriptStore (never chat messages) */}
              <div className="ol-context-card" aria-label="Live audio transcript context">
                <div className="ol-context-card__head">
                  <span className="ol-context-card__title">
                    <AudioLines size={11} />
                    <span>Live Audio Context</span>
                  </span>
                  <span className="ol-context-card__meta mono">
                    Mic {micSegmentCount} · Sys {sysSegmentCount}
                  </span>
                </div>
                {latestTranscript ? (
                  <p className="ol-context-card__text">
                    <span
                      className={`ol-speaker ${
                        latestTranscript.source === "microphone"
                          ? "ol-speaker--mic"
                          : "ol-speaker--sys"
                      }`}
                    >
                      {latestTranscript.source === "microphone" ? "You" : "Other"}
                      {!latestTranscript.is_final ? " · Live" : ""}
                    </span>{" "}
                    <span>{latestTranscript.text}</span>
                  </p>
                ) : (
                  <p className="ol-context-card__empty">
                    {transcriptionError
                      ? transcriptionError
                      : sessionActive
                        ? "Listening for speech… Live Whisper segments will appear here."
                        : "Audio idle. Start capture to feed live transcript into Insights."}
                  </p>
                )}
              </div>

              {(!providerReady || providerStatus.state === "error") && (
                <div className="ol-card ol-card--notice">
                  <span>{providerStatus.tooltip} No simulated responses are shown.</span>
                </div>
              )}

              {messages.length === 0 ? (
                <div className="ol-empty">
                  <div className="ol-empty__icon ol-empty__icon--accent">
                    <Sparkles size={18} />
                  </div>
                  <div className="ol-empty__title">Live Insights ready</div>
                  <div className="ol-empty__desc">
                    Press <kbd className="ol-kbd">Tab</kbd> or pick a quick action below to query your configured LLM with the live conversation context.
                  </div>
                </div>
              ) : (
                messages.map((msg) => {
                  if (msg.sender === "user") {
                    return (
                      <div key={msg.id} className="ol-query-pill">
                        <span>{msg.text}</span>
                      </div>
                    );
                  }
                  if (msg.sender === "notice") {
                    return (
                      <div key={msg.id} className="ol-card ol-card--notice">
                        {msg.text}
                      </div>
                    );
                  }
                  return (
                    <article key={msg.id} className="ol-card ol-card--answer">
                      <div className="ol-card__head">
                        <span className="ol-card__label">
                          <Sparkles size={11} />
                          <span>{msg.streaming ? "Generating…" : "VeilCopilot Suggestion"}</span>
                        </span>
                        {msg.text && !msg.streaming && (
                          <button
                            type="button"
                            className="ow-icon-btn ol-copy-btn"
                            onClick={() => handleCopy(msg.id, msg.text)}
                            title="Copy response"
                            aria-label="Copy response"
                          >
                            {copiedId === msg.id ? <Check size={12} /> : <Copy size={12} />}
                          </button>
                        )}
                      </div>
                      <div className="ol-card__text">
                        {msg.text ? (
                          <MarkdownRenderer
                            content={msg.text}
                            streaming={Boolean(msg.streaming)}
                            compact
                          />
                        ) : msg.streaming ? (
                          "Thinking…"
                        ) : (
                          ""
                        )}
                      </div>
                      {(msg.routedVia || msg.model) && (
                        <div className="ol-card__foot mono">
                          {msg.routedVia || msg.model}
                        </div>
                      )}
                    </article>
                  );
                })
              )}
            </div>
          )}
        </div>

        {/* Cluely-style Quick Actions Row */}
        <div className="ol-quick-row" role="group" aria-label="Quick assistance actions">
          {QUICK_ACTIONS.map((action) => (
            <button
              key={action.key}
              type="button"
              disabled={streaming}
              onClick={() => runQuickAction(action)}
              className={`ol-chip ${action.primary ? "ol-chip--primary" : ""}`}
            >
              {action.primary && <Sparkles size={11} aria-hidden="true" />}
              <span>{action.label}</span>
            </button>
          ))}
        </div>

        {/* Bottom-anchored Ask AI Composer */}
        <form
          className="ol-composer"
          autoComplete="off"
          onSubmit={(e) => {
            e.preventDefault();
            handleSend();
          }}
        >
          <textarea
            ref={inputRef}
            rows={1}
            value={inputValue}
            onChange={(e) => {
              setInputValue(e.target.value);
              e.target.style.height = "auto";
              e.target.style.height = `${Math.min(e.target.scrollHeight, 96)}px`;
            }}
            onKeyDown={handleInputKeyDown}
            placeholder="Ask anything about this conversation…"
            aria-label="Ask AI about the current conversation"
            className="ol-composer__input"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            writingsuggestions="false"
          />

          <div className="ol-composer__right">
            <span className="ol-composer__hint">
              <kbd className="ol-kbd">Tab</kbd> reply
            </span>
            {streaming ? (
              <button
                type="button"
                className="ol-stop-btn"
                onClick={stopGeneration}
                title="Stop generation"
              >
                <Square size={10} fill="currentColor" />
                <span>Stop</span>
              </button>
            ) : (
              <button
                type="submit"
                disabled={!inputValue.trim()}
                className="ol-send-btn"
                title="Send question"
                aria-label="Send question"
              >
                <ArrowUp size={13} strokeWidth={2.2} />
              </button>
            )}
          </div>
        </form>
      </div>
    </div>
  );
}
