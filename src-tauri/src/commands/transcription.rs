use crate::audio::manager::AudioManager;
use crate::audio::manager::get_audio_manager;
use crate::audio::{PcmBufferStats, SourceCaptureDiagnostics};
use crate::transcription::TranscriptStore;
use crate::transcription::VadConfig;
use crate::transcription::VadScheduler;
use crate::transcription::audio_processor::StatefulResampler;
use crate::transcription::engine::{
    TranscriptionEngine, WhisperWorkerSession, decoding_config_for_model, normalize_language,
    resolve_segment_language_label, resolve_whisper_language_for_model,
    resolve_whisper_language_param,
};
use crate::transcription::model_manager::{
    HINGLISH_SWIFT_MODEL_NAME, ModelCatalogItem, ModelManager,
};
use crate::transcription::queue::{
    BoundedInferenceQueue, QueueFullPolicy, QueueMetrics, QueueMetricsSnapshot, QueuedChunk,
};
use crate::transcription::sherpa_engine::SherpaOnnxEngine;
use crate::transcription::streaming_asr::{AsrConfig, AsrEngineKind, StreamingAsrEngine};
use crate::transcription::streaming_models::{
    DEFAULT_STREAMING_MODEL_ID, StreamingModelCatalogItem, StreamingModelManager,
};
use crate::transcription::streaming_worker::{
    LatencyPercentiles, RollingLatencyWindow, run_streaming_source_worker,
};
use crate::transcription::transcript::{
    collapse_repetition_loop, is_hallucination_artifact, strip_overlap_prefix,
};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, State};

const MIN_INFERENCE_SAMPLES: usize = 1600; // 100 ms at 16 kHz
const INFERENCE_QUEUE_CAPACITY: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelinePhase {
    Idle,
    Running,
    Stopping,
}

pub enum BeginShutdownOutcome {
    /// This caller transitioned Running -> Stopping and owns joining workers.
    RunCleanup(PipelineShutdownWork),
    /// Another shutdown is already in progress; caller should wait until Idle.
    WaitForExisting,
    /// Pipeline is already Idle; nothing to join.
    AlreadyIdle,
}

pub struct PipelineShutdownWork {
    mic_handle: Option<JoinHandle<()>>,
    sys_handle: Option<JoinHandle<()>>,
    whisper_handle: Option<JoinHandle<()>>,
    queue: Option<BoundedInferenceQueue>,
    lifecycle: Arc<(Mutex<PipelinePhase>, Condvar)>,
    transcription_running: Arc<AtomicBool>,
    last_inference_error: Arc<Mutex<Option<String>>>,
}

struct ShutdownResetGuard {
    lifecycle: Arc<(Mutex<PipelinePhase>, Condvar)>,
    transcription_running: Arc<AtomicBool>,
}

impl Drop for ShutdownResetGuard {
    fn drop(&mut self) {
        self.transcription_running.store(false, Ordering::SeqCst);
        let (lock, cvar) = &*self.lifecycle;
        let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = PipelinePhase::Idle;
        cvar.notify_all();
    }
}

impl PipelineShutdownWork {
    /// Joins producers first (so they flush trailing audio), closes the queue,
    /// then joins the Whisper worker. Always transitions lifecycle back to Idle
    /// even if a worker panicked.
    pub fn execute(self) -> Result<(), String> {
        let _reset = ShutdownResetGuard {
            lifecycle: Arc::clone(&self.lifecycle),
            transcription_running: Arc::clone(&self.transcription_running),
        };
        self.transcription_running.store(false, Ordering::SeqCst);

        let mut errors = Vec::new();

        if let Some(h) = self.mic_handle {
            if h.join().is_err() {
                errors.push("microphone ingestion worker panicked".to_string());
            }
        }
        if let Some(h) = self.sys_handle {
            if h.join().is_err() {
                errors.push("system audio ingestion worker panicked".to_string());
            }
        }

        if let Some(q) = self.queue {
            q.close();
        }

        if let Some(h) = self.whisper_handle {
            if h.join().is_err() {
                errors.push("whisper worker panicked".to_string());
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            let msg = format!(
                "Pipeline shutdown completed with errors: {}",
                errors.join("; ")
            );
            if let Ok(mut slot) = self.last_inference_error.lock() {
                *slot = Some(msg.clone());
            }
            Err(msg)
        }
    }
}

struct DownloadGuard<'a> {
    active_downloads: &'a Mutex<HashMap<String, Arc<AtomicBool>>>,
    model_name: String,
}

impl Drop for DownloadGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.active_downloads.lock() {
            map.remove(&self.model_name);
        }
    }
}

struct InitGuard<'a> {
    flag: &'a AtomicBool,
}

impl<'a> InitGuard<'a> {
    fn try_acquire(flag: &'a AtomicBool) -> Result<Self, String> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| "Whisper initialization already in progress".to_string())?;
        Ok(Self { flag })
    }
}

impl Drop for InitGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub initialized: bool,
    pub models_dir: Option<String>,
    pub model_name: String,
    pub model_filename: String,
    pub model_path: Option<String>,
    pub model_exists: bool,
    pub engine_ready: bool,
    pub initializing: bool,
    pub migrating: bool,
}

/// Per-source privacy-safe pipeline diagnostics (counts, timings, PCM stats, error).
/// Never contains transcript text or raw audio samples.
#[derive(Debug, Clone, Serialize, Default)]
pub struct SourcePipelineDiagnostics {
    pub vad_chunks_emitted: u64,
    pub provisional_chunks: u64,
    pub final_chunks: u64,
    pub whisper_chunks_received: u64,
    pub whisper_inference_success: u64,
    pub whisper_segments_emitted: u64,
    pub last_queue_wait_ms: u64,
    pub last_inference_ms: u64,
    pub last_rtf: f64,
    pub last_ttft_ms: Option<u64>,
    pub last_finalization_ms: Option<u64>,
    pub last_vad_input_stats: Option<PcmBufferStats>,
    pub last_vad_output_stats: Option<PcmBufferStats>,
    pub last_whisper_input_stats: Option<PcmBufferStats>,
    pub last_whisper_result: Option<String>,
    pub last_error: Option<String>,
    pub last_update_interval_ms: Option<u64>,
    pub streaming_frames_processed: u64,
    pub partial_updates_emitted: u64,
    pub duplicate_updates_suppressed: u64,
    pub queue_wait_percentiles: LatencyPercentiles,
    pub inference_percentiles: LatencyPercentiles,
    pub ttft_percentiles: LatencyPercentiles,
    pub update_interval_percentiles: LatencyPercentiles,
    pub finalization_percentiles: LatencyPercentiles,
}

#[derive(Default)]
struct SourceTimingState {
    last_rtf: f64,
    last_ttft_ms: Option<u64>,
    last_ttft_utterance_id: u64,
    last_finalization_ms: Option<u64>,
    last_update_interval_ms: Option<u64>,
    queue_wait_window: RollingLatencyWindow,
    inference_window: RollingLatencyWindow,
    ttft_window: RollingLatencyWindow,
    update_interval_window: RollingLatencyWindow,
    finalization_window: RollingLatencyWindow,
}

pub struct SourcePipelineState {
    pub vad_chunks_emitted: AtomicU64,
    pub provisional_chunks: AtomicU64,
    pub final_chunks: AtomicU64,
    pub whisper_chunks_received: AtomicU64,
    pub whisper_inference_success: AtomicU64,
    pub whisper_segments_emitted: AtomicU64,
    pub streaming_frames_processed: AtomicU64,
    pub partial_updates_emitted: AtomicU64,
    pub duplicate_updates_suppressed: AtomicU64,
    pub last_queue_wait_ms: AtomicU64,
    pub last_inference_ms: AtomicU64,
    timing: Mutex<SourceTimingState>,
    pub last_vad_input_stats: Mutex<Option<PcmBufferStats>>,
    pub last_vad_output_stats: Mutex<Option<PcmBufferStats>>,
    pub last_whisper_input_stats: Mutex<Option<PcmBufferStats>>,
    pub last_whisper_result: Mutex<Option<String>>,
    pub last_error: Mutex<Option<String>>,
}

impl Default for SourcePipelineState {
    fn default() -> Self {
        Self::new()
    }
}

