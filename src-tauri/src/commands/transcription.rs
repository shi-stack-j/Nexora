use crate::audio::manager::AudioManager;
use crate::audio::manager::get_audio_manager;
use crate::audio::{PcmBufferStats, SourceCaptureDiagnostics};
use crate::transcription::TranscriptStore;
use crate::transcription::VadConfig;
use crate::transcription::VadScheduler;
use crate::transcription::engine::{
    DecodingConfig, TranscriptionEngine, normalize_language, resolve_whisper_language_param,
};
use crate::transcription::model_manager::{ModelCatalogItem, ModelManager};
use crate::transcription::queue::{
    BoundedInferenceQueue, QueueFullPolicy, QueueMetrics, QueueMetricsSnapshot, QueuedChunk,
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
}

#[derive(Debug, Clone, Serialize)]
pub struct PipelineDiagnostics {
    pub running: bool,
    pub active_language: String,
    pub mic: SourceCaptureDiagnostics,
    pub system: SourceCaptureDiagnostics,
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

pub struct AppState {
    pub model_manager: Mutex<Option<ModelManager>>,
    pub engine: Mutex<Option<TranscriptionEngine>>,
    pub loaded_model_name: Mutex<Option<String>>,
    pub engine_initializing: AtomicBool,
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
    }

