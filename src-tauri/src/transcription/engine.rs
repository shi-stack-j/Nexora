use std::sync::Arc;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// Concise Devanagari script anchor for explicit Hindi mode. Avoids topic nouns
/// so silent or noisy segments are less likely to hallucinate unrelated words.
pub const DEFAULT_HINDI_INITIAL_PROMPT: &str = "हिंदी बातचीत।";

/// Maps UI language selections into Whisper ISO-639-1 codes.
/// Returns `None` to trigger Whisper automatic language detection (including
/// for `"Hinglish"`, which Whisper does not expose as a dedicated language code).
pub fn normalize_language(language: Option<&str>) -> Option<&'static str> {
    let raw = language?.trim().to_ascii_lowercase();
    match raw.as_str() {
        "" | "auto" | "hinglish" => None,
        "en" | "english" => Some("en"),
        "hi" | "hindi" => Some("hi"),
        _ => None,
    }
}

/// Resolves the language argument passed to whisper.cpp (`"auto"` for automatic
/// detection). Never enables `detect_language = true`, because in whisper.cpp
/// `params.detect_language = true` returns early after detection with 0 segments.
pub fn resolve_whisper_language_param(language: Option<&str>) -> &'static str {
    normalize_language(language).unwrap_or("auto")
}

/// Returns the conservative default initial prompt for the selected language.
/// Hinglish defaults to `None` so mixed-language speech is neither biased toward
/// pure English nor polluted with hallucinated sample nouns.
pub fn default_initial_prompt(language: Option<&str>) -> Option<&'static str> {
    match normalize_language(language) {
        Some("hi") => Some(DEFAULT_HINDI_INITIAL_PROMPT),
        _ => None,
    }
}

/// Chooses a CPU-friendly Whisper thread count that avoids saturating
/// hyperthreaded laptop CPUs (e.g., 4 physical / 8 logical threads on
/// Intel i5-1135G7 -> 4 threads), leaving headroom for audio capture and UI.
pub fn optimal_n_threads_for_logical(logical: usize) -> i32 {
    if logical >= 4 {
        (logical / 2).clamp(2, 4) as i32
    } else {
        logical.clamp(1, 2) as i32
    }
}

pub fn optimal_n_threads() -> i32 {
    std::thread::available_parallelism()
        .map(|n| optimal_n_threads_for_logical(n.get()))
        .unwrap_or(4)
}

#[derive(Debug, Clone)]
pub struct DecodingConfig {
    pub beam_size: i32,
    pub patience: f32,
    pub translate: bool,
    pub no_context: bool,
    pub detect_language: bool,
    pub temperature: f32,
    pub temperature_inc: f32,
    pub no_speech_thold: f32,
    pub entropy_thold: f32,
    pub logprob_thold: f32,
    pub n_threads: i32,
    pub custom_initial_prompt: Option<String>,
}

impl Default for DecodingConfig {
    fn default() -> Self {
        Self {
            // Balanced beam search improves Hindi script and code-switched word
            // choices over Greedy(best_of=1) without excessive CPU latency.
            beam_size: 3,
            // whisper.cpp v1.7.6 leaves patience unimplemented; -1.0 is default.
            patience: -1.0,
            // Never translate Hindi/Hinglish speech into English.
            translate: false,
            // Prevent cross-segment repetition/hallucination carryover.
            no_context: true,
            // MUST remain false so whisper.cpp decodes instead of returning 0 segments.
            detect_language: false,
            // Deterministic start with standard temperature fallback on high entropy / low logprob.
            temperature: 0.0,
            temperature_inc: 0.2,
            no_speech_thold: 0.6,
            entropy_thold: 2.4,
            logprob_thold: -1.0,
            n_threads: optimal_n_threads(),
            custom_initial_prompt: None,
        }
    }
}

impl DecodingConfig {
    /// Faster greedy preset for lower-power CPU benchmarking against the
    /// default BeamSearch(3) configuration.
    pub fn fast_cpu() -> Self {
        Self {
            beam_size: 1,
            ..Self::default()
        }
    }

    pub fn effective_prompt<'a>(&'a self, language: Option<&str>) -> Option<&'a str> {
        if let Some(custom) = self.custom_initial_prompt.as_deref() {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
        default_initial_prompt(language)
    }
}

#[derive(Debug, Clone)]
pub struct TranscriptionSegmentResult {
    pub text: String,
    pub start_timestamp: i64,
    pub end_timestamp: i64,
    pub no_speech_prob: f32,
}

#[derive(Debug, Clone)]
pub struct WhisperInferenceReport {
    pub segments: Vec<TranscriptionSegmentResult>,
    pub raw_segment_count: i32,
    pub non_empty_segment_count: usize,
    pub detected_lang_id: i32,
    pub max_no_speech_prob: f32,
    pub language_param: String,
    pub used_initial_prompt: bool,
}