impl SourcePipelineState {
    pub fn new() -> Self {
        Self {
            vad_chunks_emitted: AtomicU64::new(0),
            provisional_chunks: AtomicU64::new(0),
            final_chunks: AtomicU64::new(0),
            whisper_chunks_received: AtomicU64::new(0),
            whisper_inference_success: AtomicU64::new(0),
            whisper_segments_emitted: AtomicU64::new(0),
            streaming_frames_processed: AtomicU64::new(0),
            partial_updates_emitted: AtomicU64::new(0),
            duplicate_updates_suppressed: AtomicU64::new(0),
            last_queue_wait_ms: AtomicU64::new(0),
            last_inference_ms: AtomicU64::new(0),
            timing: Mutex::new(SourceTimingState::default()),
            last_vad_input_stats: Mutex::new(None),
            last_vad_output_stats: Mutex::new(None),
            last_whisper_input_stats: Mutex::new(None),
            last_whisper_result: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    pub fn reset(&self) {
        self.vad_chunks_emitted.store(0, Ordering::Relaxed);
        self.provisional_chunks.store(0, Ordering::Relaxed);
        self.final_chunks.store(0, Ordering::Relaxed);
        self.whisper_chunks_received.store(0, Ordering::Relaxed);
        self.whisper_inference_success.store(0, Ordering::Relaxed);
        self.whisper_segments_emitted.store(0, Ordering::Relaxed);
        self.streaming_frames_processed.store(0, Ordering::Relaxed);
        self.partial_updates_emitted.store(0, Ordering::Relaxed);
        self.duplicate_updates_suppressed
            .store(0, Ordering::Relaxed);
        self.last_queue_wait_ms.store(0, Ordering::Relaxed);
        self.last_inference_ms.store(0, Ordering::Relaxed);
        if let Ok(mut t) = self.timing.lock() {
            *t = SourceTimingState::default();
        }
        if let Ok(mut s) = self.last_vad_input_stats.lock() {
            *s = None;
        }
        if let Ok(mut s) = self.last_vad_output_stats.lock() {
            *s = None;
        }
        if let Ok(mut s) = self.last_whisper_input_stats.lock() {
            *s = None;
        }
        if let Ok(mut s) = self.last_whisper_result.lock() {
            *s = None;
        }
        if let Ok(mut s) = self.last_error.lock() {
            *s = None;
        }
    }

    pub fn record_timing(&self, queue_wait_ms: u64, inference_ms: u64, rtf: f64) {
        self.last_queue_wait_ms
            .store(queue_wait_ms, Ordering::Relaxed);
        self.last_inference_ms
            .store(inference_ms, Ordering::Relaxed);
        if let Ok(mut t) = self.timing.lock() {
            t.last_rtf = rtf;
            t.queue_wait_window.push(queue_wait_ms);
            t.inference_window.push(inference_ms);
        }
    }

    pub fn record_emit_latency(&self, utterance_id: u64, is_final: bool, end_to_end_ms: u64) {
        if let Ok(mut t) = self.timing.lock() {
            if utterance_id == 0 || utterance_id > t.last_ttft_utterance_id {
                t.last_ttft_utterance_id = utterance_id;
                t.last_ttft_ms = Some(end_to_end_ms);
                t.ttft_window.push(end_to_end_ms);
            }
            if is_final {
                t.last_finalization_ms = Some(end_to_end_ms);
                t.finalization_window.push(end_to_end_ms);
            }
        }
    }

    pub fn record_update_interval(&self, update_interval_ms: Option<u64>) {
        if let Some(ms) = update_interval_ms {
            if let Ok(mut t) = self.timing.lock() {
                t.last_update_interval_ms = Some(ms);
                t.update_interval_window.push(ms);
            }
        }
    }

    pub fn snapshot(&self) -> SourcePipelineDiagnostics {
        let (
            last_rtf,
            last_ttft_ms,
            last_finalization_ms,
            last_update_interval_ms,
            queue_wait_percentiles,
            inference_percentiles,
            ttft_percentiles,
            update_interval_percentiles,
            finalization_percentiles,
        ) = self
            .timing
            .lock()
            .map(|t| {
                (
                    t.last_rtf,
                    t.last_ttft_ms,
                    t.last_finalization_ms,
                    t.last_update_interval_ms,
                    t.queue_wait_window.percentiles(),
                    t.inference_window.percentiles(),
                    t.ttft_window.percentiles(),
                    t.update_interval_window.percentiles(),
                    t.finalization_window.percentiles(),
                )
            })
            .unwrap_or_default();
        SourcePipelineDiagnostics {
            vad_chunks_emitted: self.vad_chunks_emitted.load(Ordering::Relaxed),
            provisional_chunks: self.provisional_chunks.load(Ordering::Relaxed),
            final_chunks: self.final_chunks.load(Ordering::Relaxed),
            whisper_chunks_received: self.whisper_chunks_received.load(Ordering::Relaxed),
            whisper_inference_success: self.whisper_inference_success.load(Ordering::Relaxed),
            whisper_segments_emitted: self.whisper_segments_emitted.load(Ordering::Relaxed),
            last_queue_wait_ms: self.last_queue_wait_ms.load(Ordering::Relaxed),
            last_inference_ms: self.last_inference_ms.load(Ordering::Relaxed),
            last_rtf,
            last_ttft_ms,
            last_finalization_ms,
            last_vad_input_stats: self
                .last_vad_input_stats
                .lock()
                .ok()
                .and_then(|g| g.clone()),
            last_vad_output_stats: self
                .last_vad_output_stats
                .lock()
                .ok()
                .and_then(|g| g.clone()),
            last_whisper_input_stats: self
                .last_whisper_input_stats
                .lock()
                .ok()
                .and_then(|g| g.clone()),
            last_whisper_result: self.last_whisper_result.lock().ok().and_then(|g| g.clone()),
            last_error: self.last_error.lock().ok().and_then(|g| g.clone()),
            last_update_interval_ms,
            streaming_frames_processed: self.streaming_frames_processed.load(Ordering::Relaxed),
            partial_updates_emitted: self.partial_updates_emitted.load(Ordering::Relaxed),
            duplicate_updates_suppressed: self.duplicate_updates_suppressed.load(Ordering::Relaxed),
            queue_wait_percentiles,
            inference_percentiles,
            ttft_percentiles,
            update_interval_percentiles,
            finalization_percentiles,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PipelineDiagnostics {
    pub running: bool,
    pub active_engine: String,
    pub loaded_streaming_model: Option<String>,
    pub loaded_whisper_model: Option<String>,
    pub active_language: String,
    pub mic: SourceCaptureDiagnostics,
    pub system: SourceCaptureDiagnostics,
    pub mic_pipeline: SourcePipelineDiagnostics,
    pub system_pipeline: SourcePipelineDiagnostics,
    pub queue: QueueMetricsSnapshot,
    pub vad_mic_chunks_emitted: u64,
    pub vad_system_chunks_emitted: u64,
    pub vad_speech_frames: u64,
    pub vad_silence_frames: u64,
    pub whisper_chunks_received: u64,
    pub whisper_inference_success: u64,
    pub whisper_segments_emitted: u64,
    pub last_vad_input_stats: Option<PcmBufferStats>,
    pub last_vad_output_stats: Option<PcmBufferStats>,
    pub last_whisper_input_stats: Option<PcmBufferStats>,
    pub last_whisper_result: Option<String>,
    pub last_inference_error: Option<String>,
}

pub fn default_models_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("Failed to resolve application data directory: {}", e))?;
    Ok(base.join("models"))
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamingModelStatus {
    pub active_engine: String,
    pub model_id: String,
    pub model_downloaded: bool,
    pub engine_ready: bool,
    pub loaded_model_id: Option<String>,
    pub initializing: bool,
    pub models_root: Option<String>,
    pub whisper_engine_ready: bool,
    pub migrating: bool,
}

pub struct AppState {
    pub model_manager: Mutex<Option<ModelManager>>,
    pub engine: Mutex<Option<TranscriptionEngine>>,
    pub loaded_model_name: Mutex<Option<String>>,
    pub engine_initializing: AtomicBool,
    pub active_engine: Mutex<AsrEngineKind>,
    pub streaming_engine: Mutex<Option<Arc<dyn StreamingAsrEngine>>>,
    pub loaded_streaming_model_id: Mutex<Option<String>>,
    pub streaming_initializing: AtomicBool,
    pub session_starting: AtomicBool,
    pub active_streaming_downloads: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub active_downloads: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub transcription_running: Arc<AtomicBool>,
    pub pipeline_lifecycle: Arc<(Mutex<PipelinePhase>, Condvar)>,
    pub app_shutting_down: AtomicBool,
    pub transcription_task: Mutex<Option<JoinHandle<()>>>,
    pub mic_ingestion_task: Mutex<Option<JoinHandle<()>>>,
    pub system_ingestion_task: Mutex<Option<JoinHandle<()>>>,
    pub transcript_store: TranscriptStore,
    pub inference_queue: Mutex<Option<BoundedInferenceQueue>>,
    pub queue_metrics: Arc<QueueMetrics>,
    pub segment_counter: Arc<AtomicU64>,
    pub session_epoch: AtomicU64,
    pub vad_mic_chunks_emitted: Arc<AtomicU64>,
    pub vad_system_chunks_emitted: Arc<AtomicU64>,
    pub vad_speech_frames: Arc<AtomicU64>,
    pub vad_silence_frames: Arc<AtomicU64>,
    pub whisper_chunks_received: Arc<AtomicU64>,
    pub whisper_inference_success: Arc<AtomicU64>,
    pub whisper_segments_emitted: Arc<AtomicU64>,
    pub last_vad_input_stats: Arc<Mutex<Option<PcmBufferStats>>>,
    pub last_vad_output_stats: Arc<Mutex<Option<PcmBufferStats>>>,
    pub last_whisper_input_stats: Arc<Mutex<Option<PcmBufferStats>>>,
    pub last_whisper_result: Arc<Mutex<Option<String>>>,
    pub last_inference_error: Arc<Mutex<Option<String>>>,
    pub mic_pipeline: Arc<SourcePipelineState>,
    pub system_pipeline: Arc<SourcePipelineState>,
    pub active_language: Arc<Mutex<Option<String>>>,
    pub custom_initial_prompt: Arc<Mutex<Option<String>>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            model_manager: Mutex::new(None),
            engine: Mutex::new(None),
            loaded_model_name: Mutex::new(None),
            engine_initializing: AtomicBool::new(false),
            active_engine: Mutex::new(AsrEngineKind::Whisper),
            streaming_engine: Mutex::new(None),
            loaded_streaming_model_id: Mutex::new(None),
            streaming_initializing: AtomicBool::new(false),
            session_starting: AtomicBool::new(false),
            active_streaming_downloads: Mutex::new(HashMap::new()),
            active_downloads: Mutex::new(HashMap::new()),
            transcription_running: Arc::new(AtomicBool::new(false)),
            pipeline_lifecycle: Arc::new((Mutex::new(PipelinePhase::Idle), Condvar::new())),
            app_shutting_down: AtomicBool::new(false),
            transcription_task: Mutex::new(None),
            mic_ingestion_task: Mutex::new(None),
            system_ingestion_task: Mutex::new(None),
            transcript_store: TranscriptStore::new(),
            inference_queue: Mutex::new(None),
            queue_metrics: Arc::new(QueueMetrics::new()),
            segment_counter: Arc::new(AtomicU64::new(0)),
            session_epoch: AtomicU64::new(0),
            vad_mic_chunks_emitted: Arc::new(AtomicU64::new(0)),
            vad_system_chunks_emitted: Arc::new(AtomicU64::new(0)),
            vad_speech_frames: Arc::new(AtomicU64::new(0)),
            vad_silence_frames: Arc::new(AtomicU64::new(0)),
            whisper_chunks_received: Arc::new(AtomicU64::new(0)),
            whisper_inference_success: Arc::new(AtomicU64::new(0)),
            whisper_segments_emitted: Arc::new(AtomicU64::new(0)),
            last_vad_input_stats: Arc::new(Mutex::new(None)),
            last_vad_output_stats: Arc::new(Mutex::new(None)),
            last_whisper_input_stats: Arc::new(Mutex::new(None)),
            last_whisper_result: Arc::new(Mutex::new(None)),
            last_inference_error: Arc::new(Mutex::new(None)),
            mic_pipeline: Arc::new(SourcePipelineState::new()),
            system_pipeline: Arc::new(SourcePipelineState::new()),
            active_language: Arc::new(Mutex::new(None)),
            custom_initial_prompt: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_active_language(&self, language: Option<String>) {
        if let Ok(mut slot) = self.active_language.lock() {
            *slot = language.filter(|s| !s.trim().is_empty());
        }
    }

    pub fn set_custom_initial_prompt(&self, prompt: Option<String>) {
        if let Ok(mut slot) = self.custom_initial_prompt.lock() {
            *slot = prompt
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
    }

    pub fn pipeline_phase(&self) -> PipelinePhase {
        let (lock, _) = &*self.pipeline_lifecycle;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn try_mark_pipeline_running(&self) -> Result<(), String> {
        if self.app_shutting_down.load(Ordering::SeqCst) {
            return Err("Application is shutting down".to_string());
        }
        if self.engine_initializing.load(Ordering::SeqCst) {
            return Err("Whisper initialization already in progress".to_string());
        }
        let (lock, _) = &*self.pipeline_lifecycle;
        let mut phase = lock.lock().map_err(|e| e.to_string())?;
        match *phase {
            PipelinePhase::Idle => {
                *phase = PipelinePhase::Running;
                self.transcription_running.store(true, Ordering::SeqCst);
                Ok(())
            }
            PipelinePhase::Running => Err("Transcription pipeline already running".to_string()),
            PipelinePhase::Stopping => Err("Transcription pipeline is still stopping".to_string()),
        }
    }

    pub fn try_begin_pipeline_start_with_engine(&self) -> Result<TranscriptionEngine, String> {
        if self.app_shutting_down.load(Ordering::SeqCst) {
            return Err("Application is shutting down".to_string());
        }
        if self.engine_initializing.load(Ordering::SeqCst) {
            return Err("Whisper initialization already in progress".to_string());
        }

        let (lock, _) = &*self.pipeline_lifecycle;
        let mut phase = lock.lock().map_err(|e| e.to_string())?;
        match *phase {
            PipelinePhase::Running => {
                return Err("Transcription pipeline already running".to_string());
            }
            PipelinePhase::Stopping => {
                return Err("Transcription pipeline is still stopping".to_string());
            }
            PipelinePhase::Idle => {}
        }

        let eng = self
            .engine
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .ok_or("Engine not initialized")?
            .clone();

        *phase = PipelinePhase::Running;
        self.transcription_running.store(true, Ordering::SeqCst);
        Ok(eng)
    }

    pub fn try_clear_engine(&self) -> Result<(), String> {
        if self.engine_initializing.load(Ordering::SeqCst) {
            return Err(
                "Cannot unload Whisper engine while initialization is in progress".to_string(),
            );
        }

        let (lock, _) = &*self.pipeline_lifecycle;
        let phase = lock.lock().map_err(|e| e.to_string())?;
        match *phase {
            PipelinePhase::Idle => {
                *self.engine.lock().map_err(|e| e.to_string())? = None;
                if let Ok(mut name) = self.loaded_model_name.lock() {
                    *name = None;
                }
                Ok(())
            }
            PipelinePhase::Running => Err(
                "Cannot unload Whisper engine while transcription pipeline is running".to_string(),
            ),
            PipelinePhase::Stopping => Err(
                "Cannot unload Whisper engine while transcription pipeline is stopping".to_string(),
            ),
        }
    }

    pub fn try_store_engine_named(
        &self,
        model_name: &str,
        engine: TranscriptionEngine,
    ) -> Result<(), String> {
        let (lock, _) = &*self.pipeline_lifecycle;
        let phase = lock.lock().map_err(|e| e.to_string())?;
        match *phase {
            PipelinePhase::Idle => {
                *self.engine.lock().map_err(|e| e.to_string())? = Some(engine);
                if let Ok(mut name) = self.loaded_model_name.lock() {
                    *name = Some(model_name.to_string());
                }
                Ok(())
            }
            PipelinePhase::Running => Err(
                "Cannot replace Whisper engine while transcription pipeline is running".to_string(),
            ),
            PipelinePhase::Stopping => Err(
                "Cannot replace Whisper engine while transcription pipeline is stopping"
                    .to_string(),
            ),
        }
    }

    pub fn try_store_engine(&self, engine: TranscriptionEngine) -> Result<(), String> {
        self.try_store_engine_named("", engine)
    }

    pub fn reset_pipeline_diagnostics(&self) {
        self.queue_metrics.reset();
        self.vad_mic_chunks_emitted.store(0, Ordering::Relaxed);
        self.vad_system_chunks_emitted.store(0, Ordering::Relaxed);
        self.vad_speech_frames.store(0, Ordering::Relaxed);
        self.vad_silence_frames.store(0, Ordering::Relaxed);
        self.whisper_chunks_received.store(0, Ordering::Relaxed);
        self.whisper_inference_success.store(0, Ordering::Relaxed);
        self.whisper_segments_emitted.store(0, Ordering::Relaxed);
        if let Ok(mut slot) = self.last_vad_input_stats.lock() {
            *slot = None;
        }
        if let Ok(mut slot) = self.last_vad_output_stats.lock() {
            *slot = None;
        }
        if let Ok(mut slot) = self.last_whisper_input_stats.lock() {
            *slot = None;
        }
        if let Ok(mut slot) = self.last_whisper_result.lock() {
            *slot = None;
        }
        if let Ok(mut err) = self.last_inference_error.lock() {
            *err = None;
        }
        self.mic_pipeline.reset();
        self.system_pipeline.reset();
    }

    pub fn next_segment_id(&self) -> String {
        format!(
            "seg-{}",
            self.segment_counter.fetch_add(1, Ordering::SeqCst)
        )
    }

    /// Allocates a strictly monotonic session epoch (1, 2, 3, ...) that never
    /// resets when workers stop or restart, preventing cross-session ID collisions.
    pub fn next_session_epoch(&self) -> u64 {
        self.session_epoch.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn begin_pipeline_shutdown(&self) -> BeginShutdownOutcome {
        let (lock, _) = &*self.pipeline_lifecycle;
        let mut phase = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match *phase {
            PipelinePhase::Idle => {
                self.transcription_running.store(false, Ordering::SeqCst);
                drop(phase);
                AudioManager::clear_all_pcm_sinks();
                return BeginShutdownOutcome::AlreadyIdle;
            }
            PipelinePhase::Stopping => {
                return BeginShutdownOutcome::WaitForExisting;
            }
            PipelinePhase::Running => {
                *phase = PipelinePhase::Stopping;
                self.transcription_running.store(false, Ordering::SeqCst);
            }
        }
        drop(phase);

        // Detach PCM sinks immediately so ingestion threads exit and flush trailing audio.
        AudioManager::clear_all_pcm_sinks();

        // Take handles before joining so no mutex is held during thread join.
        let mic_handle = self
            .mic_ingestion_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        let sys_handle = self
            .system_ingestion_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        let whisper_handle = self
            .transcription_task
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        let queue = self
            .inference_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();

        BeginShutdownOutcome::RunCleanup(PipelineShutdownWork {
            mic_handle,
            sys_handle,
            whisper_handle,
            queue,
            lifecycle: Arc::clone(&self.pipeline_lifecycle),
            transcription_running: Arc::clone(&self.transcription_running),
            last_inference_error: Arc::clone(&self.last_inference_error),
        })
    }

    pub fn wait_until_pipeline_idle(&self) {
        let (lock, cvar) = &*self.pipeline_lifecycle;
        let guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        drop(cvar.wait_while(guard, |phase| *phase == PipelinePhase::Stopping));
    }

    /// Synchronous shutdown helper for tests and application exit.
    pub fn stop_pipeline_workers(&self) -> Result<(), String> {
        match self.begin_pipeline_shutdown() {
            BeginShutdownOutcome::RunCleanup(work) => work.execute(),
            BeginShutdownOutcome::WaitForExisting => {
                self.wait_until_pipeline_idle();
                Ok(())
            }
            BeginShutdownOutcome::AlreadyIdle => Ok(()),
        }
    }

    /// Idempotent application-exit cleanup: cancels downloads, stops pipeline
    /// workers, and stops both microphone and system audio capture.
    pub fn shutdown_for_exit(&self) {
        if self
            .app_shutting_down
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        self.cancel_all_downloads();
        if let Err(err) = self.stop_pipeline_workers() {
            eprintln!("Pipeline cleanup error on exit: {}", err);
        }
        if let Err(err) = AudioManager::stop_all() {
            eprintln!("Audio cleanup error on exit: {}", err);
        }
    }

    pub fn pipeline_diagnostics(&self) -> PipelineDiagnostics {
        let (mic, system) = AudioManager::get_diagnostics();
        let last_inference_error = self
            .last_inference_error
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let last_vad_input_stats = self
            .last_vad_input_stats
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let last_vad_output_stats = self
            .last_vad_output_stats
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let last_whisper_input_stats = self
            .last_whisper_input_stats
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let last_whisper_result = self.last_whisper_result.lock().ok().and_then(|g| g.clone());
        let active_language = self
            .active_language
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .as_deref()
            .map(|l| resolve_whisper_language_param(Some(l)).to_string())
            .unwrap_or_else(|| "auto".to_string());
        let active_engine = self
            .active_engine
            .lock()
            .map(|g| g.as_str().to_string())
            .unwrap_or_else(|_| AsrEngineKind::Whisper.as_str().to_string());
        let loaded_streaming_model = self
            .loaded_streaming_model_id
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let loaded_whisper_model = self.loaded_model_name.lock().ok().and_then(|g| g.clone());
        PipelineDiagnostics {
            running: self.transcription_running.load(Ordering::SeqCst),
            active_engine,
            loaded_streaming_model,
            loaded_whisper_model,
            active_language,
            mic,
            system,
            mic_pipeline: self.mic_pipeline.snapshot(),
            system_pipeline: self.system_pipeline.snapshot(),
            queue: self.queue_metrics.snapshot(),
            vad_mic_chunks_emitted: self.vad_mic_chunks_emitted.load(Ordering::Relaxed),
            vad_system_chunks_emitted: self.vad_system_chunks_emitted.load(Ordering::Relaxed),
            vad_speech_frames: self.vad_speech_frames.load(Ordering::Relaxed),
            vad_silence_frames: self.vad_silence_frames.load(Ordering::Relaxed),
            whisper_chunks_received: self.whisper_chunks_received.load(Ordering::Relaxed),
            whisper_inference_success: self.whisper_inference_success.load(Ordering::Relaxed),
            whisper_segments_emitted: self.whisper_segments_emitted.load(Ordering::Relaxed),
            last_vad_input_stats,
            last_vad_output_stats,
            last_whisper_input_stats,
            last_whisper_result,
            last_inference_error,
        }
    }

    pub fn register_download(&self, model_name: &str) -> Result<Arc<AtomicBool>, String> {
        let mut map = self.active_downloads.lock().map_err(|e| e.to_string())?;
        if map.contains_key(model_name) {
            return Err(format!(
                "Download already in progress for model '{}'",
                model_name
            ));
        }
        let flag = Arc::new(AtomicBool::new(false));
        map.insert(model_name.to_string(), Arc::clone(&flag));
        Ok(flag)
    }

    pub fn cancel_download(&self, model_name: &str) -> Result<bool, String> {
        let map = self.active_downloads.lock().map_err(|e| e.to_string())?;
        if let Some(flag) = map.get(model_name) {
            flag.store(true, Ordering::SeqCst);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn cancel_all_downloads(&self) {
        if let Ok(map) = self.active_downloads.lock() {
            for flag in map.values() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        if let Ok(map) = self.active_streaming_downloads.lock() {
            for flag in map.values() {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    pub fn register_streaming_download(&self, model_id: &str) -> Result<Arc<AtomicBool>, String> {
        let mut map = self
            .active_streaming_downloads
            .lock()
            .map_err(|e| e.to_string())?;
        if map.contains_key(model_id) {
            return Err(format!(
                "Download already in progress for streaming model '{}'",
                model_id
            ));
        }
        let flag = Arc::new(AtomicBool::new(false));
        map.insert(model_id.to_string(), Arc::clone(&flag));
        Ok(flag)
    }

    pub fn cancel_streaming_download(&self, model_id: &str) -> Result<bool, String> {
        let map = self
            .active_streaming_downloads
            .lock()
            .map_err(|e| e.to_string())?;
        if let Some(flag) = map.get(model_id) {
            flag.store(true, Ordering::SeqCst);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn try_clear_streaming_engine(&self) -> Result<(), String> {
        if self.streaming_initializing.load(Ordering::SeqCst) {
            return Err(
                "Cannot unload streaming ASR engine while initialization is in progress"
                    .to_string(),
            );
        }
        let (lock, _) = &*self.pipeline_lifecycle;
        let phase = lock.lock().map_err(|e| e.to_string())?;
        match *phase {
            PipelinePhase::Idle => {
                *self.streaming_engine.lock().map_err(|e| e.to_string())? = None;
                if let Ok(mut name) = self.loaded_streaming_model_id.lock() {
                    *name = None;
                }
                Ok(())
            }
            PipelinePhase::Running | PipelinePhase::Stopping => Err(
                "Cannot unload streaming ASR engine while transcription pipeline is active"
                    .to_string(),
            ),
        }
    }

    pub fn is_streaming_model_ready(&self, model_id: &str) -> bool {
        let has_engine = self
            .streaming_engine
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        if !has_engine {
            return false;
        }
        self.loaded_streaming_model_id
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .as_deref()
            == Some(model_id)
    }

    pub fn try_store_streaming_engine(
        &self,
        model_id: &str,
        engine: Arc<dyn StreamingAsrEngine>,
    ) -> Result<(), String> {
        let (lock, _) = &*self.pipeline_lifecycle;
        let phase = lock.lock().map_err(|e| e.to_string())?;
        match *phase {
            PipelinePhase::Idle => {
                *self.streaming_engine.lock().map_err(|e| e.to_string())? = Some(engine);
                if let Ok(mut name) = self.loaded_streaming_model_id.lock() {
                    *name = Some(model_id.to_string());
                }
                if let Ok(mut active) = self.active_engine.lock() {
                    *active = AsrEngineKind::SherpaOnnxStreaming;
                }
                // Keep active_language synchronized with the loaded streaming model.
                self.set_active_language(Some(streaming_language_for_model(model_id).to_string()));
                Ok(())
            }
            PipelinePhase::Running | PipelinePhase::Stopping => Err(
                "Cannot replace streaming ASR engine while transcription pipeline is active"
                    .to_string(),
            ),
        }
    }

    pub fn try_begin_streaming_pipeline_start(
        &self,
    ) -> Result<Arc<dyn StreamingAsrEngine>, String> {
        if self.app_shutting_down.load(Ordering::SeqCst) {
            return Err("Application is shutting down".to_string());
        }
        if self.streaming_initializing.load(Ordering::SeqCst) {
            return Err("Streaming ASR initialization already in progress".to_string());
        }
        let (lock, _) = &*self.pipeline_lifecycle;
        let mut phase = lock.lock().map_err(|e| e.to_string())?;
        match *phase {
            PipelinePhase::Running => {
                return Err("Transcription pipeline already running".to_string());
            }
            PipelinePhase::Stopping => {
                return Err("Transcription pipeline is still stopping".to_string());
            }
            PipelinePhase::Idle => {}
        }
        let eng = self
            .streaming_engine
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .ok_or("Streaming ASR engine not initialized")?
            .clone();
        *phase = PipelinePhase::Running;
        self.transcription_running.store(true, Ordering::SeqCst);
        Ok(eng)
    }

    pub fn models_dir(&self) -> Result<PathBuf, String> {
        let guard = self.model_manager.lock().map_err(|e| e.to_string())?;
        let mgr = guard.as_ref().ok_or("Model manager not initialized")?;
        Ok(mgr.base_path().to_path_buf())
    }

    /// Initializes the model manager at most once. Subsequent calls preserve
    /// the existing instance and return its configured directory.
    pub fn ensure_model_manager(&self, models_dir: PathBuf) -> Result<PathBuf, String> {
        let mut guard = self.model_manager.lock().map_err(|e| e.to_string())?;
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.base_path().to_path_buf());
        }

        std::fs::create_dir_all(&models_dir).map_err(|e| {
            format!(
                "Failed to create models directory '{}': {}",
                models_dir.display(),
                e
            )
        })?;

        let manager = ModelManager::new(models_dir.clone());
        *guard = Some(manager);
        Ok(models_dir)
    }

    pub fn resolve_model_path(&self, model_name: &str) -> Result<PathBuf, String> {
        let guard = self.model_manager.lock().map_err(|e| e.to_string())?;
        let mgr = guard.as_ref().ok_or("Model manager not initialized")?;
        mgr.validate_model_file(model_name)
    }

    pub fn model_status(&self, model_name: &str) -> Result<ModelStatus, String> {
        let mgr_guard = self.model_manager.lock().map_err(|e| e.to_string())?;
        let (initialized, models_dir, model_path, model_exists) = match mgr_guard.as_ref() {
            Some(mgr) => {
                let path = mgr.model_path(model_name);
                let exists = mgr.is_model_present(model_name);
                (
                    true,
                    Some(mgr.base_path().display().to_string()),
                    Some(path.display().to_string()),
                    exists,
                )
            }
            None => (false, None, None, false),
        };
        drop(mgr_guard);

        let engine_ready = self.engine.lock().map_err(|e| e.to_string())?.is_some()
            && self
                .loaded_model_name
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .as_deref()
                == Some(model_name);

        Ok(ModelStatus {
            initialized,
            models_dir,
            model_name: model_name.to_string(),
            model_filename: format!("ggml-{}.bin", model_name),
            model_path,
            model_exists,
            engine_ready,
            initializing: self.engine_initializing.load(Ordering::SeqCst),
            migrating: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn init_engine_with<F>(&self, model_name: &str, loader: F) -> Result<(), String>
    where
        F: FnOnce(&str) -> Result<TranscriptionEngine, String>,
    {
        let _guard = InitGuard::try_acquire(&self.engine_initializing)?;
        let model_path = self.resolve_model_path(model_name)?;
        let path_str = model_path.to_string_lossy().to_string();
        let engine = loader(&path_str)?;
        *self.engine.lock().map_err(|e| e.to_string())? = Some(engine);
        Ok(())
    }
}

#[tauri::command]
pub fn list_models_command(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let manager = state.model_manager.lock().map_err(|e| e.to_string())?;
    let mgr = manager.as_ref().ok_or("Model manager not initialized")?;
    Ok(mgr.list_available_models())
}

#[tauri::command]
pub fn list_model_catalog_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<ModelCatalogItem>, String> {
    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        let dir = default_models_dir(&app)?;
        state.ensure_model_manager(dir)?;
    }
    let guard = state.model_manager.lock().map_err(|e| e.to_string())?;
    let mgr = guard.as_ref().ok_or("Model manager not initialized")?;
    Ok(mgr.list_catalog())
}

#[tauri::command]
pub fn init_model_manager_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let path = default_models_dir(&app)?;
    let resolved = state.ensure_model_manager(path)?;
    Ok(resolved.display().to_string())
}

#[tauri::command]
pub fn get_model_status_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    model_name: Option<String>,
) -> Result<ModelStatus, String> {
    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        if let Ok(dir) = default_models_dir(&app) {
            let _ = state.ensure_model_manager(dir);
        }
    }
    let name = model_name.unwrap_or_else(|| "base".to_string());
    let mut status = state.model_status(&name)?;
    status.migrating = app
        .state::<crate::storage::StorageState>()
        .migration()
        .is_model_migrating(&name);
    Ok(status)
}

#[tauri::command]
pub async fn download_model_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    model_name: String,
) -> Result<String, String> {
    if app
        .state::<crate::storage::StorageState>()
        .migration()
        .is_models_active()
    {
        return Err(
            "Model migration is currently in progress; please wait before downloading.".to_string(),
        );
    }
    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        let dir = default_models_dir(&app)?;
        state.ensure_model_manager(dir)?;
    }

    let models_dir = state.models_dir()?;
    {
        let guard = state.model_manager.lock().map_err(|e| e.to_string())?;
        let mgr = guard.as_ref().ok_or("Model manager not initialized")?;
        if mgr.model_info(&model_name).is_none() {
            let supported = mgr.list_available_models().join(", ");
            return Err(format!(
                "Unsupported Whisper model '{}'. Supported models: {}.",
                model_name, supported
            ));
        }
    }

    let cancel_flag = state.register_download(&model_name)?;
    let _guard = DownloadGuard {
        active_downloads: &state.active_downloads,
        model_name: model_name.clone(),
    };

    let app_clone = app.clone();
    let model_name_clone = model_name.clone();
    let flag_clone = Arc::clone(&cancel_flag);

    let path = tauri::async_runtime::spawn_blocking(move || {
        let mgr = ModelManager::new(models_dir);
        mgr.download_model_with_progress(&model_name_clone, &flag_clone, |progress| {
            let _ = app_clone.emit("whisper-download-progress", &progress);
        })
    })
    .await
    .map_err(|e| format!("Download task failed: {}", e))??;

    Ok(path.display().to_string())
}

#[tauri::command]
pub fn cancel_model_download_command(
    state: State<'_, AppState>,
    model_name: String,
) -> Result<bool, String> {
    state.cancel_download(&model_name)
}

#[tauri::command]
pub async fn start_transcription_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    storage: State<'_, crate::storage::StorageState>,
    model_name: String,
) -> Result<(), String> {
    if state.pipeline_phase() != PipelinePhase::Idle {
        return Err(
            "Cannot replace Whisper engine while transcription pipeline is running or stopping"
                .to_string(),
        );
    }
    if storage.migration().is_model_migrating(&model_name) {
        return Err(format!(
            "Model '{}' is currently migrating from Nexora; please wait until copying completes.",
            model_name
        ));
    }

    // Avoid reloading the same model from disk (saves hundreds of MB of I/O and RAM churn).
    {
        let already_loaded = state.engine.lock().map_err(|e| e.to_string())?.is_some();
        let loaded_name = state.loaded_model_name.lock().ok().and_then(|g| g.clone());
        if already_loaded && loaded_name.as_deref() == Some(model_name.as_str()) {
            if let Ok(mut active) = state.active_engine.lock() {
                *active = AsrEngineKind::Whisper;
            }
            persist_asr_setting(
                &storage,
                Some(AsrEngineKind::Whisper),
                None,
                Some(&model_name),
            );
            return Ok(());
        }
    }

    let _init_guard = InitGuard::try_acquire(&state.engine_initializing)?;

    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        let dir = default_models_dir(&app)?;
        state.ensure_model_manager(dir)?;
    }

    let model_path = state.resolve_model_path(&model_name)?;
    let model_path_str = model_path.to_string_lossy().to_string();

    let engine =
        tauri::async_runtime::spawn_blocking(move || TranscriptionEngine::new(&model_path_str))
            .await
            .map_err(|e| format!("Whisper initialization task failed: {}", e))??;

    // Avoid keeping both Whisper and streaming Zipformer resident in RAM simultaneously.
    let _ = state.try_clear_streaming_engine();
    state.try_store_engine_named(&model_name, engine)?;
    if let Ok(mut active) = state.active_engine.lock() {
        *active = AsrEngineKind::Whisper;
    }
    persist_asr_setting(
        &storage,
        Some(AsrEngineKind::Whisper),
        None,
        Some(&model_name),
    );
    Ok(())
}

#[tauri::command]
pub fn transcribe_command(
    state: State<'_, AppState>,
    pcm_data: Vec<f32>,
    language: Option<String>,
) -> Result<String, String> {
    let engine = state.engine.lock().map_err(|e| e.to_string())?;
    let eng = engine.as_ref().ok_or("Engine not initialized")?;
    eng.transcribe(&pcm_data, language.as_deref())
}

#[tauri::command]
pub fn stop_transcription_command(state: State<'_, AppState>) -> Result<(), String> {
    state.try_clear_engine()
}

#[tauri::command]
pub fn get_transcript_command(
    state: State<'_, AppState>,
    source: Option<String>,
) -> Vec<crate::transcription::TranscriptionSegment> {
    match source.as_deref() {
        Some("microphone") => state.transcript_store.get_segments("microphone"),
        Some("system") => state.transcript_store.get_segments("system"),
        _ => {
            let mut all = state.transcript_store.get_segments("microphone");
            all.extend(state.transcript_store.get_segments("system"));
            all.sort_by_key(|s| s.start_timestamp);
            all
        }
    }
}

#[tauri::command]
pub fn get_pipeline_diagnostics_command(state: State<'_, AppState>) -> PipelineDiagnostics {
    state.pipeline_diagnostics()
}

#[tauri::command]
pub fn set_transcription_language_command(
    state: State<'_, AppState>,
    storage: State<'_, crate::storage::StorageState>,
    language: Option<String>,
) -> String {
    state.set_active_language(language.clone());
    sync_streaming_model_on_language_change(&state, &storage, language.as_deref());
    let current = state.active_language.lock().ok().and_then(|g| g.clone());
    resolve_whisper_language_param(current.as_deref()).to_string()
}

#[tauri::command]
pub fn set_transcription_prompt_command(
    state: State<'_, AppState>,
    prompt: Option<String>,
) -> Option<String> {
    state.set_custom_initial_prompt(prompt);
    state
        .custom_initial_prompt
        .lock()
        .ok()
        .and_then(|g| g.clone())
}

pub(crate) fn compute_abs_segment_ms(
    chunk_start_samples_16k: u64,
    seg_start_cs: i64,
    seg_end_cs: i64,
) -> (u64, u64) {
    let chunk_start_ms = chunk_start_samples_16k as f64 / 16.0;
    let abs_start = (chunk_start_ms + seg_start_cs.max(0) as f64 * 10.0) as u64;
    let abs_end = (chunk_start_ms + seg_end_cs.max(0) as f64 * 10.0).max(abs_start as f64) as u64;
    (abs_start, abs_end)
}

pub(crate) fn format_session_segment_id(
    source: &str,
    session_epoch: u64,
    utterance_id: u64,
) -> String {
    format!("utt-{}-s{}-{}", source, session_epoch, utterance_id)
}

pub(crate) fn is_same_session_segment(id: &str, source: &str, session_epoch: u64) -> bool {
    let prefix = format!("utt-{}-s{}-", source, session_epoch);
    id.starts_with(&prefix)
}

/// Applies Whisper boundary overlap deduplication ONLY against finalized segments
/// from the same `session_epoch`, so identical words spoken after Stop -> Start
/// are never dropped or prefix-stripped as stale overlap.
pub(crate) fn resolve_whisper_overlap_text(
    store: &TranscriptStore,
    source: &str,
    session_epoch: u64,
    seg_id: &str,
    abs_start_ms: u64,
    collapsed: String,
) -> Option<String> {
    let cleaned = match store.last_final_segment(source, Some(seg_id)) {
        Some(prev)
            if is_same_session_segment(&prev.id, source, session_epoch)
                && abs_start_ms <= prev.end_timestamp.saturating_add(700) =>
        {
            if prev.text.trim().eq_ignore_ascii_case(collapsed.trim()) {
                return None;
            }
            strip_overlap_prefix(&prev.text, &collapsed)
        }
        _ => collapsed,
    };
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

#[allow(clippy::too_many_arguments)]
fn process_chunk_with_engine(
    eng: &TranscriptionEngine,
    worker_session: Option<&mut WhisperWorkerSession>,
    loaded_model_name: Option<&str>,
    session_epoch: u64,
    base_timestamp_ms: u64,
    chunk: &QueuedChunk,
    lang: Option<&str>,
    custom_initial_prompt: Option<String>,
    app: &tauri::AppHandle,
    store: &Arc<TranscriptStore>,
    segment_counter: &AtomicU64,
    inference_success: &AtomicU64,
    segments_emitted: &AtomicU64,
    last_whisper_input_stats: &Arc<Mutex<Option<PcmBufferStats>>>,
    last_whisper_result: &Arc<Mutex<Option<String>>>,
    last_error: &Arc<Mutex<Option<String>>>,
    source_pipeline: &Arc<SourcePipelineState>,
) -> Result<(), String> {
    let stats = PcmBufferStats::from_f32(&chunk.pcm, chunk.sample_rate, 1);
    if let Ok(mut slot) = last_whisper_input_stats.lock() {
        *slot = Some(stats.clone());
    }
    if let Ok(mut slot) = source_pipeline.last_whisper_input_stats.lock() {
        *slot = Some(stats.clone());
    }

    source_pipeline
        .whisper_chunks_received
        .fetch_add(1, Ordering::Relaxed);
    if chunk.is_final {
        source_pipeline.final_chunks.fetch_add(1, Ordering::Relaxed);
    } else {
        source_pipeline
            .provisional_chunks
            .fetch_add(1, Ordering::Relaxed);
    }

    if chunk.pcm.len() < MIN_INFERENCE_SAMPLES {
        let msg = format!(
            "Skipped short chunk ({} samples < {})",
            chunk.pcm.len(),
            MIN_INFERENCE_SAMPLES
        );
        if let Ok(mut slot) = last_whisper_result.lock() {
            *slot = Some(msg.clone());
        }
        if let Ok(mut slot) = source_pipeline.last_whisper_result.lock() {
            *slot = Some(msg);
        }
        return Ok(());
    }

    let source = chunk.source.as_str();
    let is_final = chunk.is_final;
    // Model-aware decoding:
    // - Oriserve Hinglish Swift uses greedy (`beam=1`, `temp_inc=0.0`, no prompt) and
    //   `language="en"` per Run 3 benchmark results (1.86x faster than "auto" with identical Roman output).
    // - Other Whisper models retain existing two-stage decoding unchanged.
    let decoding_config =
        decoding_config_for_model(loaded_model_name, is_final, custom_initial_prompt);
    let whisper_lang = resolve_whisper_language_for_model(lang, loaded_model_name);
    let queue_wait_ms = chunk.timestamp.elapsed().as_millis() as u64;
    let window_ms = (chunk.pcm.len() as u64 * 1000) / chunk.sample_rate.max(1) as u64;
    let inference_start = Instant::now();
    let inference_result = match worker_session {
        Some(session) => {
            session.transcribe_with_config(&chunk.pcm, Some(whisper_lang), &decoding_config)
        }
        None => eng.transcribe_with_config(&chunk.pcm, Some(whisper_lang), &decoding_config),
    };
    let report = match inference_result {
        Ok(r) => {
            inference_success.fetch_add(1, Ordering::Relaxed);
            source_pipeline
                .whisper_inference_success
                .fetch_add(1, Ordering::Relaxed);
            r
        }
        Err(err) => {
            eprintln!("Whisper inference error ({}): {}", source, err);
            if let Ok(mut slot) = last_error.lock() {
                *slot = Some(err.clone());
            }
            if let Ok(mut slot) = source_pipeline.last_error.lock() {
                *slot = Some(err.clone());
            }
            let err_summary = format!("ERROR ({}): {}", source, err);
            if let Ok(mut slot) = last_whisper_result.lock() {
                *slot = Some(err_summary.clone());
            }
            if let Ok(mut slot) = source_pipeline.last_whisper_result.lock() {
                *slot = Some(err_summary);
            }
            let _ = app.emit(
                "transcription-error",
                json!({ "source": source, "error": err }),
            );
            return Err(err);
        }
    };
    let inference_ms = inference_start.elapsed().as_millis() as u64;
    let rtf = if window_ms > 0 {
        inference_ms as f64 / window_ms as f64
    } else {
        0.0
    };
    source_pipeline.record_timing(queue_wait_ms, inference_ms, rtf);

    let summary = if report.non_empty_segment_count == 0 {
        format!(
            "OK ({}): 0 non-empty (raw={}, lang={}, max_no_speech={:.3}, wait={}ms, infer={}ms, win={}ms, rtf={:.2}x)",
            if is_final { "final" } else { "provisional" },
            report.raw_segment_count,
            report.language_param,
            report.max_no_speech_prob,
            queue_wait_ms,
            inference_ms,
            window_ms,
            rtf
        )
    } else {
        format!(
            "OK ({}): {} sub-seg (lang={}, max_no_speech={:.3}, wait={}ms, infer={}ms, win={}ms, rtf={:.2}x)",
            if is_final { "final" } else { "provisional" },
            report.non_empty_segment_count,
            report.language_param,
            report.max_no_speech_prob,
            queue_wait_ms,
            inference_ms,
            window_ms,
            rtf
        )
    };
    if let Ok(mut slot) = last_whisper_result.lock() {
        *slot = Some(summary.clone());
    }
    if let Ok(mut slot) = source_pipeline.last_whisper_result.lock() {
        *slot = Some(summary);
    }

    // Merge all valid sub-segments inside this utterance window into ONE coherent
    // utterance entry instead of fragmenting a single sentence across permanent rows.
    let mut raw_parts = Vec::new();
    let mut min_start_cs = i64::MAX;
    let mut max_end_cs = 0i64;
    let mut worst_no_speech = 0.0f32;

    for seg in report.segments {
        let raw_text = seg.text.trim();
        if is_hallucination_artifact(raw_text, seg.no_speech_prob) {
            continue;
        }
        min_start_cs = min_start_cs.min(seg.start_timestamp.max(0));
        max_end_cs = max_end_cs.max(seg.end_timestamp.max(0));
        worst_no_speech = worst_no_speech.max(seg.no_speech_prob);
        raw_parts.push(raw_text.to_string());
    }

    if raw_parts.is_empty() {
        tracing::info!(
            source = %source,
            utterance_id = chunk.utterance_id,
            is_final,
            window_ms,
            queue_wait_ms,
            inference_ms,
            rtf = format_args!("{:.2}", rtf),
            emitted = 0,
            "Whisper window produced no speech segments"
        );
        return Ok(());
    }

    let raw_joined = raw_parts.join(" ");
    let collapsed = collapse_repetition_loop(&raw_joined);
    if collapsed.is_empty() {
        return Ok(());
    }

    let (rel_start_ms, rel_end_ms) = compute_abs_segment_ms(
        chunk.start_time,
        if min_start_cs == i64::MAX {
            0
        } else {
            min_start_cs
        },
        max_end_cs,
    );
    let abs_start_ms = base_timestamp_ms.saturating_add(rel_start_ms);
    let abs_end_ms = base_timestamp_ms
        .saturating_add(rel_end_ms)
        .max(abs_start_ms);

    let seg_id = if chunk.utterance_id > 0 {
        format_session_segment_id(source, session_epoch, chunk.utterance_id)
    } else {
        format!("seg-{}", segment_counter.fetch_add(1, Ordering::SeqCst))
    };

    // O(1) tail lookup scoped to the current `session_epoch` so restarted sessions
    // never collide with or strip words against a previous session's final utterance.
    let Some(cleaned) = resolve_whisper_overlap_text(
        store,
        source,
        session_epoch,
        &seg_id,
        abs_start_ms,
        collapsed,
    ) else {
        return Ok(());
    };

    let lang_label = resolve_segment_language_label(lang, loaded_model_name);
    store.upsert_segment(
        &seg_id,
        source,
        cleaned.clone(),
        abs_start_ms,
        abs_end_ms,
        Some(lang_label.to_string()),
        is_final,
    );
    if is_final {
        segments_emitted.fetch_add(1, Ordering::Relaxed);
        source_pipeline
            .whisper_segments_emitted
            .fetch_add(1, Ordering::Relaxed);
    }

    let end_to_end_ms = chunk.captured_at.map(|t| t.elapsed().as_millis() as u64);
    if let Some(e2e_ms) = end_to_end_ms {
        source_pipeline.record_emit_latency(chunk.utterance_id, is_final, e2e_ms);
    }

    // Emit `raw_text` alongside cleaned text and numeric timing metrics without logging transcript contents.
    let _ = app.emit(
        "transcription-segment",
        json!({
            "segment_id": seg_id,
            "utterance_id": chunk.utterance_id,
            "source": source,
            "text": cleaned,
            "raw_text": raw_joined,
            "no_speech_prob": worst_no_speech,
            "start_timestamp": abs_start_ms,
            "end_timestamp": abs_end_ms,
            "language": lang_label,
            "is_final": is_final,
            "queue_wait_ms": queue_wait_ms,
            "inference_ms": inference_ms,
            "end_to_end_ms": end_to_end_ms,
        }),
    );
    tracing::info!(
        segment_id = %seg_id,
        utterance_id = chunk.utterance_id,
        source = %source,
        is_final,
        window_ms,
        queue_wait_ms,
        inference_ms,
        end_to_end_ms = end_to_end_ms.unwrap_or(0),
        rtf = format_args!("{:.2}", rtf),
        no_speech_prob = worst_no_speech,
        "Emitted utterance transcription update"
    );

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn spawn_source_ingestion(
    thread_name: &str,
    source: &'static str,
    rx: std::sync::mpsc::Receiver<crate::audio::PcmFrame>,
    running: Arc<AtomicBool>,
    producer: crate::transcription::queue::InferenceProducer,
    vad_counter: Arc<AtomicU64>,
    vad_speech_frames: Arc<AtomicU64>,
    vad_silence_frames: Arc<AtomicU64>,
    last_vad_input_stats: Arc<Mutex<Option<PcmBufferStats>>>,
    last_vad_output_stats: Arc<Mutex<Option<PcmBufferStats>>>,
    source_pipeline: Arc<SourcePipelineState>,
) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            let scheduler = VadScheduler::new(VadConfig::default());
            let mut resampler = StatefulResampler::new(16000);
            let mut last_captured_at: Option<Instant> = None;
            scheduler.start();
            let mut prev_speech = 0u64;
            let mut prev_silence = 0u64;

            while running.load(Ordering::SeqCst) {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(frame) => {
                        let captured_at = frame.captured_at;
                        if captured_at.is_some() {
                            last_captured_at = captured_at;
                        }
                        let in_stats =
                            PcmBufferStats::from_f32(&frame.samples, frame.sample_rate, 1);
                        if let Ok(mut slot) = last_vad_input_stats.try_lock() {
                            *slot = Some(in_stats.clone());
                        }
                        if let Ok(mut slot) = source_pipeline.last_vad_input_stats.try_lock() {
                            *slot = Some(in_stats);
                        }
                        if let Some(chunk) = scheduler.ingest_audio_with_resampler(
                            source,
                            &frame.samples,
                            frame.sample_rate,
                            &mut resampler,
                        ) {
                            let out_stats =
                                PcmBufferStats::from_f32(&chunk.pcm, chunk.sample_rate, 1);
                            if let Ok(mut slot) = last_vad_output_stats.lock() {
                                *slot = Some(out_stats.clone());
                            }
                            if let Ok(mut slot) = source_pipeline.last_vad_output_stats.lock() {
                                *slot = Some(out_stats);
                            }
                            if chunk.pcm.len() >= MIN_INFERENCE_SAMPLES {
                                vad_counter.fetch_add(1, Ordering::Relaxed);
                                source_pipeline
                                    .vad_chunks_emitted
                                    .fetch_add(1, Ordering::Relaxed);
                                let duration_ms = (chunk.pcm.len() as u64 * 1000) / 16000;
                                tracing::info!(
                                    source = %source,
                                    utterance_id = chunk.utterance_id,
                                    is_final = chunk.is_final,
                                    samples = chunk.pcm.len(),
                                    duration_ms,
                                    start_samples = chunk.start_time,
                                    "Submitting live audio window to Whisper queue"
                                );
                                producer.try_send_utterance_timed(
                                    source.to_string(),
                                    chunk.pcm,
                                    chunk.start_time,
                                    16000,
                                    chunk.utterance_id,
                                    chunk.is_final,
                                    captured_at,
                                );
                            }
                        }

                        let cur_speech = scheduler.speech_frames();
                        let cur_silence = scheduler.silence_frames();
                        if cur_speech > prev_speech {
                            vad_speech_frames
                                .fetch_add(cur_speech - prev_speech, Ordering::Relaxed);
                            prev_speech = cur_speech;
                        }
                        if cur_silence > prev_silence {
                            vad_silence_frames
                                .fetch_add(cur_silence - prev_silence, Ordering::Relaxed);
                            prev_silence = cur_silence;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }

            scheduler.stop();

            // Flush any buffered trailing speech once as a finalized utterance.
            if let Some(chunk) = scheduler.flush_if_speech(source) {
                let out_stats = PcmBufferStats::from_f32(&chunk.pcm, chunk.sample_rate, 1);
                if let Ok(mut slot) = last_vad_output_stats.lock() {
                    *slot = Some(out_stats.clone());
                }
                if let Ok(mut slot) = source_pipeline.last_vad_output_stats.lock() {
                    *slot = Some(out_stats);
                }
                if chunk.pcm.len() >= MIN_INFERENCE_SAMPLES {
                    vad_counter.fetch_add(1, Ordering::Relaxed);
                    source_pipeline
                        .vad_chunks_emitted
                        .fetch_add(1, Ordering::Relaxed);
                    let duration_ms = (chunk.pcm.len() as u64 * 1000) / 16000;
                    tracing::info!(
                        source = %source,
                        utterance_id = chunk.utterance_id,
                        is_final = true,
                        samples = chunk.pcm.len(),
                        duration_ms,
                        "Flushing trailing speech window on stop"
                    );
                    producer.try_send_utterance_timed(
                        source.to_string(),
                        chunk.pcm,
                        chunk.start_time,
                        16000,
                        chunk.utterance_id,
                        true,
                        last_captured_at,
                    );
                }
            }
        })
        .map_err(|e| format!("Failed to spawn {} ingestion thread: {}", source, e))
}

/// Starts the live incremental transcription pipeline against the already
/// loaded Whisper engine and existing `AudioManager` singleton.
/// Reused by both the dashboard command and the Floating Widget session toggle.
/// Dispatches to the true streaming English engine when active and compatible,
/// or falls back cleanly to the existing Phase 1 Whisper pipeline.
pub fn start_pipeline_for_app(
    app: &tauri::AppHandle,
    state: &AppState,
    language: Option<String>,
) -> Result<(), String> {
    let preferred_engine = state
        .active_engine
        .lock()
        .map(|g| *g)
        .unwrap_or(AsrEngineKind::Whisper);
    let streaming_lang = state
        .streaming_engine
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|e| e.language().to_string()));
    let streaming_loaded = streaming_lang.is_some();
    let whisper_loaded = state.engine.lock().map(|g| g.is_some()).unwrap_or(false);
    let norm_lang = normalize_language(language.as_deref());
    let is_english_compatible = match language.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
        None => true,
        Some(ref s) if s.is_empty() || s == "en" || s == "english" || s == "auto" => true,
        _ => norm_lang == Some("en"),
    };
    let is_hindi_requested = norm_lang == Some("hi");

    if preferred_engine == AsrEngineKind::SherpaOnnxStreaming && streaming_loaded {
        let eng_lang = streaming_lang.as_deref().unwrap_or("en");
        if (eng_lang == "en" && is_english_compatible) || (eng_lang == "hi" && is_hindi_requested) {
            return start_streaming_pipeline_for_app(app, state, Some(eng_lang.to_string()));
        }
        if whisper_loaded {
            return start_whisper_pipeline_for_app(app, state, language);
        }
        return Err(if is_hindi_requested {
            "Loaded streaming model is English-only. Select 'indic-lekhan-hi' or switch to Whisper for Hindi transcription."
                .to_string()
        } else if eng_lang == "hi" {
            "Loaded streaming model is Hindi-only ('indic-lekhan-hi'). Select an English Zipformer model or switch to Whisper."
                .to_string()
        } else {
            "Streaming Zipformer does not support Hinglish yet. Switch to Whisper for Hinglish transcription."
                .to_string()
        });
    }

    if whisper_loaded {
        return start_whisper_pipeline_for_app(app, state, language);
    }
    if streaming_loaded {
        let eng_lang = streaming_lang.as_deref().unwrap_or("en");
        if (eng_lang == "en" && is_english_compatible) || (eng_lang == "hi" && is_hindi_requested) {
            return start_streaming_pipeline_for_app(app, state, Some(eng_lang.to_string()));
        }
    }

    Err("No transcription engine initialized. Download and initialize a streaming model or Whisper model first.".to_string())
}

fn spawn_streaming_worker_thread(
    thread_name: &str,
    source: &'static str,
    language: String,
    session_epoch: u64,
    base_timestamp_ms: u64,
    rx: std::sync::mpsc::Receiver<crate::audio::PcmFrame>,
    running: Arc<AtomicBool>,
    stream: Box<dyn crate::transcription::streaming_asr::AsrStream>,
    app: tauri::AppHandle,
    store: Arc<TranscriptStore>,
    source_pipeline: Arc<SourcePipelineState>,
    total_segments_emitted: Arc<AtomicU64>,
    last_error: Arc<Mutex<Option<String>>>,
) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            let source_label = source.to_string();
            let app_err = app.clone();
            let err_pipe = Arc::clone(&source_pipeline);
            let shared_err = Arc::clone(&last_error);

            let final_stats = run_streaming_source_worker(
                source,
                &language,
                AsrEngineKind::SherpaOnnxStreaming,
                rx,
                running,
                stream,
                move |res, stats| {
                    let seg_id =
                        format_session_segment_id(&res.source, session_epoch, res.utterance_id);
                    let start_ts_ms = base_timestamp_ms.saturating_add(res.start_timestamp_ms);
                    let end_ts_ms = base_timestamp_ms
                        .saturating_add(res.end_timestamp_ms)
                        .max(start_ts_ms);
                    store.upsert_segment_detailed(
                        &seg_id,
                        &res.source,
                        res.full_text.clone(),
                        start_ts_ms,
                        end_ts_ms,
                        Some(res.language.clone()),
                        res.is_final,
                        Some(res.confirmed_text.clone()),
                        if res.provisional_text.is_empty() {
                            None
                        } else {
                            Some(res.provisional_text.clone())
                        },
                        Some(res.engine.clone()),
                    );

                    source_pipeline
                        .streaming_frames_processed
                        .store(stats.frames_processed, Ordering::Relaxed);
                    source_pipeline
                        .partial_updates_emitted
                        .store(stats.partial_updates_emitted, Ordering::Relaxed);
                    source_pipeline
                        .duplicate_updates_suppressed
                        .store(stats.duplicate_updates_suppressed, Ordering::Relaxed);
                    source_pipeline.record_timing(
                        res.queue_wait_ms,
                        res.inference_ms,
                        stats.last_rtf,
                    );
                    source_pipeline.record_update_interval(res.update_interval_ms);
                    if let Some(e2e_ms) = res.end_to_end_ms {
                        source_pipeline.record_emit_latency(res.utterance_id, res.is_final, e2e_ms);
                    }
                    if res.is_final {
                        source_pipeline
                            .whisper_segments_emitted
                            .fetch_add(1, Ordering::Relaxed);
                        total_segments_emitted.fetch_add(1, Ordering::Relaxed);
                    }

                    let _ = app.emit(
                        "transcription-segment",
                        json!({
                            "segment_id": seg_id,
                            "utterance_id": res.utterance_id,
                            "source": res.source,
                            "text": res.full_text,
                            "confirmed_text": res.confirmed_text,
                            "provisional_text": res.provisional_text,
                            "start_timestamp": start_ts_ms,
                            "end_timestamp": end_ts_ms,
                            "language": res.language,
                            "is_final": res.is_final,
                            "engine": res.engine,
                            "queue_wait_ms": res.queue_wait_ms,
                            "inference_ms": res.inference_ms,
                            "end_to_end_ms": res.end_to_end_ms,
                            "update_interval_ms": res.update_interval_ms,
                        }),
                    );
                    tracing::info!(
                        segment_id = %seg_id,
                        source = %res.source,
                        is_final = res.is_final,
                        queue_wait_ms = res.queue_wait_ms,
                        inference_ms = res.inference_ms,
                        end_to_end_ms = res.end_to_end_ms.unwrap_or(0),
                        update_interval_ms = res.update_interval_ms.unwrap_or(0),
                        rtf = format_args!("{:.2}", stats.last_rtf),
                        "Emitted streaming ASR update"
                    );
                },
                move |src, err| {
                    if let Ok(mut slot) = err_pipe.last_error.lock() {
                        *slot = Some(err.clone());
                    }
                    if let Ok(mut slot) = shared_err.lock() {
                        *slot = Some(err.clone());
                    }
                    let _ = app_err.emit(
                        "transcription-error",
                        json!({ "source": src, "error": err }),
                    );
                },
            );

            tracing::info!(
                source = %source_label,
                frames_processed = final_stats.frames_processed,
                partials = final_stats.partial_updates_emitted,
                finals = final_stats.final_segments_emitted,
                "Streaming ASR worker exited cleanly"
            );
        })
        .map_err(|e| format!("Failed to spawn {} streaming worker: {}", source, e))
}

fn start_streaming_pipeline_for_app(
    app: &tauri::AppHandle,
    state: &AppState,
    language: Option<String>,
) -> Result<(), String> {
    let eng = state.try_begin_streaming_pipeline_start()?;
    let active_lang = language
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| eng.language().to_string());
    state.reset_pipeline_diagnostics();
    state.set_active_language(Some(active_lang.clone()));

    let mic_stream = eng.create_stream("microphone").map_err(|e| {
        let _ = state.stop_pipeline_workers();
        e.to_string()
    })?;
    let sys_stream = eng.create_stream("system").map_err(|e| {
        let _ = state.stop_pipeline_workers();
        e.to_string()
    })?;

    let (mic_rx, system_rx) = match get_audio_manager().lock() {
        Ok(mut audio_mgr) => (
            audio_mgr.setup_mic_pcm_sink(),
            audio_mgr.setup_system_pcm_sink(),
        ),
        Err(e) => {
            let _ = state.stop_pipeline_workers();
            return Err(format!("Failed to lock audio manager: {}", e));
        }
    };

    let store = Arc::new(state.transcript_store.clone());
    let session_epoch = state.next_session_epoch();
    let mic_base_ts_ms = store.max_end_timestamp("microphone");
    let sys_base_ts_ms = store.max_end_timestamp("system");

    let mic_handle = match spawn_streaming_worker_thread(
        "mic-streaming-worker",
        "microphone",
        active_lang.clone(),
        session_epoch,
        mic_base_ts_ms,
        mic_rx,
        Arc::clone(&state.transcription_running),
        mic_stream,
        app.clone(),
        Arc::clone(&store),
        Arc::clone(&state.mic_pipeline),
        Arc::clone(&state.whisper_segments_emitted),
        Arc::clone(&state.last_inference_error),
    ) {
        Ok(h) => h,
        Err(e) => {
            let _ = state.stop_pipeline_workers();
            return Err(e);
        }
    };
    if let Ok(mut slot) = state.mic_ingestion_task.lock() {
        *slot = Some(mic_handle);
    }

    let sys_handle = match spawn_streaming_worker_thread(
        "system-streaming-worker",
        "system",
        active_lang.clone(),
        session_epoch,
        sys_base_ts_ms,
        system_rx,
        Arc::clone(&state.transcription_running),
        sys_stream,
        app.clone(),
        Arc::clone(&store),
        Arc::clone(&state.system_pipeline),
        Arc::clone(&state.whisper_segments_emitted),
        Arc::clone(&state.last_inference_error),
    ) {
        Ok(h) => h,
        Err(e) => {
            let _ = state.stop_pipeline_workers();
            return Err(e);
        }
    };
    if let Ok(mut slot) = state.system_ingestion_task.lock() {
        *slot = Some(sys_handle);
    }

    let _ = app.emit(
        "transcription-status",
        json!({
            "state": "running",
            "active_engine": AsrEngineKind::SherpaOnnxStreaming.as_str(),
            "model_id": eng.model_id(),
            "active_language": active_lang,
            "segments_total": state.whisper_segments_emitted.load(Ordering::Relaxed),
        }),
    );

    Ok(())
}

/// Starts the live incremental Whisper pipeline against the already loaded
/// Whisper engine and existing `AudioManager` singleton.
fn start_whisper_pipeline_for_app(
    app: &tauri::AppHandle,
    state: &AppState,
    language: Option<String>,
) -> Result<(), String> {
    // Atomically verify Idle + engine ready and mark Running before spawning workers.
    let eng = state.try_begin_pipeline_start_with_engine()?;
    state.reset_pipeline_diagnostics();

    let queue = BoundedInferenceQueue::new(
        INFERENCE_QUEUE_CAPACITY,
        Arc::clone(&state.queue_metrics),
        QueueFullPolicy::DropOldest,
    )
    .map_err(|e| {
        let _ = state.stop_pipeline_workers();
        format!("Failed to create inference queue: {}", e)
    })?;

    let mut consumer = queue.consumer();
    let mic_producer = queue.producer();
    let system_producer = queue.producer();

    // Configure both PCM sinks once and release AudioManager lock immediately.
    let (mic_rx, system_rx) = match get_audio_manager().lock() {
        Ok(mut audio_mgr) => (
            audio_mgr.setup_mic_pcm_sink(),
            audio_mgr.setup_system_pcm_sink(),
        ),
        Err(e) => {
            let _ = state.stop_pipeline_workers();
            return Err(format!("Failed to lock audio manager: {}", e));
        }
    };

    if let Ok(mut queue_slot) = state.inference_queue.lock() {
        *queue_slot = Some(queue.clone());
    }

    let running_whisper = Arc::clone(&state.transcription_running);
    let running_mic = Arc::clone(&state.transcription_running);
    let running_sys = Arc::clone(&state.transcription_running);

    let store = Arc::new(state.transcript_store.clone());
    let session_epoch = state.next_session_epoch();
    let mic_base_ts_ms = store.max_end_timestamp("microphone");
    let sys_base_ts_ms = store.max_end_timestamp("system");
    let app_clone = app.clone();
    let seg_counter = Arc::clone(&state.segment_counter);
    let chunks_received = Arc::clone(&state.whisper_chunks_received);
    let inference_success = Arc::clone(&state.whisper_inference_success);
    let segments_emitted = Arc::clone(&state.whisper_segments_emitted);
    let last_whisper_input_stats = Arc::clone(&state.last_whisper_input_stats);
    let last_whisper_result = Arc::clone(&state.last_whisper_result);
    let last_error = Arc::clone(&state.last_inference_error);
    let mic_pipeline = Arc::clone(&state.mic_pipeline);
    let system_pipeline = Arc::clone(&state.system_pipeline);
    let metrics_ref = Arc::clone(&state.queue_metrics);
    state.set_active_language(language);
    let active_language = Arc::clone(&state.active_language);
    let custom_prompt = Arc::clone(&state.custom_initial_prompt);
    let loaded_model_name = state.loaded_model_name.lock().ok().and_then(|g| g.clone());
    let loaded_model_for_worker = loaded_model_name.clone();
    let active_lang_snapshot = active_language
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_else(|| "auto".to_string());
    let effective_whisper_lang = resolve_whisper_language_for_model(
        Some(&active_lang_snapshot),
        loaded_model_name.as_deref(),
    );

    let whisper_handle = match std::thread::Builder::new()
        .name("whisper-worker".to_string())
        .spawn(move || {
            // Reuse one WhisperState across chunks to avoid per-inference allocations.
            let mut worker_session = match eng.create_worker_session() {
                Ok(session) => Some(session),
                Err(err) => {
                    eprintln!("Failed to initialize reusable Whisper session: {}", err);
                    None
                }
            };
            while running_whisper.load(Ordering::SeqCst) || consumer.len() > 0 {
                let chunk = match consumer.recv_timeout(Duration::from_millis(100)) {
                    Some(c) => c,
                    None => continue,
                };

                let current_lang = active_language.lock().ok().and_then(|g| g.clone());
                let current_prompt = custom_prompt.lock().ok().and_then(|g| g.clone());
                let (source_pipeline, source_base_ts_ms) = if chunk.source == "system" {
                    (&system_pipeline, sys_base_ts_ms)
                } else {
                    (&mic_pipeline, mic_base_ts_ms)
                };

                chunks_received.fetch_add(1, Ordering::Relaxed);
                let chunk_ms = (chunk.pcm.len() as u64 * 1000) / chunk.sample_rate.max(1) as u64;
                let inference_start = Instant::now();
                let res = process_chunk_with_engine(
                    &eng,
                    worker_session.as_mut(),
                    loaded_model_for_worker.as_deref(),
                    session_epoch,
                    source_base_ts_ms,
                    &chunk,
                    current_lang.as_deref(),
                    current_prompt,
                    &app_clone,
                    &store,
                    &seg_counter,
                    &inference_success,
                    &segments_emitted,
                    &last_whisper_input_stats,
                    &last_whisper_result,
                    &last_error,
                    source_pipeline,
                );
                let duration_ns = inference_start.elapsed().as_nanos() as u64;
                let duration_ms = duration_ns / 1_000_000;
                metrics_ref.record_inference_duration(duration_ns);
                tracing::info!(
                    source = %chunk.source,
                    chunk_ms,
                    inference_ms = duration_ms,
                    ok = res.is_ok(),
                    total_segments = segments_emitted.load(Ordering::Relaxed),
                    "Completed live Whisper inference window"
                );
            }
        }) {
        Ok(h) => h,
        Err(e) => {
            let _ = state.stop_pipeline_workers();
            return Err(format!("Failed to spawn Whisper worker thread: {}", e));
        }
    };

    if let Ok(mut slot) = state.transcription_task.lock() {
        *slot = Some(whisper_handle);
    }

    let mic_handle = match spawn_source_ingestion(
        "mic-ingestion",
        "microphone",
        mic_rx,
        running_mic,
        mic_producer,
        Arc::clone(&state.vad_mic_chunks_emitted),
        Arc::clone(&state.vad_speech_frames),
        Arc::clone(&state.vad_silence_frames),
        Arc::clone(&state.last_vad_input_stats),
        Arc::clone(&state.last_vad_output_stats),
        Arc::clone(&state.mic_pipeline),
    ) {
        Ok(h) => h,
        Err(e) => {
            let _ = state.stop_pipeline_workers();
            return Err(e);
        }
    };

    if let Ok(mut slot) = state.mic_ingestion_task.lock() {
        *slot = Some(mic_handle);
    }

    let sys_handle = match spawn_source_ingestion(
        "system-ingestion",
        "system",
        system_rx,
        running_sys,
        system_producer,
        Arc::clone(&state.vad_system_chunks_emitted),
        Arc::clone(&state.vad_speech_frames),
        Arc::clone(&state.vad_silence_frames),
        Arc::clone(&state.last_vad_input_stats),
        Arc::clone(&state.last_vad_output_stats),
        Arc::clone(&state.system_pipeline),
    ) {
        Ok(h) => h,
        Err(e) => {
            let _ = state.stop_pipeline_workers();
            return Err(e);
        }
    };

    if let Ok(mut slot) = state.system_ingestion_task.lock() {
        *slot = Some(sys_handle);
    }

    let _ = app.emit(
        "transcription-status",
        json!({
            "state": "running",
            "active_engine": AsrEngineKind::Whisper.as_str(),
            "model_id": loaded_model_name,
            "active_language": active_lang_snapshot,
            "effective_whisper_lang": effective_whisper_lang,
            "segments_total": state.whisper_segments_emitted.load(Ordering::Relaxed),
        }),
    );

    Ok(())
}

#[tauri::command]
pub fn start_transcription_pipeline_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    _model_name: String,
    language: Option<String>,
) -> Result<(), String> {
    start_pipeline_for_app(&app, &state, language)
}

#[tauri::command]
pub async fn stop_transcription_pipeline_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let _ = app.emit(
        "transcription-status",
        json!({
            "state": "finalizing",
            "segments_total": state.whisper_segments_emitted.load(Ordering::Relaxed),
        }),
    );

