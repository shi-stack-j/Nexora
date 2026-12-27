// Pluggable streaming ASR abstraction and monotonic transcript stabilization.
// Separates engine initialization from per-source stream state so microphone
// and system audio always maintain independent decoders and never overwrite
// confirmed words during live streaming recognition.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::transcription::transcript::{norm_word, strip_overlap_prefix};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AsrEngineKind {
    SherpaOnnxStreaming,
    #[default]
    Whisper,
}

impl AsrEngineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SherpaOnnxStreaming => "sherpa_onnx_streaming",
            Self::Whisper => "whisper",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrConfig {
    pub engine_kind: AsrEngineKind,
    pub model_id: String,
    pub model_dir: String,
    pub language: String,
    pub sample_rate: u32,
    pub num_threads: i32,
    /// Documented streaming encoder chunk duration in milliseconds (e.g. 320 ms
    /// for chunk-16 Zipformer, 640 ms for chunk-64 Indian English Zipformer).
    pub chunk_ms: u32,
    pub enable_endpoint: bool,
    pub rule1_min_trailing_silence_secs: f32,
    pub rule2_min_trailing_silence_secs: f32,
    pub rule3_min_utterance_length_secs: f32,
    /// Optional control/language tags emitted by multilingual joiners/models
    /// (e.g. `["<hi>", "<ta>", "<te>", "<ur>"]` for `indic-lekhan-hi`).
    /// Empty for English Zipformer models.
    #[serde(default)]
    pub strip_tokens: Vec<String>,
}

impl AsrConfig {
    pub fn optimal_streaming_threads() -> i32 {
        // Phase 4 benchmark on Intel i5-1135G7 (4C/8T) with Zipformer chunk-16 INT8:
        // num_threads=1 beat 2 and 4 threads (RTF 0.0639 vs 0.0902 vs 0.1518,
        // infer P50 19ms vs 30ms vs 50ms, init 1276ms vs 1507ms vs 1802ms)
        // because ONNX Runtime multi-thread barrier overhead exceeds chunk compute.
        // Using 1 thread also maximizes headroom for dual-source audio and WebView2 UI.
        1
    }

    pub fn for_sherpa(model_id: &str, model_dir: &str, chunk_ms: u32) -> Self {
        Self {
            engine_kind: AsrEngineKind::SherpaOnnxStreaming,
            model_id: model_id.to_string(),
            model_dir: model_dir.to_string(),
            language: "en".to_string(),
            sample_rate: 16000,
            num_threads: Self::optimal_streaming_threads(),
            chunk_ms: chunk_ms.max(80),
            enable_endpoint: true,
            // Avoid premature finalization during brief natural speaking pauses:
            // - rule1: finalize after 1.8s silence even with short utterance
            // - rule2: finalize after 0.9s silence once meaningful speech occurred
            // - rule3: cap continuous monologue segment at 22s for clean history
            rule1_min_trailing_silence_secs: 1.8,
            rule2_min_trailing_silence_secs: 0.9,
            rule3_min_utterance_length_secs: 22.0,
            strip_tokens: Vec::new(),
        }
    }

    pub fn chunk_samples(&self) -> usize {
        (self.sample_rate as usize * self.chunk_ms as usize) / 1000
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AsrError {
    ModelNotFound(String),
    ModelInitFailed(String),
    StreamInitFailed(String),
    InvalidAudio(String),
    InferenceFailed(String),
    Unsupported(String),
    Cancelled,
}

impl fmt::Display for AsrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ModelNotFound(m) => write!(f, "Model Not Found: {}", m),
            Self::ModelInitFailed(m) => write!(f, "ASR model initialization failed: {}", m),
            Self::StreamInitFailed(m) => write!(f, "ASR stream initialization failed: {}", m),
            Self::InvalidAudio(m) => write!(f, "Invalid audio input: {}", m),
            Self::InferenceFailed(m) => write!(f, "ASR inference failed: {}", m),
            Self::Unsupported(m) => write!(f, "Unsupported ASR configuration: {}", m),
            Self::Cancelled => write!(f, "ASR operation cancelled"),
        }
    }
}

impl std::error::Error for AsrError {}

