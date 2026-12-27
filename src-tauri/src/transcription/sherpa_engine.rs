// Real streaming Zipformer ASR backend powered by the official `sherpa-onnx`
// Rust crate (`k2-fsa/sherpa-onnx`, Apache-2.0).
//
// Thread-safety & memory notes:
// - One `OnlineRecognizer` holds the loaded ONNX Runtime session and is shared
//   safely via `Arc<OnlineRecognizer>` across independent per-source streams.
// - Each `SherpaAsrStream` owns its own `OnlineStream` so microphone and system
//   audio maintain completely isolated decoder states and never corrupt each other.
// - Decoding runs through CPU execution provider with bounded threads
//   (`AsrConfig::optimal_streaming_threads()`) to preserve UI and audio headroom.
// - On Windows 11, `C:\Windows\System32\onnxruntime.dll` (inbox v1.17.1) lacks
//   API version 28 required by sherpa-onnx v2.0.4. `check_windows_runtime_dlls()`
//   verifies the loaded module path before calling into C++ so a conflicting DLL
//   returns an actionable `AsrError` instead of crashing with `0xC0000005`.

use crate::transcription::streaming_asr::{
    AsrConfig, AsrEngineKind, AsrError, AsrStream, RawStreamHypothesis, StreamingAsrEngine,
    strip_control_tokens,
};
use crate::transcription::streaming_models::ResolvedStreamingModelPaths;
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig, OnlineStream};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct RuntimeDllReport {
    pub sherpa_dll_path: Option<String>,
    pub ort_dll_path: Option<String>,
}

/// Validates that all required streaming model files exist, are non-empty, and
/// that `tokens.txt` contains valid UTF-8 token entries before invoking C++.
pub fn validate_streaming_model_files(paths: &ResolvedStreamingModelPaths) -> Result<(), AsrError> {
    for (label, path) in [
        ("encoder", &paths.encoder),
        ("decoder", &paths.decoder),
        ("joiner", &paths.joiner),
        ("tokens", &paths.tokens),
    ] {
        if !path.is_file() {
            return Err(AsrError::ModelNotFound(format!(
                "Missing {} file at '{}'",
                label,
                path.display()
            )));
        }
        let len = fs::metadata(path)
            .map_err(|e| {
                AsrError::ModelInitFailed(format!(
                    "Cannot inspect {} file '{}': {}",
                    label,
                    path.display(),
                    e
                ))
            })?
            .len();
        if len == 0 {
            return Err(AsrError::ModelInitFailed(format!(
                "{} file '{}' is empty (0 bytes). Re-download model '{}'.",
                label,
                path.display(),
                paths.spec.id
            )));
        }
    }

    validate_tokens_file(&paths.tokens)?;
    Ok(())
}

pub fn validate_tokens_file(path: &Path) -> Result<usize, AsrError> {
    let raw = fs::read_to_string(path).map_err(|e| {
        AsrError::ModelInitFailed(format!(
            "Failed to read tokens file '{}' as UTF-8: {}",
            path.display(),
            e
        ))
    })?;
    let count = raw.lines().filter(|l| !l.trim().is_empty()).count();
    if count == 0 {
        return Err(AsrError::ModelInitFailed(format!(
            "Tokens file '{}' contains no token definitions.",
            path.display()
        )));
    }
    Ok(count)
}

#[cfg(target_os = "windows")]
mod win_dll_check {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> *mut core::ffi::c_void;
        fn GetModuleFileNameW(
            h_module: *mut core::ffi::c_void,
            lp_filename: *mut u16,
            n_size: u32,
        ) -> u32;
    }

    pub fn loaded_module_path(name: &str) -> Option<String> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let len = unsafe { GetModuleFileNameW(handle, buf.as_mut_ptr(), buf.len() as u32) };
        if len == 0 || (len as usize) >= buf.len() {
            return None;
        }
        Some(
            OsString::from_wide(&buf[..len as usize])
                .to_string_lossy()
                .to_string(),
        )
    }
}

/// Checks whether a conflicting system `onnxruntime.dll` (e.g. Windows 11's
/// inbox `C:\Windows\System32\onnxruntime.dll` v1.17.1) was loaded instead of
/// the bundled `sherpa-onnx` ONNX Runtime v1.28.x DLL.
pub fn is_conflicting_system_ort_path(path: &str) -> bool {
    let lower = path.replace('/', "\\").to_ascii_lowercase();
    lower.contains("\\windows\\system32\\onnxruntime.dll")
        || lower.contains("\\windows\\syswow64\\onnxruntime.dll")
}