    let outcome = match state.begin_pipeline_shutdown() {
        BeginShutdownOutcome::RunCleanup(work) => {
            tauri::async_runtime::spawn_blocking(move || work.execute())
                .await
                .map_err(|e| format!("Pipeline shutdown task failed: {}", e))??;
            Ok(())
        }
        BeginShutdownOutcome::WaitForExisting => {
            let lifecycle = Arc::clone(&state.pipeline_lifecycle);
            tauri::async_runtime::spawn_blocking(move || {
                let (lock, cvar) = &*lifecycle;
                let guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                drop(cvar.wait_while(guard, |phase| *phase == PipelinePhase::Stopping));
            })
            .await
            .map_err(|e| format!("Failed waiting for pipeline shutdown: {}", e))?;
            Ok(())
        }
        BeginShutdownOutcome::AlreadyIdle => Ok(()),
    };

    let segments_total = state.whisper_segments_emitted.load(Ordering::Relaxed);
    tracing::info!(
        segments_total,
        "Transcription pipeline finalized and stopped"
    );
    let _ = app.emit(
        "transcription-status",
        json!({
            "state": "stopped",
            "segments_total": segments_total,
        }),
    );
    let _ = app.emit(
        "transcription-finalized",
        json!({
            "segments_total": segments_total,
            "ok": outcome.is_ok(),
        }),
    );