/// Raw unstabilized hypothesis returned from an `AsrStream` decode step.
#[derive(Debug, Clone, Default)]
pub struct RawStreamHypothesis {
    pub text: String,
    pub is_endpoint: bool,
}

/// Stabilized incremental update emitted to TranscriptStore and frontend UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AsrResult {
    pub source: String,
    pub utterance_id: u64,
    pub confirmed_text: String,
    pub provisional_text: String,
    pub full_text: String,
    pub is_final: bool,
    pub start_timestamp_ms: u64,
    pub end_timestamp_ms: u64,
    pub language: String,
    pub engine: String,
    pub queue_wait_ms: u64,
    pub inference_ms: u64,
    pub end_to_end_ms: Option<u64>,
    pub update_interval_ms: Option<u64>,
}

/// Per-source streaming decoder state. Implementations must be independent per
/// audio source so microphone and system audio never corrupt each other.
pub trait AsrStream: Send {
    fn source(&self) -> &str;
    fn accept_waveform(&mut self, sample_rate: u32, samples: &[f32]) -> Result<(), AsrError>;
    fn input_finished(&mut self);
    fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError>;
    fn is_endpoint(&self) -> bool;
    fn reset(&mut self);
}

/// Loaded streaming ASR engine capable of creating independent per-source streams
/// while safely reusing shared model weights.
pub trait StreamingAsrEngine: Send + Sync {
    fn kind(&self) -> AsrEngineKind;
    fn model_id(&self) -> &str;
    fn language(&self) -> &str {
        "en"
    }
    fn chunk_ms(&self) -> u32;
    fn chunk_samples(&self) -> usize;
    fn create_stream(&self, source: &str) -> Result<Box<dyn AsrStream>, AsrError>;
}

/// Stabilized output snapshot from `TranscriptStabilizer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StabilizedText {
    pub confirmed: String,
    pub provisional: String,
    pub full: String,
    pub is_final: bool,
}