pub fn check_windows_runtime_dlls() -> Result<RuntimeDllReport, AsrError> {
    #[cfg(target_os = "windows")]
    {
        let sherpa_dll_path = win_dll_check::loaded_module_path("sherpa-onnx-c-api.dll");
        let ort_dll_path = win_dll_check::loaded_module_path("onnxruntime.dll");

        tracing::info!(
            sherpa_dll = sherpa_dll_path.as_deref().unwrap_or("<not-loaded>"),
            onnxruntime_dll = ort_dll_path.as_deref().unwrap_or("<not-loaded>"),
            "Checked loaded streaming ASR runtime DLLs"
        );

        if let Some(ref ort_path) = ort_dll_path {
            if is_conflicting_system_ort_path(ort_path) {
                return Err(AsrError::ModelInitFailed(format!(
                    "Incompatible system ONNX Runtime DLL loaded from '{}'. \
                     sherpa-onnx v2.0.4 requires its bundled onnxruntime.dll (API v28 / 1.28.x) \
                     placed beside the application executable. \
                     Refusing to invoke OnlineRecognizer to avoid an access violation (0xC0000005).",
                    ort_path
                )));
            }
        }

        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                for dll in ["sherpa-onnx-c-api.dll", "onnxruntime.dll"] {
                    let expected = exe_dir.join(dll);
                    if !expected.is_file() && ort_dll_path.is_none() {
                        return Err(AsrError::ModelInitFailed(format!(
                            "Required runtime library '{}' was not found beside executable '{}'.",
                            dll,
                            exe_dir.display()
                        )));
                    }
                }
            }
        }

        Ok(RuntimeDllReport {
            sherpa_dll_path,
            ort_dll_path,
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(RuntimeDllReport {
            sherpa_dll_path: None,
            ort_dll_path: None,
        })
    }
}

pub struct SherpaOnnxEngine {
    recognizer: Arc<OnlineRecognizer>,
    decode_lock: Arc<Mutex<()>>,
    config: AsrConfig,
}

impl SherpaOnnxEngine {
    pub fn from_resolved_paths(
        paths: &ResolvedStreamingModelPaths,
        mut config: AsrConfig,
    ) -> Result<Self, AsrError> {
        let start = Instant::now();
        tracing::info!(
            model_id = %paths.spec.id,
            model_dir = %paths.model_dir.display(),
            "Streaming ASR initialization: validating model files"
        );
        validate_streaming_model_files(paths)?;

        tracing::info!(
            model_id = %paths.spec.id,
            "Streaming ASR initialization: checking runtime DLLs"
        );
        let dll_report = check_windows_runtime_dlls()?;
        eprintln!(
            "[streaming-asr] DLL check ok: sherpa={:?} ort={:?}",
            dll_report.sherpa_dll_path, dll_report.ort_dll_path
        );

        let encoder_str = paths
            .encoder
            .to_str()
            .ok_or_else(|| AsrError::ModelInitFailed("Encoder path is not valid UTF-8".into()))?;
        let decoder_str = paths
            .decoder
            .to_str()
            .ok_or_else(|| AsrError::ModelInitFailed("Decoder path is not valid UTF-8".into()))?;
        let joiner_str = paths
            .joiner
            .to_str()
            .ok_or_else(|| AsrError::ModelInitFailed("Joiner path is not valid UTF-8".into()))?;
        let tokens_str = paths
            .tokens
            .to_str()
            .ok_or_else(|| AsrError::ModelInitFailed("Tokens path is not valid UTF-8".into()))?;

        config.engine_kind = AsrEngineKind::SherpaOnnxStreaming;
        config.model_id = paths.spec.id.clone();
        config.model_dir = paths.model_dir.display().to_string();
        config.language = if paths.spec.language.trim().is_empty() {
            "en".to_string()
        } else {
            paths.spec.language.clone()
        };
        config.strip_tokens = paths.spec.strip_tokens.clone();
        config.chunk_ms = paths.spec.chunk_ms;
        config.sample_rate = 16000;

        let mut rec_cfg = OnlineRecognizerConfig::default();
        rec_cfg.feat_config.sample_rate = 16000;
        rec_cfg.feat_config.feature_dim = 80;
        rec_cfg.model_config.transducer.encoder = Some(encoder_str.to_string());
        rec_cfg.model_config.transducer.decoder = Some(decoder_str.to_string());
        rec_cfg.model_config.transducer.joiner = Some(joiner_str.to_string());
        rec_cfg.model_config.tokens = Some(tokens_str.to_string());
        rec_cfg.model_config.num_threads = config.num_threads.max(1);
        rec_cfg.model_config.provider = Some("cpu".to_string());
        rec_cfg.model_config.model_type = Some("zipformer2".to_string());
        rec_cfg.model_config.debug = false;
        rec_cfg.decoding_method = Some("greedy_search".to_string());
        rec_cfg.enable_endpoint = config.enable_endpoint;
        rec_cfg.rule1_min_trailing_silence = config.rule1_min_trailing_silence_secs;
        rec_cfg.rule2_min_trailing_silence = config.rule2_min_trailing_silence_secs;
        rec_cfg.rule3_min_utterance_length = config.rule3_min_utterance_length_secs;

        tracing::info!(
            model_id = %paths.spec.id,
            threads = rec_cfg.model_config.num_threads,
            chunk_ms = config.chunk_ms,
            "Streaming ASR initialization: creating sherpa-onnx OnlineRecognizer"
        );
        eprintln!(
            "[streaming-asr] Creating OnlineRecognizer for '{}' (threads={}, chunk_ms={})",
            paths.spec.id, rec_cfg.model_config.num_threads, config.chunk_ms
        );

        let recognizer = OnlineRecognizer::create(&rec_cfg).ok_or_else(|| {
            AsrError::ModelInitFailed(format!(
                "sherpa-onnx failed to initialize streaming Zipformer model '{}'. Verify model integrity, runtime DLLs, and available RAM.",
                paths.spec.id
            ))
        })?;

        // Probe stream creation once before declaring the engine ready.
        let probe_stream = recognizer.create_stream();
        drop(probe_stream);

        let elapsed_ms = start.elapsed().as_millis();
        tracing::info!(
            model_id = %paths.spec.id,
            elapsed_ms,
            "Streaming ASR initialization: recognizer and stream probe succeeded"
        );
        eprintln!(
            "[streaming-asr] Engine ready for '{}' in {}ms",
            paths.spec.id, elapsed_ms
        );

        Ok(Self {
            recognizer: Arc::new(recognizer),
            decode_lock: Arc::new(Mutex::new(())),
            config,
        })
    }