    outcome
}

#[tauri::command]
pub fn list_streaming_models_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<StreamingModelCatalogItem>, String> {
    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        let dir = default_models_dir(&app)?;
        state.ensure_model_manager(dir)?;
    }
    let models_dir = state.models_dir()?;
    Ok(StreamingModelManager::new(models_dir).list_catalog())
}

#[tauri::command]
pub fn get_streaming_model_status_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    model_id: Option<String>,
) -> Result<StreamingModelStatus, String> {
    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        if let Ok(dir) = default_models_dir(&app) {
            let _ = state.ensure_model_manager(dir);
        }
    }
    let id = model_id.unwrap_or_else(|| DEFAULT_STREAMING_MODEL_ID.to_string());
    let (models_root, model_downloaded) = match state.models_dir() {
        Ok(dir) => {
            let mgr = StreamingModelManager::new(dir);
            let exists = mgr.resolve_model_paths(&id).is_ok();
            (Some(mgr.models_root().display().to_string()), exists)
        }
        Err(_) => (None, false),
    };
    let loaded_model_id = state
        .loaded_streaming_model_id
        .lock()
        .ok()
        .and_then(|g| g.clone());
    // Model-specific readiness: matches Whisper's `model_status` semantics.
    // Still returns the actual `loaded_model_id` even when it differs from `id`.
    let engine_ready = state.is_streaming_model_ready(&id);
    let whisper_engine_ready = state.engine.lock().map(|g| g.is_some()).unwrap_or(false);
    let active_engine = state
        .active_engine
        .lock()
        .map(|g| g.as_str().to_string())
        .unwrap_or_else(|_| AsrEngineKind::Whisper.as_str().to_string());

    let migrating = app
        .state::<crate::storage::StorageState>()
        .migration()
        .is_model_migrating(&id);

    Ok(StreamingModelStatus {
        active_engine,
        model_id: id,
        model_downloaded,
        engine_ready,
        loaded_model_id,
        initializing: state.streaming_initializing.load(Ordering::SeqCst),
        models_root,
        whisper_engine_ready,
        migrating,
    })
}

