// Independent per-source streaming ASR worker loop.
// Consumes raw `PcmFrame`s continuously through a caller-owned `StatefulResampler`,
// batches small sub-frames for genuine low-latency incremental decoding without
// full-utterance reprocessing, stabilizes confirmed prefixes via
// `TranscriptStabilizer`, and records lightweight monotonic P50/P90/P95 metrics
// without ever logging raw audio or transcript text.

use crate::audio::PcmFrame;
use crate::transcription::audio_processor::StatefulResampler;
use crate::transcription::streaming_asr::{
    AsrEngineKind, AsrResult, AsrStream, TranscriptStabilizer,
};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Feed streaming recognizer in 100 ms increments (1600 samples @ 16 kHz).
/// `sherpa-onnx` buffers internally up to its exact causal Zipformer chunk size
/// (320 ms for chunk-16, 640 ms for chunk-64), minimizing algorithmic latency.
pub const STREAMING_STEP_SAMPLES: usize = 1600;

/// Maximum per-source frame recv wait before checking `running`.
pub const STREAMING_RECV_TIMEOUT_MS: u64 = 50;

/// Speech energy threshold used to anchor TTFT and finalization latency
/// strictly to speech onset/end rather than leading or trailing silence.
pub const SPEECH_PEAK_THRESHOLD: f32 = 0.015;

/// Fixed cap for per-metric rolling percentile windows so diagnostics stay O(1) memory.
const METRIC_WINDOW_CAP: usize = 256;

#[derive(Debug, Clone, Copy, Serialize, Default, PartialEq, Eq)]
pub struct LatencyPercentiles {
    pub count: u64,
    pub p50_ms: u64,
    pub p90_ms: u64,
    pub p95_ms: u64,
    pub max_ms: u64,
}

#[derive(Debug, Clone)]
pub struct RollingLatencyWindow {
    samples: VecDeque<u64>,
    cap: usize,
}

impl Default for RollingLatencyWindow {
    fn default() -> Self {
        Self::new(METRIC_WINDOW_CAP)
    }
}

impl RollingLatencyWindow {
    pub fn new(cap: usize) -> Self {
        let bounded = cap.max(1);
        Self {
            samples: VecDeque::with_capacity(bounded),
            cap: bounded,
        }
    }

