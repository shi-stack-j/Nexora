import {
  CheckCircle2,
  Clock,
  Copy,
  Cpu,
  Download,
  Globe,
  HardDrive,
  Mic,
  MicOff,
  Play,
  RotateCcw,
  Square,
  Trash2,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { useApp } from "../context/AppContext";
import {
  Badge,
  Button,
  Callout,
  EmptyState,
  IconButton,
  Input,
  StatusIndicator,
} from "./ui";

const LANGUAGES = ["Hindi", "Hinglish", "English"];

const MODEL_META = {
  base: { label: "Base", sizeLabel: "~142 MB", note: "Fastest CPU inference, recommended default." },
  small: { label: "Small", sizeLabel: "~490 MB", note: "Higher accuracy; requires more RAM and CPU." },
  medium: { label: "Medium", sizeLabel: "~1.5 GB", note: "Highest accuracy; significantly heavier RAM and CPU usage." },
};

function formatMb(bytes) {
  if (typeof bytes !== "number" || Number.isNaN(bytes) || bytes < 0) return "0.0 MB";
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatTranscriptExport(segments) {
  return segments
    .map((seg) => {
      const label = seg.source === "microphone" ? "MIC" : "SYSTEM";
      const lang = seg.language || "auto";
      return `[${seg.timestamp || ""}] [${label}] [${lang}] ${seg.text}`;
    })
    .join("\n");
}

function downloadTextFile(filename, content) {
  const blob = new Blob([content], { type: "text/plain;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}

function TranscriptPanel({
  title,
  sourceKey,
  icon: Icon,
  active,
  segments,
  onClear,
  onCopy,
  onToggleCapture,
}) {
  const finalCount = segments.filter((s) => s.is_final).length;
  const interimCount = segments.length - finalCount;

  return (
    <section className="tx-panel" aria-label={title}>
      <div className="tx-panel__header">
        <div className="tx-panel__title">
          <Icon
            size={15}
            strokeWidth={1.9}
            style={{ color: active ? "var(--success-text)" : "var(--text-muted)" }}
            aria-hidden="true"
          />
          <span>{title}</span>
          <StatusIndicator
            label={active ? "Capturing" : "Idle"}
            tone={active ? "success" : "neutral"}
            pulse={active}
          />
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
          {finalCount > 0 && <Badge variant="neutral">{finalCount} final</Badge>}
          {interimCount > 0 && <Badge variant="accent">{interimCount} interim</Badge>}
          {segments.length > 0 && (
            <>
              <IconButton
                icon={Copy}
                label={`Copy ${title.toLowerCase()} transcript`}
                size="sm"
                onClick={onCopy}
              />
              <IconButton
                icon={Download}
                label={`Export ${title.toLowerCase()} transcript`}
                size="sm"
                onClick={() =>
                  downloadTextFile(
                    `${sourceKey}-transcript.txt`,
                    formatTranscriptExport(segments),
                  )
                }
              />
              <IconButton
                icon={Trash2}
                label={`Clear ${title.toLowerCase()} transcript`}
                size="sm"
                danger
                onClick={onClear}
              />
            </>
          )}
        </div>
      </div>

      <div className="tx-panel__body">
        {segments.length === 0 ? (
          <EmptyState
            icon={Icon}
            title={`No ${sourceKey === "mic" ? "microphone" : "system audio"} segments`}
            description={
              active
                ? "Audio capture is active. Initialize Whisper and start transcription to emit live segments here."
                : `Enable ${sourceKey === "mic" ? "microphone" : "system audio"} capture to begin collecting audio.`
            }
            action={
              !active && (
                <Button variant="outline" size="sm" onClick={onToggleCapture}>
                  Start {sourceKey === "mic" ? "Microphone" : "System Audio"}
                </Button>
              )
            }
          />
        ) : (
          segments.map((seg) => (
            <div
              key={seg.id}
              className={`tx-segment ${seg.is_final ? "" : "tx-segment--interim"}`}
            >
              <div className="tx-segment__meta">
                <span style={{ fontWeight: 600, textTransform: "uppercase", letterSpacing: "0.04em" }}>
                  {seg.source === "microphone" ? "Microphone" : "System Audio"}
                </span>
                <span style={{ display: "inline-flex", alignItems: "center", gap: 4 }} className="mono">
                  <Clock size={10} aria-hidden="true" />
                  {seg.timestamp}
                </span>
              </div>

              <p className="tx-segment__text">{seg.text}</p>

              <div className="tx-segment__footer">
                <Badge variant="neutral">{seg.language || "auto"}</Badge>
                <Badge variant={seg.is_final ? "success" : "accent"}>
                  {seg.is_final ? "Final" : "Interim"}
                </Badge>
              </div>
            </div>
          ))
        )}
      </div>
    </section>
  );
}

export function TranscriptionWorkspace() {
  const {
    transcripts,
    clearTranscripts,
    selectedModel,
    setSelectedModel,
    modelCatalog,
    downloadStates,
    downloadModel,
    cancelDownload,
    initializeWhisper,
    startTranscriptionSession,
    stopTranscriptionSession,
    transcriptionActive,
    transcriptionBusy,
    transcriptionStatus,
    transcriptionError,
    modelStatus,
    pipelineDiagnostics,
    activeLanguage,
    setActiveLanguage,
    initialPrompt,
    setInitialPrompt,
    captureStatus,
    micActive,
    systemAudioActive,
    startMicCapture,
    startSystemAudioCapture,
    setActiveNav,
    addToast,
  } = useApp();

  const copySegments = async (segments, label) => {
    const text = formatTranscriptExport(segments);
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      addToast({ tone: "success", title: "Transcript copied", message: `${label} copied to clipboard.` });
    } catch {
      addToast({ tone: "warning", title: "Copy failed", message: "Clipboard permission was denied." });
    }
  };

  const anyAudioActive = micActive || systemAudioActive;
  const totalSegments = transcripts.mic.length + transcripts.system.length;
  const isInitializing = transcriptionStatus === "initializing";
  const isModelNotFound = Boolean(transcriptionError && transcriptionError.includes("Model Not Found"));

  const meta = MODEL_META[selectedModel] || {
    label: selectedModel,
    sizeLabel: "Unknown size",
    note: "",
  };
  const catalogEntry = modelCatalog.find((m) => m.name === selectedModel);
  const dlState = downloadStates[selectedModel];
  const isDownloading = dlState?.status === "downloading";
  const dlFailed = dlState?.status === "failed" || dlState?.status === "cancelled";
  const modelDownloaded = Boolean(modelStatus?.model_exists || catalogEntry?.downloaded);
  const engineReady = Boolean(modelStatus?.engine_ready);

  const hasExactPercent =
    typeof dlState?.percentage === "number" && !Number.isNaN(dlState.percentage);
  const percentRounded = hasExactPercent ? Math.round(dlState.percentage) : null;

  const handleInit = async () => {
    try {
      await initializeWhisper(selectedModel);
    } catch {
      // Surfaced via transcriptionError and toast
    }
  };

  const handleStart = async () => {
    try {
      await startTranscriptionSession(selectedModel);
    } catch {
      // Surfaced via transcriptionError and toast
    }
  };

  const handleStop = async () => {
    try {
      await stopTranscriptionSession();
    } catch {
      // Surfaced via transcriptionError and toast
    }
  };

  return (
    <div className="page-scroll" style={{ display: "flex", flexDirection: "column" }}>
      <div className="page-inner page-inner--wide" style={{ flex: 1, minHeight: 0 }}>
        {/* Header */}
        <div className="page-header">
          <div>
            <h2 className="page-header__title">Live Transcription</h2>
            <p className="page-header__subtitle">
              Real-time local speech-to-text for microphone and system audio via Whisper.cpp.
            </p>
          </div>

          <div className="page-header__actions">
            <div className="lang-segmented" role="group" aria-label="Transcription language">
              <Globe
                size={13}
                strokeWidth={1.9}
                style={{ marginLeft: 7, marginRight: 3, color: "var(--text-muted)" }}
                aria-hidden="true"
              />
              {LANGUAGES.map((lang) => (
                <button
                  key={lang}
                  type="button"
                  onClick={() => setActiveLanguage(lang)}
                  className={`lang-segmented__btn ${activeLanguage === lang ? "lang-segmented__btn--active" : ""}`}
                >
                  {lang}
                </button>
              ))}
            </div>
          </div>
        </div>

        {/* Whisper Model Manager Panel */}
        <section className="model-panel" aria-label="Whisper model management">
          <div className="model-panel__top">
            <div>
              <div className="model-panel__heading">
                <HardDrive size={15} strokeWidth={1.9} aria-hidden="true" />
                <span>
                  {!modelDownloaded
                    ? "Whisper Model Not Downloaded"
                    : engineReady
                      ? `Whisper Ready — ${meta.label}`
                      : `Whisper Model Downloaded — ${meta.label}`}
                </span>
                <Badge variant={engineReady ? "success" : modelDownloaded ? "neutral" : "warning"}>
                  {engineReady ? "Engine Ready" : modelDownloaded ? "Not Loaded" : meta.sizeLabel}
                </Badge>
              </div>
              <p className="model-panel__sub">
                Model file: <span className="mono">{`ggml-${selectedModel}.bin`}</span> ({meta.sizeLabel}) — {meta.note}
                {modelStatus?.model_path && (
                  <>
                    <br />
                    Storage path: <span className="mono">{modelStatus.model_path}</span>
                  </>
                )}
              </p>
            </div>

            <div className="model-pills" role="group" aria-label="Whisper model size">
              {["base", "small", "medium"].map((name) => {
                const itemMeta = MODEL_META[name];
                const itemEntry = modelCatalog.find((m) => m.name === name);
                const isSelected = selectedModel === name;
                return (
                  <button
                    key={name}
                    type="button"
                    disabled={isDownloading || isInitializing || transcriptionActive}
                    onClick={() => setSelectedModel(name)}
                    className={`model-pill ${isSelected ? "model-pill--active" : ""}`}
                  >
                    <span>{itemMeta.label}</span>
                    <span style={{ opacity: 0.7 }}>{itemMeta.sizeLabel}</span>
                    {itemEntry?.downloaded && (
                      <CheckCircle2 size={12} style={{ color: "var(--success-text)" }} aria-hidden="true" />
                    )}
                  </button>
                );
              })}
            </div>
          </div>

          {(selectedModel === "small" || selectedModel === "medium") && (
            <Callout tone="warning" title="Higher resource usage">
              The <strong>{meta.label}</strong> model ({meta.sizeLabel}) requires significantly more RAM and CPU than{" "}
              <strong>Base</strong> (~142 MB) and may run slowly on CPU-only systems.
            </Callout>
          )}

          {selectedModel === "base" && (activeLanguage === "Hindi" || activeLanguage === "Hinglish") && (
            <Callout tone="info" title="Multilingual accuracy note">
              <strong>Base</strong> (~142 MB) supports Hindi and auto-detected Hinglish, but has noticeably lower accuracy on Indic scripts and code-switching than <strong>Small</strong> (~490 MB) or <strong>Medium</strong> (~1.5 GB).
            </Callout>
          )}

          {activeLanguage === "Hinglish" && (
            <Callout tone="info" title="Hinglish script output note">
              Whisper auto-detects code-switched speech and emits its raw multilingual output (English terms stay Latin; Hindi words may appear in Devanagari). A dedicated offline neural Devanagari-to-Roman transliteration model is not bundled yet, so no simplistic character-by-character transliterator is applied.
            </Callout>
          )}

          <Input
            label="Optional initial prompt (advanced)"
            placeholder={
              activeLanguage === "Hindi"
                ? "Default script anchor: हिंदी बातचीत।"
                : "Optional terminology hint for Hinglish/English (leave empty to avoid bias)"
            }
            value={initialPrompt}
            onChange={(e) => setInitialPrompt(e.target.value)}
            hint="Updates the running Whisper worker immediately on the next chunk."
          />

          {isDownloading && (
            <div className="ui-progress" role="status" aria-live="polite">
              <div className="ui-progress__meta">
                <span>
                  Downloading <span className="mono">{`ggml-${selectedModel}.bin`}</span>…
                </span>
                <span className="mono">
                  {formatMb(dlState.downloaded_bytes)}
                  {dlState.total_bytes ? ` / ${formatMb(dlState.total_bytes)}` : ""}
                  {percentRounded !== null ? ` (${percentRounded}%)` : ""}
                </span>
              </div>
              <div className="ui-progress__track">
                <div
                  className={`ui-progress__bar ${hasExactPercent ? "" : "ui-progress__bar--indeterminate"}`}
                  style={hasExactPercent ? { width: `${dlState.percentage}%` } : undefined}
                />
              </div>
            </div>
          )}

          {dlFailed && dlState?.error && (
            <Callout tone={dlState.status === "cancelled" ? "info" : "danger"} title={dlState.status === "cancelled" ? "Download cancelled" : "Download failed"}>
              {dlState.error}
            </Callout>
          )}

          <div className="model-panel__actions">
            <span className="inline-meta-row">
              <span>
                Source: <span className="mono">ggerganov/whisper.cpp</span> (Hugging Face) · SHA-256:{" "}
                {catalogEntry?.checksum_available ? "verified" : "upstream checksum not bundled"}
              </span>
            </span>

            <div className="tx-actions">
              {isDownloading ? (
                <Button
                  variant="danger"
                  size="sm"
                  icon={X}
                  onClick={() => cancelDownload(selectedModel)}
                >
                  Cancel Download
                </Button>
              ) : !modelDownloaded ? (
                <Button
                  variant="primary"
                  size="sm"
                  icon={dlFailed ? RotateCcw : Download}
                  onClick={() => downloadModel(selectedModel)}
                >
                  {dlFailed ? "Retry Download" : `Download Model (${meta.sizeLabel})`}
                </Button>
              ) : !engineReady ? (
                <Button
                  variant="primary"
                  size="sm"
                  icon={Cpu}
                  loading={isInitializing}
                  disabled={transcriptionBusy}
                  onClick={handleInit}
                >
                  {isInitializing ? "Initializing Whisper…" : "Initialize Whisper"}
                </Button>
              ) : (
                <Badge variant="success" icon={CheckCircle2}>
                  Model loaded in memory
                </Badge>
              )}
            </div>
          </div>
        </section>

        {/* Hero Status + Pipeline Controls */}
        <div className="tx-control-bar">
          <div className="tx-hero-status">
            <div className={`tx-mic-badge ${micActive ? "tx-mic-badge--active" : ""}`} aria-hidden="true">
              {micActive ? <Mic size={20} strokeWidth={1.9} /> : <MicOff size={20} strokeWidth={1.9} />}
            </div>
            <div>
              <div className="tx-hero-title">
                {isInitializing
                  ? "Initializing Whisper model…"
                  : transcriptionActive
                    ? "Transcription pipeline running"
                    : engineReady && anyAudioActive
                      ? "Ready to transcribe"
                      : !engineReady
                        ? "Initialize Whisper to enable transcription"
                        : "Audio capture inactive"}
              </div>
              <div className="tx-hero-sub">
                <StatusIndicator
                  label={micActive ? "Microphone on" : "Microphone off"}
                  tone={micActive ? "success" : "neutral"}
                  pulse={micActive}
                />
                <StatusIndicator
                  label={systemAudioActive ? "System audio on" : "System audio off"}
                  tone={systemAudioActive ? "success" : "neutral"}
                  pulse={systemAudioActive}
                />
                <span className="mono">
                  {captureStatus.sample_rate || 16000} Hz · {captureStatus.channels || 1}ch
                </span>
              </div>
            </div>
          </div>

          <div className="tx-actions">
            {totalSegments > 0 && (
              <>
                <Button
                  variant="ghost"
                  size="sm"
                  icon={Download}
                  onClick={() =>
                    downloadTextFile(
                      "nexora-transcript.txt",
                      formatTranscriptExport([...transcripts.mic, ...transcripts.system]),
                    )
                  }
                >
                  Export
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  icon={Trash2}
                  onClick={() => clearTranscripts("all")}
                >
                  Clear All
                </Button>
              </>
            )}
            <Button
              variant="outline"
              size="sm"
              onClick={() => setActiveNav("audio")}
            >
              Audio Devices
            </Button>
            {transcriptionActive ? (
              <Button
                variant="danger"
                size="sm"
                icon={Square}
                loading={transcriptionBusy}
                onClick={handleStop}
              >
                {transcriptionBusy ? "Stopping…" : "Stop Transcription"}
              </Button>
            ) : (
              <Button
                variant="primary"
                size="sm"
                icon={Play}
                loading={transcriptionBusy && !isInitializing}
                disabled={!anyAudioActive || !engineReady || transcriptionBusy || isInitializing}
                onClick={handleStart}
              >
                Start Transcription
              </Button>
            )}
          </div>
        </div>

        {(captureStatus.error || transcriptionError) && (
          <Callout
            tone="danger"
            title={isModelNotFound ? "Model Not Found" : "Audio / transcription error"}
          >
            {transcriptionError || captureStatus.error}
          </Callout>
        )}

        {pipelineDiagnostics && (
          <section className="model-panel" aria-label="Pipeline diagnostics">
            <div className="model-panel__top">
              <div className="model-panel__heading">
                <span>Pipeline Diagnostics</span>
                <Badge variant={pipelineDiagnostics.running ? "success" : "neutral"}>
                  {pipelineDiagnostics.running ? "Running" : "Stopped"}
                </Badge>
                <Badge variant="neutral">
                  lang: {pipelineDiagnostics.active_language || "auto"}
                </Badge>
              </div>
              <div className="inline-meta-row mono" style={{ fontSize: 11 }}>
                <span>
                  Queue: enq {pipelineDiagnostics.queue?.enqueued_chunks ?? 0} / deq{" "}
                  {pipelineDiagnostics.queue?.dequeued_chunks ?? 0} / drop{" "}
                  {pipelineDiagnostics.queue?.dropped_chunks ?? 0}
                </span>
                <span>
                  VAD: speech {pipelineDiagnostics.vad_speech_frames ?? 0} / silence{" "}
                  {pipelineDiagnostics.vad_silence_frames ?? 0}
                </span>
                <span>
                  Whisper: rx {pipelineDiagnostics.whisper_chunks_received ?? 0} / ok{" "}
                  {pipelineDiagnostics.whisper_inference_success ?? 0} / seg{" "}
                  {pipelineDiagnostics.whisper_segments_emitted ?? 0}
                </span>
              </div>
            </div>
            <div className="form-grid-2" style={{ fontSize: 12 }}>
              <div className="kv-list">
                <div className="kv-row">
                  <span className="kv-row__key">Mic ({pipelineDiagnostics.mic?.device_name || "none"})</span>
                  <span className="kv-row__val">
                    {pipelineDiagnostics.mic?.sample_rate ?? 0} Hz · {pipelineDiagnostics.mic?.channels ?? 0}ch ·{" "}
                    {pipelineDiagnostics.mic?.sample_format || "—"}
                  </span>
                </div>
                <div className="kv-row">
                  <span className="kv-row__key">Callbacks / samples / non-zero</span>
                  <span className="kv-row__val">
                    {pipelineDiagnostics.mic?.callback_count ?? 0} /{" "}
                    {pipelineDiagnostics.mic?.samples_captured ?? 0} /{" "}
                    {pipelineDiagnostics.mic?.total_non_zero ?? 0}
                  </span>
                </div>
                <div className="kv-row">
                  <span className="kv-row__key">RMS (last / max) · Peak (last / max)</span>
                  <span className="kv-row__val">
                    {(pipelineDiagnostics.mic?.last_rms ?? 0).toFixed(6)} /{" "}
                    {(pipelineDiagnostics.mic?.max_rms ?? 0).toFixed(6)} ·{" "}
                    {(pipelineDiagnostics.mic?.last_peak ?? 0).toFixed(6)} /{" "}
                    {(pipelineDiagnostics.mic?.peak_ever ?? 0).toFixed(6)}
                  </span>
                </div>
                <div className="kv-row">
                  <span className="kv-row__key">Raw peak (ever) · Raw RMS (max) · VAD chunks</span>
                  <span className="kv-row__val">
                    {(pipelineDiagnostics.mic?.raw_peak_ever ?? 0).toFixed(6)} ·{" "}
                    {(pipelineDiagnostics.mic?.raw_max_rms ?? 0).toFixed(6)} ·{" "}
                    {pipelineDiagnostics.vad_mic_chunks_emitted ?? 0}
                  </span>
                </div>
              </div>
              <div className="kv-list">
                <div className="kv-row">
                  <span className="kv-row__key">System ({pipelineDiagnostics.system?.device_name || "none"})</span>
                  <span className="kv-row__val">
                    {pipelineDiagnostics.system?.sample_rate ?? 0} Hz · {pipelineDiagnostics.system?.channels ?? 0}ch ·{" "}
                    {pipelineDiagnostics.system?.sample_format || "—"}
                  </span>
                </div>
                <div className="kv-row">
                  <span className="kv-row__key">Callbacks / samples / non-zero</span>
                  <span className="kv-row__val">
                    {pipelineDiagnostics.system?.callback_count ?? 0} /{" "}
                    {pipelineDiagnostics.system?.samples_captured ?? 0} /{" "}
                    {pipelineDiagnostics.system?.total_non_zero ?? 0}
                  </span>
                </div>
                <div className="kv-row">
                  <span className="kv-row__key">RMS (last / max) · Peak (last / max)</span>
                  <span className="kv-row__val">
                    {(pipelineDiagnostics.system?.last_rms ?? 0).toFixed(6)} /{" "}
                    {(pipelineDiagnostics.system?.max_rms ?? 0).toFixed(6)} ·{" "}
                    {(pipelineDiagnostics.system?.last_peak ?? 0).toFixed(6)} /{" "}
                    {(pipelineDiagnostics.system?.peak_ever ?? 0).toFixed(6)}
                  </span>
                </div>
                <div className="kv-row">
                  <span className="kv-row__key">Raw peak (ever) · Raw RMS (max) · VAD chunks</span>
                  <span className="kv-row__val">
                    {(pipelineDiagnostics.system?.raw_peak_ever ?? 0).toFixed(6)} ·{" "}
                    {(pipelineDiagnostics.system?.raw_max_rms ?? 0).toFixed(6)} ·{" "}
                    {pipelineDiagnostics.vad_system_chunks_emitted ?? 0}
                  </span>
                </div>
              </div>
            </div>
            {pipelineDiagnostics.last_whisper_input_stats && (
              <div className="inline-meta-row mono" style={{ fontSize: 11 }}>
                <span>
                  Last Whisper input: len={pipelineDiagnostics.last_whisper_input_stats.buffer_len}{" "}
                  rate={pipelineDiagnostics.last_whisper_input_stats.sample_rate}Hz{" "}
                  min={pipelineDiagnostics.last_whisper_input_stats.min.toFixed(6)}{" "}
                  max={pipelineDiagnostics.last_whisper_input_stats.max.toFixed(6)}{" "}
                  peak={pipelineDiagnostics.last_whisper_input_stats.peak_abs.toFixed(6)}{" "}
                  rms={pipelineDiagnostics.last_whisper_input_stats.rms.toFixed(6)}{" "}
                  non_zero={pipelineDiagnostics.last_whisper_input_stats.non_zero_count}
                </span>
              </div>
            )}
            {pipelineDiagnostics.last_whisper_result && (
              <div className="inline-meta-row mono" style={{ fontSize: 11 }}>
                <span>Last Whisper result: {pipelineDiagnostics.last_whisper_result}</span>
              </div>
            )}
            {pipelineDiagnostics.last_inference_error && (
              <Callout tone="danger" title="Last Whisper error">
                {pipelineDiagnostics.last_inference_error}
              </Callout>
            )}
          </section>
        )}

        {/* Dual Stream Transcript Panels */}
        <div className="tx-grid">
          <TranscriptPanel
            title="Microphone Input"
            sourceKey="mic"
            icon={micActive ? Mic : MicOff}
            active={micActive}
            segments={transcripts.mic}
            onCopy={() => copySegments(transcripts.mic, "Microphone transcript")}
            onClear={() => clearTranscripts("mic")}
            onToggleCapture={() => startMicCapture().catch(() => {})}
          />
          <TranscriptPanel
            title="System Audio"
            sourceKey="system"
            icon={systemAudioActive ? Volume2 : VolumeX}
            active={systemAudioActive}
            segments={transcripts.system}
            onCopy={() => copySegments(transcripts.system, "System audio transcript")}
            onClear={() => clearTranscripts("system")}
            onToggleCapture={() => startSystemAudioCapture().catch(() => {})}
          />
        </div>
      </div>
    </div>
  );
}