#[tauri::command]
pub async fn download_streaming_model_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    model_id: String,
) -> Result<String, String> {
    if app
        .state::<crate::storage::StorageState>()
        .migration()
        .is_models_active()
    {
        return Err(
            "Model migration is currently in progress; please wait before downloading.".to_string(),
        );
    }
    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        let dir = default_models_dir(&app)?;
        state.ensure_model_manager(dir)?;
    }
    if StreamingModelManager::spec(&model_id).is_none() {
        return Err(format!("Unsupported streaming model '{}'.", model_id));
    }
    let models_dir = state.models_dir()?;
    let cancel_flag = state.register_streaming_download(&model_id)?;
    let _guard = DownloadGuard {
        active_downloads: &state.active_streaming_downloads,
        model_name: model_id.clone(),
    };

    let app_clone = app.clone();
    let id_clone = model_id.clone();
    let flag_clone = Arc::clone(&cancel_flag);

    let resolved = tauri::async_runtime::spawn_blocking(move || {
        let mgr = StreamingModelManager::new(models_dir);
        mgr.download_model_with_progress(&id_clone, &flag_clone, |progress| {
            let _ = app_clone.emit("streaming-download-progress", &progress);
        })
    })
    .await
    .map_err(|e| format!("Streaming model download task failed: {}", e))??;

    Ok(resolved.model_dir.display().to_string())
}