/// Removes model-specific control/language tokens (such as `<hi>`, `<ta>`,
/// `<te>`, `<ur>` emitted by `Henil1/indic-lekhan`) without altering normal
/// speech words or scripts. Also handles `sherpa-onnx`'s first-byte trim when
/// a control tag is the very first token of an utterance (e.g. `<hi>` -> `hi>`).
pub fn strip_control_tokens(text: &str, tokens: &[String]) -> String {
    if tokens.is_empty() || text.is_empty() {
        return text.to_string();
    }
    let mut out = text.to_string();
    for tok in tokens {
        if tok.is_empty() {
            continue;
        }
        if out.contains(tok.as_str()) {
            out = out.replace(tok.as_str(), "");
        }
        // Handle leading `<` dropped by sherpa-onnx BPE whitespace trimming: `<hi>` -> `hi>`.
        if let Some(without_lt) = tok.strip_prefix('<') {
            if let Some(rest) = out.strip_prefix(without_lt) {
                out = rest.to_string();
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn norm_token(word: &str) -> String {
    // Reuses shared Unicode-safe normalization: preserves Devanagari matras,
    // virama, anusvara, nukta, ZWJ/ZWNJ, Latin/digits, and `C++`/`C#`, while
    // remaining identical to ASCII lowercase alphanumeric normalization for English.
    norm_word(word)
}

/// Converts pure ALL-CAPS Zipformer LibriSpeech hypotheses into natural
/// sentence case while preserving common uppercase acronyms and "I".
/// Leaves already mixed-case and non-ASCII/Indic hypotheses completely untouched.
pub fn format_streaming_casing(text: &str, capitalize_start: bool) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Preserve Devanagari / non-ASCII scripts and any already mixed-case output verbatim.
    if trimmed
        .chars()
        .any(|c| !c.is_ascii() || c.is_ascii_lowercase())
    {
        return trimmed.to_string();
    }

    const ACRONYMS: &[&str] = &[
        "I", "AI", "API", "APIs", "CPU", "GPU", "RAM", "HTTP", "HTTPS", "JSON", "SQL", "HTML",
        "CSS", "UI", "UX", "ID", "URL", "OS", "SDK", "CLI", "LLM", "PDF", "ASR", "VAD", "OK",
        "AWS", "GCP", "JVM", "REST", "GRPC", "TCP", "UDP", "DNS", "SSL", "TLS", "NPM", "IDE",
    ];

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let mut out = Vec::with_capacity(words.len());
    for (idx, word) in words.iter().enumerate() {
        let stripped = word.trim_matches(|c: char| !c.is_alphanumeric());
        let upper = stripped.to_ascii_uppercase();
        if upper == "I" || upper.starts_with("I'") {
            let lowered = word.to_ascii_lowercase();
            let mut chars = lowered.chars();
            if let Some(first) = chars.next() {
                out.push(format!("{}{}", first.to_ascii_uppercase(), chars.as_str()));
                continue;
            }
        }
        if ACRONYMS.iter().any(|a| *a == upper) {
            out.push(word.to_string());
            continue;
        }
        let mut lower = word.to_ascii_lowercase();
        if capitalize_start && idx == 0 {
            let mut chars = lower.chars();
            if let Some(first) = chars.next() {
                lower = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
            }
        }
        out.push(lower);
    }
    out.join(" ")
}

/// Maintains a monotonic confirmed word prefix and a bounded mutable provisional
/// suffix for a single active utterance.
///
/// Guarantees:
/// - Confirmed words are NEVER rewritten or removed during the utterance.
/// - Duplicate/unchanged hypotheses emit `None` to eliminate UI flickering.
/// - Overlapping boundary words from the prior finalized utterance are stripped.
/// - Finalization promotes the full utterance cleanly and remembers its tail.
pub struct TranscriptStabilizer {
    confirm_after_updates: usize,
    confirmed_words: Vec<String>,
    provisional_words: Vec<String>,
    prev_raw_words: Vec<String>,
    match_streak: Vec<usize>,
    last_final_tail: String,
    last_emitted_full: String,
    duplicate_updates_suppressed: u64,
    utterance_id: u64,
    utterance_started: bool,
}

impl Default for TranscriptStabilizer {
    fn default() -> Self {
        Self::new(2)
    }
}

impl TranscriptStabilizer {
    pub fn new(confirm_after_updates: usize) -> Self {
        Self {
            confirm_after_updates: confirm_after_updates.max(1),
            confirmed_words: Vec::new(),
            provisional_words: Vec::new(),
            prev_raw_words: Vec::new(),
            match_streak: Vec::new(),
            last_final_tail: String::new(),
            last_emitted_full: String::new(),
            duplicate_updates_suppressed: 0,
            utterance_id: 1,
            utterance_started: false,
        }
    }

    pub fn utterance_id(&self) -> u64 {
        self.utterance_id
    }

    pub fn is_utterance_active(&self) -> bool {
        self.utterance_started
    }

    pub fn duplicate_updates_suppressed(&self) -> u64 {
        self.duplicate_updates_suppressed
    }

    /// Processes a partial hypothesis update. Returns `None` if empty or
    /// identical to the previous emitted snapshot (suppresses flicker).
    pub fn push_partial(&mut self, raw_text: &str) -> Option<StabilizedText> {
        let deduped = if !self.last_final_tail.is_empty() && !self.utterance_started {
            strip_overlap_prefix(&self.last_final_tail, raw_text)
        } else if !self.last_final_tail.is_empty() && self.confirmed_words.is_empty() {
            strip_overlap_prefix(&self.last_final_tail, raw_text)
        } else {
            raw_text.trim().to_string()
        };

        let formatted = format_streaming_casing(&deduped, true);
        let words: Vec<String> = formatted.split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            return None;
        }
        self.utterance_started = true;

        // Track consecutive agreement for words beyond the locked confirmed prefix.
        let locked = self.confirmed_words.len();
        let mut next_streak = Vec::with_capacity(words.len());
        for (idx, word) in words.iter().enumerate() {
            if idx < locked {
                next_streak.push(self.confirm_after_updates);
                continue;
            }
            let prev_matches = self
                .prev_raw_words
                .get(idx)
                .is_some_and(|p| norm_token(p) == norm_token(word) && !norm_token(word).is_empty());
            let prev_count = if prev_matches {
                self.match_streak.get(idx).copied().unwrap_or(1)
            } else {
                0
            };
            next_streak.push(prev_count + 1);
        }

        // Advance the monotonic confirmed prefix strictly left-to-right.
        // Hold back at least the very last word during partial speech so suffix
        // punctuation/word-boundary refinement remains smooth.
        let max_confirmable = words.len().saturating_sub(1);
        let mut new_locked = locked;
        while new_locked < max_confirmable {
            if next_streak.get(new_locked).copied().unwrap_or(0) >= self.confirm_after_updates {
                self.confirmed_words.push(words[new_locked].clone());
                new_locked += 1;
            } else {
                break;
            }
        }

        // Provisional suffix starts immediately after the locked confirmed prefix.
        // If a decoder temporarily shrinks below `locked`, keep confirmed words intact
        // and leave the provisional suffix empty.
        self.provisional_words = if words.len() > self.confirmed_words.len() {
            words[self.confirmed_words.len()..].to_vec()
        } else {
            Vec::new()
        };

        self.prev_raw_words = words;
        self.match_streak = next_streak;

        let confirmed = self.confirmed_words.join(" ");
        let provisional = self.provisional_words.join(" ");
        let full = join_parts(&confirmed, &provisional);

        if full.is_empty() || full == self.last_emitted_full {
            if !full.is_empty() {
                self.duplicate_updates_suppressed =
                    self.duplicate_updates_suppressed.saturating_add(1);
            }
            return None;
        }
        self.last_emitted_full = full.clone();

        Some(StabilizedText {
            confirmed,
            provisional,
            full,
            is_final: false,
        })
    }

    /// Finalizes the active utterance using the final hypothesis (if non-empty)
    /// or the already-accumulated confirmed + provisional text. Resets decoder
    /// utterance state while retaining the tail for overlap deduplication.
    pub fn finalize(&mut self, final_raw_text: Option<&str>) -> Option<StabilizedText> {
        let candidate = final_raw_text
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                let deduped = if !self.last_final_tail.is_empty() && self.confirmed_words.is_empty()
                {
                    strip_overlap_prefix(&self.last_final_tail, raw)
                } else {
                    raw.to_string()
                };
                format_streaming_casing(&deduped, true)
            });

        let fallback = join_parts(
            &self.confirmed_words.join(" "),
            &self.provisional_words.join(" "),
        );

        let full = match candidate {
            Some(c) if !c.is_empty() => {
                // Keep confirmed prefix strictly preserved if final text shares prefix length
                // with minor trailing refinement; if completely different and shorter, prefer
                // whichever retains the locked words.
                if !self.confirmed_words.is_empty() {
                    let c_words: Vec<&str> = c.split_whitespace().collect();
                    if c_words.len() >= self.confirmed_words.len() {
                        let mut merged = self.confirmed_words.clone();
                        merged.extend(
                            c_words[self.confirmed_words.len()..]
                                .iter()
                                .map(|w| (*w).to_string()),
                        );
                        merged.join(" ")
                    } else {
                        fallback
                    }
                } else {
                    c
                }
            }
            _ => fallback,
        };

        self.reset_utterance_state(true);

        let trimmed = full.trim().to_string();
        if trimmed.is_empty() {
            return None;
        }
        self.last_final_tail = trimmed.clone();

        Some(StabilizedText {
            confirmed: trimmed.clone(),
            provisional: String::new(),
            full: trimmed,
            is_final: true,
        })
    }

    pub fn reset_utterance_state(&mut self, advance_id: bool) {
        self.confirmed_words.clear();
        self.provisional_words.clear();
        self.prev_raw_words.clear();
        self.match_streak.clear();
        self.last_emitted_full.clear();
        self.utterance_started = false;
        if advance_id {
            self.utterance_id = self.utterance_id.saturating_add(1);
        }
    }

    pub fn reset_all(&mut self) {
        self.reset_utterance_state(false);
        self.last_final_tail.clear();
        self.utterance_id = 1;
    }
}

fn join_parts(confirmed: &str, provisional: &str) -> String {
    match (confirmed.is_empty(), provisional.is_empty()) {
        (true, true) => String::new(),
        (false, true) => confirmed.to_string(),
        (true, false) => provisional.to_string(),
        (false, false) => format!("{} {}", confirmed, provisional),
    }
}
