// Voice Activity Detection (VAD) and Intelligent Audio Chunking.
// Provides lightweight, CPU-friendly energy/zero-crossing rate VAD and speech-aware
// buffering to segment audio streams before Whisper transcription.

use crate::transcription::audio_processor::{AudioChunk, AudioProcessor, StatefulResampler};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    pub enabled: bool,
    pub speech_threshold: f32,    // RMS energy threshold for speech
    pub silence_duration_ms: u32, // Silence duration before finalizing chunk
    pub max_chunk_ms: u32,        // Hard max chunk duration (e.g. 10000ms)
    pub overlap_ms: u32,          // Overlap between chunks (e.g. 500ms)
    pub min_speech_ms: u32, // Minimum speech duration to avoid clipping short words (e.g. 200ms)
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            speech_threshold: 0.012, // Preserves normal mic speech sensitivity
            silence_duration_ms: 550, // Finalizes utterances promptly on natural pauses
            max_chunk_ms: 4000,      // Streams live chunks every ~3.5-4s during continuous speech
            overlap_ms: 500,         // Preserves words across forced mid-sentence splits
            min_speech_ms: 200,      // Preserves short utterances ("Haan", "Yes", "Okay")
        }
    }
}

pub struct VadDetector {
    config: VadConfig,
}

impl VadDetector {
    pub fn new(config: VadConfig) -> Self {
        Self { config }
    }

    /// Calculate RMS energy of 16kHz mono PCM samples.
    pub fn calculate_rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_squares: f32 = samples.iter().map(|&s| s * s).sum();
        (sum_squares / samples.len() as f32).sqrt()
    }

    /// Determine if a frame or sub-buffer contains speech based on RMS threshold.
    pub fn is_speech(&self, samples: &[f32]) -> bool {
        if !self.config.enabled {
            return true; // If VAD is disabled, treat everything as speech
        }
        let rms = Self::calculate_rms(samples);
        rms >= self.config.speech_threshold
    }
}

/// Default interval between live provisional hypotheses while speech continues.
/// Lowered from 1800 ms to 1000 ms for faster Phase 1 time-to-first-text while
/// remaining conservative for 4C/8T CPU headroom alongside single-worker Whisper.
pub const DEFAULT_PROVISIONAL_INTERVAL_MS: u32 = 1000;
/// Hard ceiling for a single utterance so long monologues still finalize
/// promptly with bounded memory and CPU cost.
pub const DEFAULT_MAX_UTTERANCE_MS: u32 = 10000;

/// Source-specific VAD state machine for two-stage (provisional + finalized)
/// intelligent utterance chunking.
struct SourceVadState {
    buffer: Vec<f32>,
    offset: u64,
    speech_active: bool,
    silence_sample_count: usize,
    speech_sample_count: usize,
    utterance_id: u64,
    last_provisional_samples: usize,
}

impl SourceVadState {
    fn new() -> Self {
        Self {
            buffer: Vec::new(),
            offset: 0,
            speech_active: false,
            silence_sample_count: 0,
            speech_sample_count: 0,
            utterance_id: 1,
            last_provisional_samples: 0,
        }
    }
}

pub struct VadScheduler {
    config: VadConfig,
    detector: VadDetector,
    mic_state: Mutex<SourceVadState>,
    system_state: Mutex<SourceVadState>,
    running: AtomicBool,
    dropped_samples: AtomicU64,
    speech_frames: AtomicU64,
    silence_frames: AtomicU64,
    max_buffer_samples: usize,
    provisional_interval_ms: u32,
    max_utterance_ms: u32,
}

impl VadScheduler {
    pub fn new(config: VadConfig) -> Self {
        let max_utterance_ms = DEFAULT_MAX_UTTERANCE_MS.max(config.max_chunk_ms);
        let max_buffer_samples = 16000 * (max_utterance_ms * 2 / 1000) as usize;
        Self {
            detector: VadDetector::new(config),
            config,
            mic_state: Mutex::new(SourceVadState::new()),
            system_state: Mutex::new(SourceVadState::new()),
            running: AtomicBool::new(false),
            dropped_samples: AtomicU64::new(0),
            speech_frames: AtomicU64::new(0),
            silence_frames: AtomicU64::new(0),
            max_buffer_samples,
            provisional_interval_ms: DEFAULT_PROVISIONAL_INTERVAL_MS,
            max_utterance_ms,
        }
    }

    pub fn with_provisional_interval_ms(mut self, interval_ms: u32) -> Self {
        self.provisional_interval_ms = interval_ms.max(400);
        self
    }

    pub fn with_max_utterance_ms(mut self, max_ms: u32) -> Self {
        self.max_utterance_ms = max_ms.max(1000);
        self.max_buffer_samples = 16000 * (self.max_utterance_ms * 2 / 1000) as usize;
        self
    }