#[tauri::command]
pub fn cancel_streaming_model_download_command(
    state: State<'_, AppState>,
    model_id: String,
) -> Result<bool, String> {
    state.cancel_streaming_download(&model_id)
}

pub const STREAMING_INIT_TIMEOUT_SECS: u64 = 45;

pub(crate) fn init_streaming_asr_with_loader<F, S>(
    state: &AppState,
    model_id: &str,
    timeout: Duration,
    mut on_stage: S,
    loader: F,
) -> Result<(), String>
where
    F: FnOnce() -> Result<Arc<dyn StreamingAsrEngine>, String> + Send + 'static,
    S: FnMut(&str, Option<&str>),
{
    on_stage("requested", None);
    if state.pipeline_phase() != PipelinePhase::Idle {
        let err =
            "Cannot initialize streaming ASR engine while transcription pipeline is running or stopping"
                .to_string();
        on_stage("failed", Some(&err));
        return Err(err);
    }

    {
        let already_loaded = state
            .streaming_engine
            .lock()
            .map_err(|e| e.to_string())?
            .is_some();
        let loaded_id = state
            .loaded_streaming_model_id
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if already_loaded && loaded_id.as_deref() == Some(model_id) {
            if let Ok(mut active) = state.active_engine.lock() {
                *active = AsrEngineKind::SherpaOnnxStreaming;
            }
            state.set_active_language(Some(streaming_language_for_model(model_id).to_string()));
            on_stage("ready", None);
            return Ok(());
        }
    }

    let _init_guard = match InitGuard::try_acquire(&state.streaming_initializing) {
        Ok(g) => g,
        Err(err) => {
            on_stage("failed", Some(&err));
            return Err(err);
        }
    };

    on_stage("recognizer_starting", None);
    let (tx, rx) = std::sync::mpsc::channel();
    let spawn_res = std::thread::Builder::new()
        .name("sherpa-init".to_string())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(loader))
                .unwrap_or_else(|_| {
                    Err("Streaming ASR initialization panicked inside native loader.".to_string())
                });
            let _ = tx.send(result);
        });

    if let Err(e) = spawn_res {
        let err = format!("Failed to spawn streaming ASR initialization thread: {}", e);
        on_stage("failed", Some(&err));
        return Err(err);
    }

    let engine = match rx.recv_timeout(timeout) {
        Ok(Ok(eng)) => eng,
        Ok(Err(err)) => {
            on_stage("failed", Some(&err));
            return Err(err);
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            let err = format!(
                "Streaming ASR initialization timed out after {}s. Check model files, available RAM, and runtime DLLs.",
                timeout.as_secs()
            );
            on_stage("failed", Some(&err));
            return Err(err);
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            let err = "Streaming ASR initialization thread exited unexpectedly.".to_string();
            on_stage("failed", Some(&err));
            return Err(err);
        }
    };

    on_stage("recognizer_ready", None);
    // Verify independent per-source stream creation succeeds before declaring Ready.
    let mic_probe = engine.create_stream("init-mic-probe").map_err(|e| {
        let err = format!("Streaming microphone stream probe failed: {}", e);
        on_stage("failed", Some(&err));
        err
    })?;
    drop(mic_probe);
    let sys_probe = engine.create_stream("init-sys-probe").map_err(|e| {
        let err = format!("Streaming system-audio stream probe failed: {}", e);
        on_stage("failed", Some(&err));
        err
    })?;
    drop(sys_probe);
    on_stage("stream_verified", None);

    // Mutual exclusion: release Whisper weights only AFTER streaming engine is verified ready.
    let _ = state.try_clear_engine();
    if let Err(err) = state.try_store_streaming_engine(model_id, engine) {
        on_stage("failed", Some(&err));
        return Err(err);
    }
    on_stage("ready", None);
    Ok(())
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, Default)]
pub struct StartSessionOptions {
    pub engine: Option<String>,
    pub model_id: Option<String>,
    pub language: Option<String>,
    /// When true (Assistant Panel / Floating Widget / Sidebar), start configured
    /// microphone and system-audio devices independently. When false (Settings
    /// Start Transcription), require at least one audio source already active or
    /// auto-start only if requested.
    #[serde(default = "default_true")]
    pub start_audio: bool,
}

fn default_true() -> bool {
    true
}

pub fn parse_engine_kind(raw: &str) -> Option<AsrEngineKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sherpa_onnx_streaming" | "streaming" | "sherpa" => {
            Some(AsrEngineKind::SherpaOnnxStreaming)
        }
        "whisper" => Some(AsrEngineKind::Whisper),
        _ => None,
    }
}

pub(crate) fn streaming_language_for_model(model_id: &str) -> &'static str {
    if model_id.trim() == crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID {
        "hi"
    } else {
        "en"
    }
}

pub(crate) fn resolve_language_for_engine_switch(
    next: AsrEngineKind,
    loaded_streaming_model_id: Option<&str>,
    persisted_streaming_model: &str,
) -> Option<&'static str> {
    if next != AsrEngineKind::SherpaOnnxStreaming {
        return None;
    }
    let persisted = persisted_streaming_model.trim();
    if !persisted.is_empty() {
        Some(streaming_language_for_model(persisted))
    } else if let Some(loaded) = loaded_streaming_model_id {
        Some(streaming_language_for_model(loaded))
    } else {
        Some("en")
    }
}