    pub fn next_segment_id(&self) -> String {
        format!(
            "seg-{}",
            self.segment_counter.fetch_add(1, Ordering::SeqCst)
        )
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
        PipelineDiagnostics {
            running: self.transcription_running.load(Ordering::SeqCst),
            active_language,
            mic,
            system,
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

        let engine_ready = self.engine.lock().map_err(|e| e.to_string())?.is_some();

        Ok(ModelStatus {
            initialized,
            models_dir,
            model_name: model_name.to_string(),
            model_filename: format!("ggml-{}.bin", model_name),
            model_path,
            model_exists,
            engine_ready,
            initializing: self.engine_initializing.load(Ordering::SeqCst),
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
    state.model_status(&name)
}

#[tauri::command]
pub async fn download_model_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    model_name: String,
) -> Result<String, String> {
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
    model_name: String,
) -> Result<(), String> {
    if state.pipeline_phase() != PipelinePhase::Idle {
        return Err(
            "Cannot replace Whisper engine while transcription pipeline is running or stopping"
                .to_string(),
        );
    }

    // Avoid reloading the same model from disk (saves hundreds of MB of I/O and RAM churn).
    {
        let already_loaded = state.engine.lock().map_err(|e| e.to_string())?.is_some();
        let loaded_name = state.loaded_model_name.lock().ok().and_then(|g| g.clone());
        if already_loaded && loaded_name.as_deref() == Some(model_name.as_str()) {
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

    state.try_store_engine_named(&model_name, engine)?;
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
    language: Option<String>,
) -> String {
    state.set_active_language(language);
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

#[allow(clippy::too_many_arguments)]
fn process_chunk_with_engine(
    eng: &TranscriptionEngine,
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
) -> Result<(), String> {
    let stats = PcmBufferStats::from_f32(&chunk.pcm, chunk.sample_rate, 1);
    if let Ok(mut slot) = last_whisper_input_stats.lock() {
        *slot = Some(stats.clone());
    }

    if chunk.pcm.len() < MIN_INFERENCE_SAMPLES {
        if let Ok(mut slot) = last_whisper_result.lock() {
            *slot = Some(format!(
                "Skipped short chunk ({} samples < {})",
                chunk.pcm.len(),
                MIN_INFERENCE_SAMPLES
            ));
        }
        return Ok(());
    }

    let source = chunk.source.as_str();
    let normalized_lang = normalize_language(lang);
    let is_final = chunk.is_final;
    // Two-stage decoding tradeoff:
    // - Provisional rolling hypotheses use fast Greedy (beam_size=1) for low live latency.
    // - Finalized utterances use BeamSearch(3) on full utterance audio for best coherence/accuracy.
    let mut decoding_config = if is_final {
        DecodingConfig::default()
    } else {
        DecodingConfig::fast_cpu()
    };
    decoding_config.custom_initial_prompt = custom_initial_prompt;
    let queue_wait_ms = chunk.timestamp.elapsed().as_millis() as u64;
    let window_ms = (chunk.pcm.len() as u64 * 1000) / chunk.sample_rate.max(1) as u64;
    let inference_start = Instant::now();
    let report = match eng.transcribe_with_config(&chunk.pcm, lang, &decoding_config) {
        Ok(r) => {
            inference_success.fetch_add(1, Ordering::Relaxed);
            r
        }
        Err(err) => {
            eprintln!("Whisper inference error ({}): {}", source, err);
            if let Ok(mut slot) = last_error.lock() {
                *slot = Some(err.clone());
            }
            if let Ok(mut slot) = last_whisper_result.lock() {
                *slot = Some(format!("ERROR ({}): {}", source, err));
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

    if let Ok(mut slot) = last_whisper_result.lock() {
        *slot = Some(if report.non_empty_segment_count == 0 {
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
        });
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

    let (abs_start_ms, abs_end_ms) = compute_abs_segment_ms(
        chunk.start_time,
        if min_start_cs == i64::MAX {
            0
        } else {
            min_start_cs
        },
        max_end_cs,
    );

    let seg_id = if chunk.utterance_id > 0 {
        format!("utt-{}-{}", source, chunk.utterance_id)
    } else {
        format!("seg-{}", segment_counter.fetch_add(1, Ordering::SeqCst))
    };

    let existing_segments = store.get_segments(source);
    let cleaned =
        match existing_segments.iter().rev().find(|existing| {
            existing.source == source && existing.is_final && existing.id != seg_id
        }) {
            Some(prev) if abs_start_ms <= prev.end_timestamp.saturating_add(700) => {
                if prev.text.trim().eq_ignore_ascii_case(collapsed.trim()) {
                    return Ok(());
                }
                strip_overlap_prefix(&prev.text, &collapsed)
            }
            _ => collapsed,
        };
    if cleaned.is_empty() {
        return Ok(());
    }

    let lang_label = normalized_lang.unwrap_or("auto");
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
    }

    // Emit `raw_text` alongside cleaned text for comparison without logging transcript contents.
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
) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            let scheduler = VadScheduler::new(VadConfig::default());
            scheduler.start();
            let mut prev_speech = 0u64;
            let mut prev_silence = 0u64;

            while running.load(Ordering::SeqCst) {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(frame) => {
                        let in_stats =
                            PcmBufferStats::from_f32(&frame.samples, frame.sample_rate, 1);
                        if let Ok(mut slot) = last_vad_input_stats.try_lock() {
                            *slot = Some(in_stats);
                        }
                        if let Some(chunk) =
                            scheduler.ingest_audio(source, frame.samples, frame.sample_rate)
                        {
                            let out_stats =
                                PcmBufferStats::from_f32(&chunk.pcm, chunk.sample_rate, 1);
                            if let Ok(mut slot) = last_vad_output_stats.lock() {
                                *slot = Some(out_stats);
                            }
                            if chunk.pcm.len() >= MIN_INFERENCE_SAMPLES {
                                vad_counter.fetch_add(1, Ordering::Relaxed);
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
                                producer.try_send_utterance(
                                    source.to_string(),
                                    chunk.pcm,
                                    chunk.start_time,
                                    16000,
                                    chunk.utterance_id,
                                    chunk.is_final,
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
                    *slot = Some(out_stats);
                }
                if chunk.pcm.len() >= MIN_INFERENCE_SAMPLES {
                    vad_counter.fetch_add(1, Ordering::Relaxed);
                    let duration_ms = (chunk.pcm.len() as u64 * 1000) / 16000;
                    tracing::info!(
                        source = %source,
                        utterance_id = chunk.utterance_id,
                        is_final = true,
                        samples = chunk.pcm.len(),
                        duration_ms,
                        "Flushing trailing speech window on stop"
                    );
                    producer.try_send_utterance(
                        source.to_string(),
                        chunk.pcm,
                        chunk.start_time,
                        16000,
                        chunk.utterance_id,
                        true,
                    );
                }
            }
        })
        .map_err(|e| format!("Failed to spawn {} ingestion thread: {}", source, e))
}

/// Starts the live incremental transcription pipeline against the already
/// loaded Whisper engine and existing `AudioManager` singleton.
/// Reused by both the dashboard command and the Floating Widget session toggle.
pub fn start_pipeline_for_app(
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
    let app_clone = app.clone();
    let seg_counter = Arc::clone(&state.segment_counter);
    let chunks_received = Arc::clone(&state.whisper_chunks_received);
    let inference_success = Arc::clone(&state.whisper_inference_success);
    let segments_emitted = Arc::clone(&state.whisper_segments_emitted);
    let last_whisper_input_stats = Arc::clone(&state.last_whisper_input_stats);
    let last_whisper_result = Arc::clone(&state.last_whisper_result);
    let last_error = Arc::clone(&state.last_inference_error);
    let metrics_ref = Arc::clone(&state.queue_metrics);
    state.set_active_language(language);
    let active_language = Arc::clone(&state.active_language);
    let custom_prompt = Arc::clone(&state.custom_initial_prompt);

    let whisper_handle = match std::thread::Builder::new()
        .name("whisper-worker".to_string())
        .spawn(move || {
            while running_whisper.load(Ordering::SeqCst) || consumer.len() > 0 {
                let chunk = match consumer.recv_timeout(Duration::from_millis(100)) {
                    Some(c) => c,
                    None => continue,
                };

                let current_lang = active_language.lock().ok().and_then(|g| g.clone());
                let current_prompt = custom_prompt.lock().ok().and_then(|g| g.clone());

                chunks_received.fetch_add(1, Ordering::Relaxed);
                let chunk_ms = (chunk.pcm.len() as u64 * 1000) / chunk.sample_rate.max(1) as u64;
                let inference_start = Instant::now();
                let res = process_chunk_with_engine(
                    &eng,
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
            "active_language": state.active_language.lock().ok().and_then(|g| g.clone()).unwrap_or_else(|| "auto".to_string()),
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