    pub fn start(&self) {
        self.running.store(true, Ordering::SeqCst);
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn dropped_samples(&self) -> u64 {
        self.dropped_samples.load(Ordering::Relaxed)
    }

    pub fn speech_frames(&self) -> u64 {
        self.speech_frames.load(Ordering::Relaxed)
    }

    pub fn silence_frames(&self) -> u64 {
        self.silence_frames.load(Ordering::Relaxed)
    }

    /// Ingest PCM audio using a caller-owned `StatefulResampler` so consecutive
    /// chunks resample continuously with no boundary glitches or phase resets.
    pub fn ingest_audio_with_resampler(
        &self,
        source: &str,
        pcm: &[f32],
        sample_rate: u32,
        resampler: &mut StatefulResampler,
    ) -> Option<AudioChunk> {
        if !self.is_running() || pcm.is_empty() || sample_rate == 0 {
            return None;
        }

        let resampled = resampler.process(pcm, sample_rate);
        self.ingest_resampled_16k(source, resampled)
    }

    /// Ingest PCM audio for a source. Performs speech activity detection and
    /// speech-aware chunking. Returns `Some(AudioChunk)` when a complete speech
    /// segment or max-duration chunk is ready.
    pub fn ingest_audio(
        &self,
        source: &str,
        pcm: Vec<f32>,
        sample_rate: u32,
    ) -> Option<AudioChunk> {
        if !self.is_running() || pcm.is_empty() || sample_rate == 0 {
            return None;
        }

        let pcm = AudioProcessor::resample_to_16khz(&pcm, sample_rate);
        self.ingest_resampled_16k(source, pcm)
    }

    fn ingest_resampled_16k(&self, source: &str, pcm: Vec<f32>) -> Option<AudioChunk> {
        if pcm.is_empty() {
            return None;
        }

        let state_lock = match source {
            "microphone" => &self.mic_state,
            "system" => &self.system_state,
            _ => return None,
        };

        let mut state = state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        // Cap leading pre-speech silence to 300ms so dead silence never delays
        // or bloats the next Whisper inference window.
        let pre_roll_limit = 16000 * 300 / 1000;
        let is_speech_frame = !self.config.enabled || self.detector.is_speech(&pcm);
        if self.config.enabled && !state.speech_active && !is_speech_frame {
            state.buffer.extend_from_slice(&pcm);
            if state.buffer.len() > pre_roll_limit {
                let trim = state.buffer.len() - pre_roll_limit;
                state.buffer.drain(..trim);
                state.offset += trim as u64;
            }
            self.silence_frames.fetch_add(1, Ordering::Relaxed);
            return None;
        }

        // Enforce bounded buffer
        if state.buffer.len() + pcm.len() > self.max_buffer_samples {
            let excess = state.buffer.len() + pcm.len() - self.max_buffer_samples;
            let drop_count = excess.min(state.buffer.len());
            state.buffer.drain(..drop_count);
            state.offset += drop_count as u64;
            self.dropped_samples
                .fetch_add(drop_count as u64, Ordering::Relaxed);
        }

        state.buffer.extend_from_slice(&pcm);

        // Frame analysis for two-stage provisional + finalized utterance chunking.
        let silence_samples_limit = 16000 * self.config.silence_duration_ms as usize / 1000;
        let max_utterance_samples = 16000 * self.max_utterance_ms as usize / 1000;
        let provisional_samples = 16000 * self.provisional_interval_ms as usize / 1000;
        let min_speech_samples = 16000 * self.config.min_speech_ms as usize / 1000;
        let overlap_samples = 16000 * self.config.overlap_ms as usize / 1000;

        let mut finalize_ready = false;
        let mut drain_len = 0;
        let mut split_on_max_duration = false;

        // If VAD is disabled, fall back to fixed finalized chunking
        if !self.config.enabled {
            let fixed_limit = 16000 * self.config.max_chunk_ms as usize / 1000;
            if state.buffer.len() >= fixed_limit {
                finalize_ready = true;
                drain_len = fixed_limit;
                split_on_max_duration = true;
            }
        } else {
            if is_speech_frame {
                self.speech_frames.fetch_add(1, Ordering::Relaxed);
                if !state.speech_active {
                    state.speech_active = true;
                    state.speech_sample_count = 0;
                    state.last_provisional_samples = 0;
                }
                state.speech_sample_count += pcm.len();
                state.silence_sample_count = 0;
            } else {
                self.silence_frames.fetch_add(1, Ordering::Relaxed);
                if state.speech_active {
                    state.silence_sample_count += pcm.len();
                    if state.silence_sample_count >= silence_samples_limit {
                        if state.speech_sample_count >= min_speech_samples {
                            finalize_ready = true;
                            drain_len = state.buffer.len().min(max_utterance_samples);
                        } else {
                            // Too short, reset noise burst without polluting transcript.
                            state.speech_active = false;
                            state.silence_sample_count = 0;
                            state.speech_sample_count = 0;
                            state.last_provisional_samples = 0;
                        }
                    }
                }
            }

            // Hard safety ceiling so long uninterrupted monologues still finalize coherently.
            if state.buffer.len() >= max_utterance_samples {
                finalize_ready = true;
                drain_len = max_utterance_samples;
                split_on_max_duration = true;
            }
        }

        if finalize_ready && drain_len > 0 {
            let chunk: Vec<f32> = state.buffer.drain(..drain_len).collect();
            let start_ts = state.offset;
            let utterance_id = state.utterance_id;

            // Keep full overlap on forced max-utterance splits to avoid clipping words.
            // On natural silence endings, retain only a brief tail (<= 200 ms).
            let retained_overlap = if split_on_max_duration {
                overlap_samples
            } else {
                overlap_samples.min(16000 * 200 / 1000)
            };
            state.offset += drain_len.saturating_sub(retained_overlap) as u64;

            if retained_overlap > 0 && chunk.len() > retained_overlap {
                let overlap_data = chunk[chunk.len() - retained_overlap..].to_vec();
                let mut new_buf = overlap_data;
                new_buf.extend(state.buffer.drain(..));
                state.buffer = new_buf;
            }

            state.speech_active = false;
            state.silence_sample_count = 0;
            state.speech_sample_count = 0;
            state.last_provisional_samples = 0;
            state.utterance_id = state.utterance_id.saturating_add(1);

            let chunk_len = chunk.len();
            return Some(AudioChunk {
                source: source.to_string(),
                pcm: chunk,
                start_time: start_ts,
                end_time: start_ts + chunk_len as u64,
                sample_rate: 16000,
                utterance_id,
                is_final: true,
            });
        }

        // Emit a non-destructive rolling provisional snapshot while speech is active
        // so live text appears within ~1.0s without fragmenting the finalized utterance.
        if self.config.enabled
            && state.speech_active
            && state.speech_sample_count >= min_speech_samples
            && state.buffer.len() >= provisional_samples
            && state
                .buffer
                .len()
                .saturating_sub(state.last_provisional_samples)
                >= provisional_samples
        {
            state.last_provisional_samples = state.buffer.len();
            let snapshot = state.buffer.clone();
            let len = snapshot.len();
            return Some(AudioChunk {
                source: source.to_string(),
                pcm: snapshot,
                start_time: state.offset,
                end_time: state.offset + len as u64,
                sample_rate: 16000,
                utterance_id: state.utterance_id,
                is_final: false,
            });
        }

        None
    }

    /// Flush remaining buffered audio only when it contains actual speech,
    /// avoiding unnecessary Whisper hallucinations on trailing silence at Stop.
    pub fn flush_if_speech(&self, source: &str) -> Option<AudioChunk> {
        let state_lock = match source {
            "microphone" => &self.mic_state,
            "system" => &self.system_state,
            _ => return None,
        };

        let mut state = state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.buffer.is_empty() {
            return None;
        }

        let min_speech_samples = 16000 * self.config.min_speech_ms as usize / 1000;
        let has_speech = !self.config.enabled
            || state.speech_sample_count >= min_speech_samples
            || VadDetector::calculate_rms(&state.buffer) >= self.config.speech_threshold * 0.6;

        let chunk: Vec<f32> = state.buffer.drain(..).collect();
        let start_ts = state.offset;
        let utterance_id = state.utterance_id;
        state.offset += chunk.len() as u64;
        state.speech_active = false;
        state.speech_sample_count = 0;
        state.silence_sample_count = 0;
        state.last_provisional_samples = 0;
        if has_speech {
            state.utterance_id = state.utterance_id.saturating_add(1);
        }

        if !has_speech {
            return None;
        }

        let chunk_len = chunk.len();
        Some(AudioChunk {
            source: source.to_string(),
            pcm: chunk,
            start_time: start_ts,
            end_time: start_ts + chunk_len as u64,
            sample_rate: 16000,
            utterance_id,
            is_final: true,
        })
    }

    /// Flush remaining buffered audio as a final chunk.
    pub fn flush(&self, source: &str) -> Option<AudioChunk> {
        let state_lock = match source {
            "microphone" => &self.mic_state,
            "system" => &self.system_state,
            _ => return None,
        };

        let mut state = state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.buffer.is_empty() {
            return None;
        }

        let chunk: Vec<f32> = state.buffer.drain(..).collect();
        let start_ts = state.offset;
        let utterance_id = state.utterance_id;
        state.offset += chunk.len() as u64;
        state.last_provisional_samples = 0;
        state.utterance_id = state.utterance_id.saturating_add(1);
        let chunk_len = chunk.len();

        Some(AudioChunk {
            source: source.to_string(),
            pcm: chunk,
            start_time: start_ts,
            end_time: start_ts + chunk_len as u64,
            sample_rate: 16000,
            utterance_id,
            is_final: true,
        })
    }
}