/// Infers the effective request language when callers (Tray, Floating Widget,
/// audio source toggles) invoke `ensure_selected_engine_ready` with `None`
/// overrides. Respects the user's current `state_lang` and persisted streaming
/// model instead of letting an older loaded streaming model override them.
pub(crate) fn infer_effective_request_language(
    requested_engine: Option<&str>,
    requested_model: Option<&str>,
    requested_language: Option<&str>,
    state_engine: AsrEngineKind,
    persisted_engine: &str,
    persisted_streaming_model: &str,
    persisted_language: &str,
    streaming_loaded: Option<&str>,
    whisper_loaded: Option<&str>,
    state_lang: Option<&str>,
) -> Option<String> {
    if let Some(explicit) = requested_language.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(explicit.to_string());
    }

    let inferred_engine = requested_engine
        .and_then(parse_engine_kind)
        .or_else(|| {
            if streaming_loaded.is_some() && state_engine == AsrEngineKind::SherpaOnnxStreaming {
                Some(AsrEngineKind::SherpaOnnxStreaming)
            } else if whisper_loaded.is_some() && state_engine == AsrEngineKind::Whisper {
                Some(AsrEngineKind::Whisper)
            } else {
                parse_engine_kind(persisted_engine)
            }
        })
        .unwrap_or(state_engine);

    if inferred_engine == AsrEngineKind::SherpaOnnxStreaming {
        if let Some(model) = requested_model.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(streaming_language_for_model(model).to_string());
        }
        if let Some(norm) = normalize_language(state_lang) {
            return Some(norm.to_string());
        }
        if persisted_streaming_model.trim()
            == crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID
        {
            return Some("hi".to_string());
        }
        if streaming_loaded
            == Some(crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID)
        {
            return Some("hi".to_string());
        }
        return Some("en".to_string());
    }

    state_lang
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let trimmed = persisted_language.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        })
        .map(str::to_string)
}

/// Pure engine/model resolution shared by Assistant Panel, Floating Widget,
/// Sidebar, and Settings. Falls back from streaming Zipformer to Whisper when
/// the user explicitly selects Hindi or Hinglish (since Zipformer is English-only).
pub(crate) fn resolve_target_engine_and_model(
    requested_engine: Option<&str>,
    requested_model: Option<&str>,
    requested_language: Option<&str>,
    state_engine: AsrEngineKind,
    persisted_engine: &str,
    persisted_streaming_model: &str,
    persisted_whisper_model: &str,
    streaming_loaded_model: Option<&str>,
    whisper_loaded_model: Option<&str>,
) -> (AsrEngineKind, String, String) {
    let language = requested_language
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "en".to_string());

    let mut target_engine = requested_engine
        .and_then(parse_engine_kind)
        .or_else(|| {
            if streaming_loaded_model.is_some()
                && state_engine == AsrEngineKind::SherpaOnnxStreaming
            {
                Some(AsrEngineKind::SherpaOnnxStreaming)
            } else if whisper_loaded_model.is_some() && state_engine == AsrEngineKind::Whisper {
                Some(AsrEngineKind::Whisper)
            } else {
                parse_engine_kind(persisted_engine)
            }
        })
        .unwrap_or(state_engine);

    // Hinglish stays on Whisper (out of scope for Phase 2).
    // For Hindi (`hi`/`hindi`), use streaming ONLY when the caller targets
    // `indic-lekhan-hi` explicitly or via the persisted streaming model selection
    // (never route Hindi into an English-only Zipformer, and never let a stale
    // loaded English model override a newly selected `indic-lekhan-hi`).
    let wants_hindi_streaming = matches!(language.as_str(), "hi" | "hindi")
        && (requested_model.map(str::trim).is_some_and(|m| {
            m == crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID
        }) || (requested_model.is_none()
            && persisted_streaming_model.trim()
                == crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID)
            || (requested_model.is_none()
                && streaming_loaded_model
                    == Some(crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID)));

    if target_engine == AsrEngineKind::SherpaOnnxStreaming {
        if language == "hinglish"
            || (matches!(language.as_str(), "hi" | "hindi") && !wants_hindi_streaming)
        {
            target_engine = AsrEngineKind::Whisper;
        }
    }

    let model_id = match target_engine {
        AsrEngineKind::SherpaOnnxStreaming => {
            if matches!(language.as_str(), "hi" | "hindi") {
                crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID.to_string()
            } else {
                requested_model
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty()
                            && !matches!(
                                *s,
                                "base" | "small" | "medium" | HINGLISH_SWIFT_MODEL_NAME
                            )
                            && *s != crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID
                    })
                    .map(str::to_string)
                    .or_else(|| {
                        streaming_loaded_model
                            .filter(|m| {
                                *m != crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID
                            })
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| {
                        if persisted_streaming_model.trim().is_empty()
                            || persisted_streaming_model
                                == crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID
                        {
                            DEFAULT_STREAMING_MODEL_ID.to_string()
                        } else {
                            persisted_streaming_model.to_string()
                        }
                    })
            }
        }
        AsrEngineKind::Whisper => {
            if language == "hinglish" {
                requested_model
                    .map(str::trim)
                    .filter(|s| {
                        matches!(*s, "base" | "small" | "medium" | HINGLISH_SWIFT_MODEL_NAME)
                    })
                    .map(str::to_string)
                    .unwrap_or_else(|| HINGLISH_SWIFT_MODEL_NAME.to_string())
            } else {
                requested_model
                    .map(str::trim)
                    .filter(|s| {
                        matches!(*s, "base" | "small" | "medium" | HINGLISH_SWIFT_MODEL_NAME)
                    })
                    .map(str::to_string)
                    .or_else(|| whisper_loaded_model.map(str::to_string))
                    .unwrap_or_else(|| {
                        if matches!(
                            persisted_whisper_model,
                            "base" | "small" | "medium" | HINGLISH_SWIFT_MODEL_NAME
                        ) {
                            persisted_whisper_model.to_string()
                        } else {
                            "base".to_string()
                        }
                    })
            }
        }
    };

    let resolved_lang = match target_engine {
        AsrEngineKind::SherpaOnnxStreaming => {
            if model_id == crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID {
                "hi".to_string()
            } else {
                "en".to_string()
            }
        }
        AsrEngineKind::Whisper => language,
    };

    (target_engine, model_id, resolved_lang)
}

/// Pure, hardware-free coordinator used to unit-test the exact centralized
/// start lifecycle across Assistant Panel and Settings.
#[cfg(test)]
pub(crate) fn run_session_start_lifecycle<FE, FM, FS, FP>(
    already_running: bool,
    start_audio: bool,
    mut ensure_engine: FE,
    mut start_mic: FM,
    mut start_system: FS,
    mut start_pipeline: FP,
) -> Result<(bool, bool, Vec<String>), String>
where
    FE: FnMut() -> Result<(), String>,
    FM: FnMut() -> Result<(), String>,
    FS: FnMut() -> Result<(), String>,
    FP: FnMut() -> Result<(), String>,
{
    let mut warnings = Vec::new();
    if already_running {
        return Ok((true, true, warnings));
    }

    ensure_engine()?;

    let mut mic_ok = false;
    let mut sys_ok = false;
    if start_audio {
        match start_mic() {
            Ok(()) => mic_ok = true,
            Err(e) => warnings.push(format!("Microphone: {}", e)),
        }
        match start_system() {
            Ok(()) => sys_ok = true,
            Err(e) => warnings.push(format!("System audio: {}", e)),
        }
        if !mic_ok && !sys_ok {
            return Err(warnings.join(" | "));
        }
    }

    start_pipeline()?;
    Ok((mic_ok, sys_ok, warnings))
}

/// Resolves the `streaming_model` to persist immediately when the user changes
/// transcription language while `SherpaOnnxStreaming` is active.
/// - `"hi"` / `"hindi"` -> `indic-lekhan-hi`
/// - `"en"` / `"english"` -> preserves an existing non-Hindi English model ID
///   (e.g., `zipformer-indian-en`, `zipformer-en-20M`), falling back to
///   `DEFAULT_STREAMING_MODEL_ID` only when empty or `indic-lekhan-hi`.
/// - Other engines (e.g., `Whisper`) or non-EN/HI languages (`"hinglish"`,
///   `"auto"`, `None`) -> `None` (leaves `streaming_model` untouched).
pub(crate) fn streaming_model_for_language_change(
    active_engine: AsrEngineKind,
    language: Option<&str>,
    current_streaming_model: &str,
) -> Option<String> {
    if active_engine != AsrEngineKind::SherpaOnnxStreaming {
        return None;
    }
    match normalize_language(language) {
        Some("hi") => {
            Some(crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID.to_string())
        }
        Some("en") => {
            let trimmed = current_streaming_model.trim();
            if trimmed.is_empty()
                || trimmed == crate::transcription::streaming_models::HINDI_STREAMING_MODEL_ID
            {
                Some(DEFAULT_STREAMING_MODEL_ID.to_string())
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => None,
    }
}

/// Immediately synchronizes persisted `streaming_model` when switching between
/// English and Hindi while Sherpa-ONNX streaming is active and idle, closing
/// the 300ms frontend settings-save debounce window for Floating Widget / Tray.
pub(crate) fn sync_streaming_model_on_language_change(
    state: &AppState,
    storage: &crate::storage::StorageState,
    language: Option<&str>,
) {
    if state.pipeline_phase() != PipelinePhase::Idle {
        return;
    }
    let active_engine = state
        .active_engine
        .lock()
        .map(|g| *g)
        .unwrap_or(AsrEngineKind::Whisper);
    if active_engine != AsrEngineKind::SherpaOnnxStreaming {
        return;
    }
    let current_streaming_model = storage
        .stores()
        .ok()
        .and_then(|s| s.settings.load().ok())
        .map(|r| r.settings.streaming_model)
        .unwrap_or_default();
    let Some(next_model) =
        streaming_model_for_language_change(active_engine, language, &current_streaming_model)
    else {
        return;
    };
    if next_model != current_streaming_model.trim() {
        persist_asr_setting(storage, None, Some(&next_model), None);
    }
}

fn persist_asr_setting(
    storage: &crate::storage::StorageState,
    engine: Option<AsrEngineKind>,
    streaming_model: Option<&str>,
    whisper_model: Option<&str>,
) {
    if let Ok(stores) = storage.stores() {
        if let Ok(res) = stores.settings.load() {
            let mut settings = res.settings;
            if let Some(eng) = engine {
                settings.asr_engine = eng.as_str().to_string();
            }
            if let Some(id) = streaming_model.filter(|s| !s.trim().is_empty()) {
                settings.streaming_model = id.trim().to_string();
            }
            if let Some(m) = whisper_model
                .filter(|s| matches!(*s, "base" | "small" | "medium" | HINGLISH_SWIFT_MODEL_NAME))
            {
                settings.whisper_model = m.to_string();
            }
            let _ = stores.settings.save(settings);
        }
    }
}

fn configured_device(storage: &crate::storage::StorageState, is_mic: bool) -> Option<String> {
    storage
        .stores()
        .ok()
        .and_then(|s| s.settings.load().ok())
        .and_then(|res| {
            let raw = if is_mic {
                res.settings.selected_mic
            } else {
                res.settings.selected_system_device
            };
            let trimmed = raw?.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        })
}

fn emit_transcription_state(app: &tauri::AppHandle, state: &str, engine: &str, model_id: &str) {
    let _ = app.emit(
        "transcription-status",
        json!({
            "state": state,
            "active_engine": engine,
            "model_id": model_id,
        }),
    );
}

/// Ensures the resolved ASR engine and model are initialized and genuinely ready.
/// Reuses an already-loaded engine/model with zero reload. Never silently
/// downloads missing models.
pub async fn ensure_selected_engine_ready(
    app: &tauri::AppHandle,
    tx_state: &AppState,
    storage: &crate::storage::StorageState,
    requested_engine: Option<&str>,
    requested_model: Option<&str>,
    requested_language: Option<&str>,
) -> Result<(AsrEngineKind, String, String), String> {
    let persisted = storage
        .stores()
        .ok()
        .and_then(|s| s.settings.load().ok())
        .map(|r| r.settings)
        .unwrap_or_default();

    let state_engine = tx_state
        .active_engine
        .lock()
        .map(|g| *g)
        .unwrap_or(AsrEngineKind::Whisper);
    let streaming_loaded = tx_state
        .loaded_streaming_model_id
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let whisper_loaded = tx_state
        .loaded_model_name
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let state_lang = tx_state.active_language.lock().ok().and_then(|g| g.clone());

    let effective_req_lang = infer_effective_request_language(
        requested_engine,
        requested_model,
        requested_language,
        state_engine,
        &persisted.asr_engine,
        &persisted.streaming_model,
        &persisted.language,
        streaming_loaded.as_deref(),
        whisper_loaded.as_deref(),
        state_lang.as_deref(),
    );

    let (target_engine, model_id, resolved_lang) = resolve_target_engine_and_model(
        requested_engine,
        requested_model,
        effective_req_lang.as_deref(),
        state_engine,
        &persisted.asr_engine,
        &persisted.streaming_model,
        &persisted.whisper_model,
        streaming_loaded.as_deref(),
        whisper_loaded.as_deref(),
    );

    if tx_state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        let dir = default_models_dir(app)?;
        tx_state.ensure_model_manager(dir)?;
    }

    match target_engine {
        AsrEngineKind::SherpaOnnxStreaming => {
            let already_ready = tx_state.is_streaming_model_ready(&model_id);
            if already_ready {
                if let Ok(mut active) = tx_state.active_engine.lock() {
                    *active = AsrEngineKind::SherpaOnnxStreaming;
                }
                tx_state
                    .set_active_language(Some(streaming_language_for_model(&model_id).to_string()));
                return Ok((target_engine, model_id, resolved_lang));
            }

            emit_transcription_state(app, "initializing", target_engine.as_str(), &model_id);
            init_streaming_asr_for_app(app, tx_state, Some(model_id.clone())).await?;
            persist_asr_setting(storage, Some(target_engine), Some(&model_id), None);
        }
        AsrEngineKind::Whisper => {
            check_whisper_model_not_migrating(storage, &model_id)?;
            let already_ready = tx_state.engine.lock().map(|g| g.is_some()).unwrap_or(false)
                && whisper_loaded.as_deref() == Some(model_id.as_str());
            if already_ready {
                if let Ok(mut active) = tx_state.active_engine.lock() {
                    *active = AsrEngineKind::Whisper;
                }
                return Ok((target_engine, model_id, resolved_lang));
            }

            // Never silently switch to another Whisper model if the requested Hinglish model is missing.
            let model_path = tx_state.resolve_model_path(&model_id)?;
            emit_transcription_state(app, "initializing", target_engine.as_str(), &model_id);
            let _init_guard = InitGuard::try_acquire(&tx_state.engine_initializing)?;
            let model_path_str = model_path.to_string_lossy().to_string();
            let engine = tauri::async_runtime::spawn_blocking(move || {
                TranscriptionEngine::new(&model_path_str)
            })
            .await
            .map_err(|e| format!("Whisper initialization task failed: {}", e))??;
            let _ = tx_state.try_clear_streaming_engine();
            tx_state.try_store_engine_named(&model_id, engine)?;
            if let Ok(mut active) = tx_state.active_engine.lock() {
                *active = AsrEngineKind::Whisper;
            }
            persist_asr_setting(storage, Some(target_engine), None, Some(&model_id));
        }
    }

    Ok((target_engine, model_id, resolved_lang))
}

pub(crate) fn check_whisper_model_not_migrating(
    storage: &crate::storage::StorageState,
    model_id: &str,
) -> Result<(), String> {
    if storage.migration().is_model_migrating(model_id) {
        return Err(format!(
            "Whisper model '{}' is currently migrating from Nexora; please wait until copying completes.",
            model_id
        ));
    }
    Ok(())
}

/// Centralized session start workflow used by Assistant Panel, Floating Widget,
/// Sidebar, and Settings Start Transcription.
/// Guarantees:
/// - Idempotent when already running (no duplicate workers).
/// - Serialized against concurrent clicks via `session_starting`.
/// - Auto-initializes the selected ASR engine before claiming Ready/Running.
/// - Starts mic and system audio independently (failure of one never blocks the other).
/// - Never reports transcription started if engine init or worker launch fails.
pub async fn start_complete_transcription_session(
    app: &tauri::AppHandle,
    tx_state: &AppState,
    win_state: &crate::windows::WindowsState,
    storage: &crate::storage::StorageState,
    options: StartSessionOptions,
) -> Result<crate::windows::OverlaySessionState, String> {
    let _start_guard = InitGuard::try_acquire(&tx_state.session_starting)?;

    if tx_state.pipeline_phase() == PipelinePhase::Running {
        let status = AudioManager::get_status();
        if options.start_audio && !status.mic_active && !status.system_audio_active {
            let mic_dev = configured_device(storage, true);
            let _ = AudioManager::start_microphone(mic_dev);
            let sys_dev = configured_device(storage, false);
            let _ = AudioManager::start_system_audio(sys_dev);
        }
        win_state.set_session_active(true);
        let snap = win_state.overlay_session_state(app);
        let _ = app.emit("overlay-session-state", &snap);
        return Ok(snap);
    }

    let (engine_kind, model_id, resolved_lang) = match ensure_selected_engine_ready(
        app,
        tx_state,
        storage,
        options.engine.as_deref(),
        options.model_id.as_deref(),
        options.language.as_deref(),
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            emit_transcription_state(
                app,
                "error",
                options.engine.as_deref().unwrap_or("unknown"),
                options.model_id.as_deref().unwrap_or(""),
            );
            let _ = app.emit(
                "transcription-error",
                json!({ "source": "engine", "error": err }),
            );
            return Err(err);
        }
    };

    if options.start_audio {
        let status = AudioManager::get_status();
        let mut source_errors = Vec::new();
        let mut any_active = status.mic_active || status.system_audio_active;

        if !status.mic_active {
            let mic_dev = configured_device(storage, true);
            match AudioManager::start_microphone(mic_dev.clone()) {
                Ok(_) => any_active = true,
                Err(err) if mic_dev.is_some() && err.contains("not found") => {
                    match AudioManager::start_microphone(None) {
                        Ok(_) => any_active = true,
                        Err(e2) => source_errors.push(format!("Microphone: {}", e2)),
                    }
                }
                Err(err) => source_errors.push(format!("Microphone: {}", err)),
            }
        }

        if !status.system_audio_active {
            let sys_dev = configured_device(storage, false);
            match AudioManager::start_system_audio(sys_dev.clone()) {
                Ok(_) => any_active = true,
                Err(err) if sys_dev.is_some() && err.contains("not found") => {
                    match AudioManager::start_system_audio(None) {
                        Ok(_) => any_active = true,
                        Err(e2) => source_errors.push(format!("System audio: {}", e2)),
                    }
                }
                Err(err) => source_errors.push(format!("System audio: {}", err)),
            }
        }

        if !any_active {
            let combined = if source_errors.is_empty() {
                "No audio input source could be started.".to_string()
            } else {
                source_errors.join(" | ")
            };
            win_state.set_session_active(false);
            emit_transcription_state(app, "error", engine_kind.as_str(), &model_id);
            let _ = app.emit(
                "transcription-error",
                json!({ "source": "audio", "error": combined }),
            );
            let _ = app.emit(
                "overlay-session-state",
                win_state.overlay_session_state(app),
            );
            return Err(combined);
        }

        if !source_errors.is_empty() {
            // One source failed while the other succeeded: report warning without halting session.
            let _ = app.emit(
                "transcription-error",
                json!({ "source": "audio", "error": source_errors.join(" | ") }),
            );
        }
    } else {
        let status = AudioManager::get_status();
        if !status.mic_active && !status.system_audio_active {
            let err =
                "Enable Microphone or System Audio before starting transcription.".to_string();
            emit_transcription_state(app, "error", engine_kind.as_str(), &model_id);
            return Err(err);
        }
    }

    if let Err(err) = start_pipeline_for_app(app, tx_state, Some(resolved_lang)) {
        emit_transcription_state(app, "error", engine_kind.as_str(), &model_id);
        let _ = app.emit(
            "transcription-error",
            json!({ "source": "pipeline", "error": err }),
        );
        return Err(err);
    }

    win_state.set_session_active(true);
    let snap = win_state.overlay_session_state(app);
    let _ = app.emit("overlay-session-state", &snap);
    Ok(snap)
}