pub struct TranscriptionEngine {
    context: Arc<WhisperContext>,
}

impl Clone for TranscriptionEngine {
    fn clone(&self) -> Self {
        Self {
            context: Arc::clone(&self.context),
        }
    }
}

impl TranscriptionEngine {
    pub fn new(model_path: &str) -> Result<Self, String> {
        let context =
            WhisperContext::new_with_params(model_path, WhisperContextParameters::default())
                .map_err(|e| format!("Failed to load model: {:?}", e))?;

        Ok(Self {
            context: Arc::new(context),
        })
    }

    pub(crate) fn build_params<'a>(
        language: Option<&str>,
        config: &'a DecodingConfig,
    ) -> FullParams<'a, 'a> {
        let strategy = if config.beam_size > 1 {
            SamplingStrategy::BeamSearch {
                beam_size: config.beam_size,
                patience: config.patience,
            }
        } else {
            SamplingStrategy::Greedy { best_of: 1 }
        };

        let mut params = FullParams::new(strategy);
        params.set_n_threads(config.n_threads.max(1));
        params.set_print_progress(false);
        params.set_print_timestamps(false);
        params.set_translate(config.translate);
        params.set_no_context(config.no_context);
        params.set_temperature(config.temperature);
        params.set_temperature_inc(config.temperature_inc);
        params.set_no_speech_thold(config.no_speech_thold);
        params.set_entropy_thold(config.entropy_thold);
        params.set_logprob_thold(config.logprob_thold);

        // Critical: keep `detect_language` false so whisper.cpp decodes text.
        params.set_detect_language(false);
        params.set_language(Some(resolve_whisper_language_param(language)));

        if let Some(prompt) = config.effective_prompt(language) {
            if !prompt.contains('\0') {
                params.set_initial_prompt(prompt);
            }
        }

        params
    }

    pub fn transcribe(&self, pcm_data: &[f32], language: Option<&str>) -> Result<String, String> {
        if pcm_data.is_empty() {
            return Ok(String::new());
        }
        let report = self.transcribe_with_report(pcm_data, language)?;
        let text = report
            .segments
            .into_iter()
            .map(|s| s.text)
            .collect::<Vec<_>>()
            .join("");
        Ok(text.trim().to_string())
    }

    pub fn transcribe_with_segments(
        &self,
        pcm_data: &[f32],
        language: Option<&str>,
    ) -> Result<Vec<TranscriptionSegmentResult>, String> {
        Ok(self.transcribe_with_report(pcm_data, language)?.segments)
    }

    pub fn transcribe_with_report(
        &self,
        pcm_data: &[f32],
        language: Option<&str>,
    ) -> Result<WhisperInferenceReport, String> {
        self.transcribe_with_config(pcm_data, language, &DecodingConfig::default())
    }

    pub fn transcribe_with_config(
        &self,
        pcm_data: &[f32],
        language: Option<&str>,
        config: &DecodingConfig,
    ) -> Result<WhisperInferenceReport, String> {
        let language_param = resolve_whisper_language_param(language).to_string();
        let used_initial_prompt = config.effective_prompt(language).is_some();

        if pcm_data.is_empty() {
            return Ok(WhisperInferenceReport {
                segments: Vec::new(),
                raw_segment_count: 0,
                non_empty_segment_count: 0,
                detected_lang_id: -1,
                max_no_speech_prob: 0.0,
                language_param,
                used_initial_prompt,
            });
        }

        let mut state = self
            .context
            .create_state()
            .map_err(|e| format!("Failed to create state: {:?}", e))?;

        let params = Self::build_params(language, config);

        state
            .full(params, pcm_data)
            .map_err(|e| format!("Inference failed: {:?}", e))?;

        let detected_lang_id = state.full_lang_id_from_state();
        let num_segments = state.full_n_segments();

        let mut results = Vec::new();
        let mut non_empty_segment_count = 0usize;
        let mut max_no_speech_prob = 0.0f32;

        for i in 0..num_segments {
            let segment = state
                .get_segment(i)
                .ok_or_else(|| format!("Segment {} out of bounds", i))?;
            let text = segment
                .to_str()
                .map_err(|e| format!("Failed to get segment text: {:?}", e))?
                .to_string();
            let no_speech_prob = segment.no_speech_probability();
            if no_speech_prob > max_no_speech_prob {
                max_no_speech_prob = no_speech_prob;
            }
            if !text.trim().is_empty() {
                non_empty_segment_count += 1;
            }
            results.push(TranscriptionSegmentResult {
                text,
                start_timestamp: segment.start_timestamp(),
                end_timestamp: segment.end_timestamp(),
                no_speech_prob,
            });
        }

        Ok(WhisperInferenceReport {
            segments: results,
            raw_segment_count: num_segments,
            non_empty_segment_count,
            detected_lang_id,
            max_no_speech_prob,
            language_param,
            used_initial_prompt,
        })
    }
}