    pub fn push(&mut self, value_ms: u64) {
        if self.samples.len() >= self.cap {
            self.samples.pop_front();
        }
        self.samples.push_back(value_ms);
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn percentiles(&self) -> LatencyPercentiles {
        let len = self.samples.len();
        if len == 0 {
            return LatencyPercentiles::default();
        }
        let mut sorted: Vec<u64> = self.samples.iter().copied().collect();
        sorted.sort_unstable();
        let pick = |pct: usize| -> u64 {
            let idx = ((len - 1) * pct) / 100;
            sorted[idx]
        };
        LatencyPercentiles {
            count: len as u64,
            p50_ms: pick(50),
            p90_ms: pick(90),
            p95_ms: pick(95),
            max_ms: *sorted.last().unwrap_or(&0),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StreamingWorkerConfig {
    pub step_samples: usize,
    pub confirm_after_updates: usize,
}

impl Default for StreamingWorkerConfig {
    fn default() -> Self {
        Self {
            step_samples: STREAMING_STEP_SAMPLES,
            confirm_after_updates: 2,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StreamingWorkerStats {
    pub frames_processed: u64,
    pub partial_updates_emitted: u64,
    pub final_segments_emitted: u64,
    pub duplicate_updates_suppressed: u64,
    pub total_audio_ms: u64,
    pub total_inference_ns: u64,
    pub last_capture_to_processing_ms: u64,
    pub last_queue_wait_ms: u64,
    pub last_inference_ms: u64,
    pub last_rtf: f64,
    pub last_update_interval_ms: Option<u64>,
}

/// Runs one independent streaming worker for a single audio source (`"microphone"`
/// or `"system"`). Preserves the Phase 2 default worker configuration.
#[allow(clippy::too_many_arguments)]
pub fn run_streaming_source_worker<F, E>(
    source: &str,
    language: &str,
    engine_kind: AsrEngineKind,
    rx: Receiver<PcmFrame>,
    running: Arc<AtomicBool>,
    stream: Box<dyn AsrStream>,
    on_result: F,
    on_error: E,
) -> StreamingWorkerStats
where
    F: FnMut(AsrResult, StreamingWorkerStats),
    E: FnMut(&str, String),
{
    run_streaming_source_worker_with_config(
        source,
        language,
        engine_kind,
        StreamingWorkerConfig::default(),
        rx,
        running,
        stream,
        on_result,
        on_error,
    )
}

/// Configurable variant used for reproducible benchmarking (frame step size and
/// stabilizer agreement window) while sharing the exact production worker loop.
#[allow(clippy::too_many_arguments)]
pub fn run_streaming_source_worker_with_config<F, E>(
    source: &str,
    language: &str,
    engine_kind: AsrEngineKind,
    worker_config: StreamingWorkerConfig,
    rx: Receiver<PcmFrame>,
    running: Arc<AtomicBool>,
    mut stream: Box<dyn AsrStream>,
    mut on_result: F,
    mut on_error: E,
) -> StreamingWorkerStats
where
    F: FnMut(AsrResult, StreamingWorkerStats),
    E: FnMut(&str, String),
{
    let step_samples = worker_config.step_samples.max(160);
    let mut resampler = StatefulResampler::new(16000);
    let mut stabilizer = TranscriptStabilizer::new(worker_config.confirm_after_updates);
    let mut pending: Vec<f32> = Vec::with_capacity(step_samples * 2);
    let mut stats = StreamingWorkerStats::default();
    let mut total_samples_16k: u64 = 0;
    let mut utt_start_samples_16k: u64 = 0;
    let mut last_captured_at: Option<Instant> = None;
    let mut last_emit_at: Option<Instant> = None;
    let mut last_speech_captured_at: Option<Instant> = None;
    let mut first_speech_captured_at: Option<Instant> = None;

    let engine_label = engine_kind.as_str().to_string();

    while running.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(STREAMING_RECV_TIMEOUT_MS)) {
            Ok(frame) => {
                let capture_to_proc_ms = frame
                    .captured_at
                    .map(|t| t.elapsed().as_millis() as u64)
                    .unwrap_or(0);
                stats.last_capture_to_processing_ms = capture_to_proc_ms;
                stats.last_queue_wait_ms = capture_to_proc_ms;

                if frame.captured_at.is_some() {
                    last_captured_at = frame.captured_at;
                    let peak = frame.samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
                    if peak >= SPEECH_PEAK_THRESHOLD {
                        if first_speech_captured_at.is_none() {
                            first_speech_captured_at = frame.captured_at;
                        }
                        last_speech_captured_at = frame.captured_at;
                    }
                }

                let resampled = resampler.process(&frame.samples, frame.sample_rate);
                if resampled.is_empty() {
                    continue;
                }
                pending.extend_from_slice(&resampled);

                while pending.len() >= step_samples {
                    let step_ms = (step_samples as u64 * 1000) / 16000;
                    total_samples_16k += step_samples as u64;
                    stats.total_audio_ms += step_ms;
                    stats.frames_processed += 1;

                    let infer_start = Instant::now();
                    // Feed slice directly without allocating a temporary Vec per step.
                    if let Err(err) = stream.accept_waveform(16000, &pending[..step_samples]) {
                        pending.drain(..step_samples);
                        on_error(source, err.to_string());
                        continue;
                    }
                    pending.drain(..step_samples);

                    let hyp_opt = match stream.decode_available() {
                        Ok(h) => h,
                        Err(err) => {
                            on_error(source, err.to_string());
                            continue;
                        }
                    };
                    let infer_ns = infer_start.elapsed().as_nanos() as u64;
                    let infer_ms = infer_ns / 1_000_000;
                    stats.total_inference_ns += infer_ns;
                    stats.last_inference_ms = infer_ms;
                    stats.last_rtf = if step_ms > 0 {
                        (infer_ns as f64 / 1_000_000.0) / step_ms as f64
                    } else {
                        0.0
                    };

                    if let Some(hyp) = hyp_opt {
                        let now = Instant::now();
                        if hyp.is_endpoint {
                            if let Some(final_text) = stabilizer.finalize(Some(&hyp.text)) {
                                let end_ts_ms = total_samples_16k * 1000 / 16000;
                                let start_ts_ms = utt_start_samples_16k * 1000 / 16000;
                                let e2e_ms = last_speech_captured_at
                                    .or(last_captured_at)
                                    .map(|t| t.elapsed().as_millis() as u64);
                                stats.final_segments_emitted += 1;
                                stats.duplicate_updates_suppressed =
                                    stabilizer.duplicate_updates_suppressed();
                                let update_interval_ms =
                                    last_emit_at.map(|t| now.duration_since(t).as_millis() as u64);
                                stats.last_update_interval_ms = update_interval_ms;
                                last_emit_at = Some(now);
                                on_result(
                                    AsrResult {
                                        source: source.to_string(),
                                        utterance_id: stabilizer.utterance_id().saturating_sub(1),
                                        confirmed_text: final_text.confirmed,
                                        provisional_text: String::new(),
                                        full_text: final_text.full,
                                        is_final: true,
                                        start_timestamp_ms: start_ts_ms,
                                        end_timestamp_ms: end_ts_ms.max(start_ts_ms),
                                        language: language.to_string(),
                                        engine: engine_label.clone(),
                                        queue_wait_ms: capture_to_proc_ms,
                                        inference_ms: infer_ms,
                                        end_to_end_ms: e2e_ms,
                                        update_interval_ms,
                                    },
                                    stats.clone(),
                                );
                            }
                            stream.reset();
                            utt_start_samples_16k = total_samples_16k;
                            first_speech_captured_at = None;
                            last_speech_captured_at = None;
                        } else if !hyp.text.trim().is_empty() {
                            if !stabilizer.is_utterance_active() {
                                utt_start_samples_16k =
                                    total_samples_16k.saturating_sub(step_samples as u64);
                            }
                            let partial_opt = stabilizer.push_partial(&hyp.text);
                            stats.duplicate_updates_suppressed =
                                stabilizer.duplicate_updates_suppressed();
                            if let Some(partial) = partial_opt {
                                let end_ts_ms = total_samples_16k * 1000 / 16000;
                                let start_ts_ms = utt_start_samples_16k * 1000 / 16000;
                                let e2e_ms = first_speech_captured_at
                                    .or(last_captured_at)
                                    .map(|t| t.elapsed().as_millis() as u64);
                                let update_interval_ms =
                                    last_emit_at.map(|t| now.duration_since(t).as_millis() as u64);
                                stats.partial_updates_emitted += 1;
                                stats.last_update_interval_ms = update_interval_ms;
                                last_emit_at = Some(now);
                                on_result(
                                    AsrResult {
                                        source: source.to_string(),
                                        utterance_id: stabilizer.utterance_id(),
                                        confirmed_text: partial.confirmed,
                                        provisional_text: partial.provisional,
                                        full_text: partial.full,
                                        is_final: false,
                                        start_timestamp_ms: start_ts_ms,
                                        end_timestamp_ms: end_ts_ms.max(start_ts_ms),
                                        language: language.to_string(),
                                        engine: engine_label.clone(),
                                        queue_wait_ms: capture_to_proc_ms,
                                        inference_ms: infer_ms,
                                        end_to_end_ms: e2e_ms,
                                        update_interval_ms,
                                    },
                                    stats.clone(),
                                );
                            }
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    // Flush trailing pending samples and finalize any active utterance cleanly on Stop.
    let infer_start = Instant::now();
    if !pending.is_empty() {
        let rem_ms = (pending.len() as u64 * 1000) / 16000;
        total_samples_16k += pending.len() as u64;
        stats.total_audio_ms += rem_ms;
        if let Err(err) = stream.accept_waveform(16000, &pending) {
            on_error(source, err.to_string());
        }
        pending.clear();
    }
    stream.input_finished();
    let final_hyp_text = match stream.decode_available() {
        Ok(Some(h)) => Some(h.text),
        Ok(None) => None,
        Err(err) => {
            on_error(source, err.to_string());
            None
        }
    };
    let infer_ns = infer_start.elapsed().as_nanos() as u64;
    let infer_ms = infer_ns / 1_000_000;
    stats.total_inference_ns += infer_ns;
    stats.duplicate_updates_suppressed = stabilizer.duplicate_updates_suppressed();

    if let Some(final_text) = stabilizer.finalize(final_hyp_text.as_deref()) {
        let end_ts_ms = total_samples_16k * 1000 / 16000;
        let start_ts_ms = utt_start_samples_16k * 1000 / 16000;
        let e2e_ms = last_speech_captured_at
            .or(last_captured_at)
            .map(|t| t.elapsed().as_millis() as u64);
        stats.final_segments_emitted += 1;
        on_result(
            AsrResult {
                source: source.to_string(),
                utterance_id: stabilizer.utterance_id().saturating_sub(1),
                confirmed_text: final_text.confirmed,
                provisional_text: String::new(),
                full_text: final_text.full,
                is_final: true,
                start_timestamp_ms: start_ts_ms,
                end_timestamp_ms: end_ts_ms.max(start_ts_ms),
                language: language.to_string(),
                engine: engine_label,
                queue_wait_ms: stats.last_queue_wait_ms,
                inference_ms: infer_ms,
                end_to_end_ms: e2e_ms,
                update_interval_ms: stats.last_update_interval_ms,
            },
            stats.clone(),
        );
    }

    stats
}