/// Centralized session stop workflow shared by Assistant Panel, Floating Widget,
/// Sidebar, and Settings. Flushes trailing speech safely before closing workers.
pub async fn stop_complete_transcription_session(
    app: &tauri::AppHandle,
    tx_state: &AppState,
    win_state: &crate::windows::WindowsState,
    stop_audio: bool,
) -> Result<crate::windows::OverlaySessionState, String> {
    if tx_state.pipeline_phase() != PipelinePhase::Idle {
        let _ = app.emit(
            "transcription-status",
            json!({
                "state": "finalizing",
                "segments_total": tx_state.whisper_segments_emitted.load(Ordering::Relaxed),
            }),
        );
        let app_clone = app.clone();
        let stop_res = tauri::async_runtime::spawn_blocking(move || {
            let s = app_clone.state::<AppState>();
            s.stop_pipeline_workers()
        })
        .await
        .map_err(|e| format!("Pipeline shutdown task failed: {}", e))?;
        if let Err(err) = stop_res {
            tracing::warn!(error = %err, "Pipeline shutdown reported error");
        }
        let segments_total = tx_state.whisper_segments_emitted.load(Ordering::Relaxed);
        let _ = app.emit(
            "transcription-status",
            json!({ "state": "stopped", "segments_total": segments_total }),
        );
        let _ = app.emit(
            "transcription-finalized",
            json!({ "segments_total": segments_total, "ok": true }),
        );
    }

    if stop_audio {
        AudioManager::stop_all()?;
        AudioManager::clear_all_pcm_sinks();
        win_state.set_session_active(false);
    } else {
        let st = AudioManager::get_status();
        win_state.set_session_active(st.mic_active || st.system_audio_active);
    }

    let snap = win_state.overlay_session_state(app);
    let _ = app.emit("overlay-session-state", &snap);
    Ok(snap)
}

#[tauri::command]
pub async fn start_complete_session_command(
    app: tauri::AppHandle,
    tx_state: State<'_, AppState>,
    win_state: State<'_, crate::windows::WindowsState>,
    storage: State<'_, crate::storage::StorageState>,
    options: Option<StartSessionOptions>,
) -> Result<crate::windows::OverlaySessionState, String> {
    start_complete_transcription_session(
        &app,
        &tx_state,
        &win_state,
        &storage,
        options.unwrap_or_default(),
    )
    .await
}

#[tauri::command]
pub async fn stop_complete_session_command(
    app: tauri::AppHandle,
    tx_state: State<'_, AppState>,
    win_state: State<'_, crate::windows::WindowsState>,
    stop_audio: Option<bool>,
) -> Result<crate::windows::OverlaySessionState, String> {
    stop_complete_transcription_session(&app, &tx_state, &win_state, stop_audio.unwrap_or(false))
        .await
}

pub async fn init_streaming_asr_for_app(
    app: &tauri::AppHandle,
    state: &AppState,
    model_id: Option<String>,
) -> Result<(), String> {
    let id = model_id.unwrap_or_else(|| DEFAULT_STREAMING_MODEL_ID.to_string());
    if app
        .state::<crate::storage::StorageState>()
        .migration()
        .is_model_migrating(&id)
    {
        return Err(format!(
            "Streaming model '{}' is currently migrating from Nexora; please wait until copying completes.",
            id
        ));
    }
    let emit_stage = {
        let app_clone = app.clone();
        let id_clone = id.clone();
        move |stage: &str, error: Option<&str>| {
            tracing::info!(
                model_id = %id_clone,
                stage,
                error = error.unwrap_or(""),
                "Streaming ASR initialization stage"
            );
            eprintln!(
                "[streaming-init] model={} stage={}{}",
                id_clone,
                stage,
                error.map(|e| format!(" error={}", e)).unwrap_or_default()
            );
            let _ = app_clone.emit(
                "streaming-init-status",
                json!({
                    "model_id": id_clone,
                    "stage": stage,
                    "error": error,
                }),
            );
        }
    };

    if state.pipeline_phase() != PipelinePhase::Idle {
        let err =
            "Cannot initialize streaming ASR engine while transcription pipeline is running or stopping"
                .to_string();
        emit_stage("failed", Some(&err));
        return Err(err);
    }

    {
        let already_loaded = state
            .streaming_engine
            .lock()
            .map_err(|e| e.to_string())?
            .is_some();
        let loaded_id = state
            .loaded_streaming_model_id
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if already_loaded && loaded_id.as_deref() == Some(id.as_str()) {
            let lang = streaming_language_for_model(&id).to_string();
            if let Ok(mut active) = state.active_engine.lock() {
                *active = AsrEngineKind::SherpaOnnxStreaming;
            }
            state.set_active_language(Some(lang.clone()));
            emit_stage("ready", None);
            if state.pipeline_phase() == PipelinePhase::Idle {
                let _ = app.emit(
                    "transcription-status",
                    json!({
                        "state": "ready",
                        "active_engine": AsrEngineKind::SherpaOnnxStreaming.as_str(),
                        "model_id": id,
                        "active_language": lang,
                    }),
                );
            }
            return Ok(());
        }
    }

    emit_stage("requested", None);

    if state
        .model_manager
        .lock()
        .map_err(|e| e.to_string())?
        .is_none()
    {
        let dir = default_models_dir(&app).map_err(|e| {
            emit_stage("failed", Some(&e));
            e
        })?;
        state.ensure_model_manager(dir).map_err(|e| {
            emit_stage("failed", Some(&e));
            e
        })?;
    }

    let models_dir = state.models_dir().map_err(|e| {
        emit_stage("failed", Some(&e));
        e
    })?;
    let resolved = StreamingModelManager::new(models_dir)
        .resolve_model_paths(&id)
        .map_err(|e| {
            emit_stage("failed", Some(&e));
            e
        })?;
    emit_stage("model_path_resolved", None);

    let cfg = AsrConfig::for_sherpa(
        &resolved.spec.id,
        &resolved.model_dir.display().to_string(),
        resolved.spec.chunk_ms,
    );

    let _reset_guard = match InitGuard::try_acquire(&state.streaming_initializing) {
        Ok(g) => g,
        Err(err) => {
            emit_stage("failed", Some(&err));
            return Err(err);
        }
    };

    emit_stage("model_files_validated", None);
    let timeout = Duration::from_secs(STREAMING_INIT_TIMEOUT_SECS);
    let id_for_thread = id.clone();
    let app_for_thread = app.clone();
    let init_res = tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawn_err = std::thread::Builder::new()
            .name("sherpa-init".to_string())
            .spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = app_for_thread.emit(
                        "streaming-init-status",
                        json!({ "model_id": id_for_thread, "stage": "recognizer_starting", "error": null }),
                    );
                    SherpaOnnxEngine::from_resolved_paths(&resolved, cfg).map_err(|e| e.to_string())
                }))
                .unwrap_or_else(|_| {
                    Err("Streaming ASR initialization panicked inside native loader.".to_string())
                });
                let _ = tx.send(res);
            });
        if let Err(e) = spawn_err {
            return Err(format!(
                "Failed to spawn streaming ASR initialization thread: {}",
                e
            ));
        }
        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!(
                "Streaming ASR initialization timed out after {}s. Check model files, available RAM, and runtime DLLs.",
                timeout.as_secs()
            )),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err("Streaming ASR initialization thread exited unexpectedly.".to_string())
            }
        }
    })
    .await
    .map_err(|e| {
        let err = format!("Streaming ASR init task failed: {}", e);
        emit_stage("failed", Some(&err));
        err
    })?;

    let engine = match init_res {
        Ok(e) => Arc::new(e) as Arc<dyn StreamingAsrEngine>,
        Err(err) => {
            emit_stage("failed", Some(&err));
            return Err(err);
        }
    };

    emit_stage("recognizer_ready", None);
    let mic_probe = engine.create_stream("init-mic-probe").map_err(|e| {
        let err = format!("Streaming microphone stream probe failed: {}", e);
        emit_stage("failed", Some(&err));
        err
    })?;
    drop(mic_probe);
    let sys_probe = engine.create_stream("init-sys-probe").map_err(|e| {
        let err = format!("Streaming system-audio stream probe failed: {}", e);
        emit_stage("failed", Some(&err));
        err
    })?;
    drop(sys_probe);
    emit_stage("stream_verified", None);

    // Mutual exclusion: release Whisper weights only AFTER streaming engine is verified ready.
    let _ = state.try_clear_engine();
    if let Err(err) = state.try_store_streaming_engine(&id, engine) {
        emit_stage("failed", Some(&err));
        return Err(err);
    }
    emit_stage("ready", None);
    if state.pipeline_phase() == PipelinePhase::Idle {
        let _ = app.emit(
            "transcription-status",
            json!({
                "state": "ready",
                "active_engine": AsrEngineKind::SherpaOnnxStreaming.as_str(),
                "model_id": id,
                "active_language": streaming_language_for_model(&id),
            }),
        );
    }
    Ok(())
}

#[tauri::command]
pub async fn init_streaming_asr_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    storage: State<'_, crate::storage::StorageState>,
    model_id: Option<String>,
) -> Result<(), String> {
    let resolved_id = model_id
        .clone()
        .unwrap_or_else(|| DEFAULT_STREAMING_MODEL_ID.to_string());
    init_streaming_asr_for_app(&app, &state, Some(resolved_id.clone())).await?;
    persist_asr_setting(
        &storage,
        Some(AsrEngineKind::SherpaOnnxStreaming),
        Some(&resolved_id),
        None,
    );
    Ok(())
}

#[tauri::command]
pub fn unload_streaming_asr_command(state: State<'_, AppState>) -> Result<(), String> {
    state.try_clear_streaming_engine()
}

#[tauri::command]
pub fn set_asr_engine_command(
    state: State<'_, AppState>,
    storage: State<'_, crate::storage::StorageState>,
    engine: String,
) -> Result<String, String> {
    if state.pipeline_phase() != PipelinePhase::Idle {
        return Err("Stop transcription before switching ASR engines.".to_string());
    }
    let next = parse_engine_kind(&engine).ok_or_else(|| {
        format!(
            "Unsupported ASR engine '{}'. Use 'sherpa_onnx_streaming' or 'whisper'.",
            engine
        )
    })?;
    *state.active_engine.lock().map_err(|e| e.to_string())? = next;
    let loaded_streaming = state
        .loaded_streaming_model_id
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let persisted_streaming = storage
        .stores()
        .ok()
        .and_then(|s| s.settings.load().ok())
        .map(|r| r.settings.streaming_model)
        .unwrap_or_default();
    if let Some(lang) =
        resolve_language_for_engine_switch(next, loaded_streaming.as_deref(), &persisted_streaming)
    {
        state.set_active_language(Some(lang.to_string()));
    }
    persist_asr_setting(&storage, Some(next), None, None);
    Ok(next.as_str().to_string())
}