    pub fn config(&self) -> &AsrConfig {
        &self.config
    }
}

impl Clone for SherpaOnnxEngine {
    fn clone(&self) -> Self {
        Self {
            recognizer: Arc::clone(&self.recognizer),
            decode_lock: Arc::clone(&self.decode_lock),
            config: self.config.clone(),
        }
    }
}

impl StreamingAsrEngine for SherpaOnnxEngine {
    fn kind(&self) -> AsrEngineKind {
        AsrEngineKind::SherpaOnnxStreaming
    }

    fn model_id(&self) -> &str {
        &self.config.model_id
    }

    fn language(&self) -> &str {
        &self.config.language
    }

    fn chunk_ms(&self) -> u32 {
        self.config.chunk_ms
    }

    fn chunk_samples(&self) -> usize {
        self.config.chunk_samples()
    }

    fn create_stream(&self, source: &str) -> Result<Box<dyn AsrStream>, AsrError> {
        let stream = self.recognizer.create_stream();
        Ok(Box::new(SherpaAsrStream {
            source: source.to_string(),
            recognizer: Arc::clone(&self.recognizer),
            decode_lock: Arc::clone(&self.decode_lock),
            strip_tokens: self.config.strip_tokens.clone(),
            stream,
        }))
    }
}

pub struct SherpaAsrStream {
    source: String,
    recognizer: Arc<OnlineRecognizer>,
    decode_lock: Arc<Mutex<()>>,
    strip_tokens: Vec<String>,
    stream: OnlineStream,
}

impl AsrStream for SherpaAsrStream {
    fn source(&self) -> &str {
        &self.source
    }

    fn accept_waveform(&mut self, sample_rate: u32, samples: &[f32]) -> Result<(), AsrError> {
        if sample_rate == 0 {
            return Err(AsrError::InvalidAudio("Sample rate must be > 0".into()));
        }
        if samples.is_empty() {
            return Ok(());
        }
        self.stream.accept_waveform(sample_rate as i32, samples);
        Ok(())
    }

    fn input_finished(&mut self) {
        self.stream.input_finished();
    }

    fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError> {
        // Serialize ONNX session decode calls across dual sources while keeping
        // each source's OnlineStream state and audio queue completely independent.
        let _guard = self
            .decode_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let mut decoded_any = false;
        while self.recognizer.is_ready(&self.stream) {
            self.recognizer.decode(&self.stream);
            decoded_any = true;
        }

        let is_endpoint = self.recognizer.is_endpoint(&self.stream);
        if !decoded_any && !is_endpoint {
            return Ok(None);
        }

        let raw_text = self
            .recognizer
            .get_result(&self.stream)
            .map(|r| r.text)
            .unwrap_or_default();
        let text = strip_control_tokens(&raw_text, &self.strip_tokens);

        Ok(Some(RawStreamHypothesis { text, is_endpoint }))
    }

    fn is_endpoint(&self) -> bool {
        let _guard = self
            .decode_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.recognizer.is_endpoint(&self.stream)
    }

    fn reset(&mut self) {
        let _guard = self
            .decode_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.recognizer.reset(&self.stream);
    }
}
