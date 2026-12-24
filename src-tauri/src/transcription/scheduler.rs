// Transcription scheduler: accepts PCM chunks from audio capture, buffers
// them per-source into configurable chunks with overlap, and returns ready
// transcription chunks. Bounded internal buffers prevent unbounded memory
// growth.

use crate::transcription::audio_processor::{AudioChunk, AudioProcessor};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub struct Scheduler {
    chunk_samples: usize,
    overlap_samples: usize,
    max_buffer_samples: usize,
    mic_buffer: Mutex<Vec<f32>>,
    system_buffer: Mutex<Vec<f32>>,
    mic_offset: AtomicU64,
    system_offset: AtomicU64,
    running: AtomicBool,
    dropped_samples: AtomicU64,
}

impl Scheduler {
    pub fn new() -> Self {
        Self {
            chunk_samples: 16000 * 5,       // ~5 second chunks at 16 kHz
            overlap_samples: 16000 * 1,     // 1 second overlap
            max_buffer_samples: 16000 * 10, // 10 second hard cap per source
            mic_buffer: Mutex::new(Vec::new()),
            system_buffer: Mutex::new(Vec::new()),
            mic_offset: AtomicU64::new(0),
            system_offset: AtomicU64::new(0),
            running: AtomicBool::new(false),
            dropped_samples: AtomicU64::new(0),
        }
    }

    pub fn with_chunk_size(mut self, chunk_seconds: u32) -> Self {
        self.chunk_samples = (16000 * chunk_seconds as usize).max(1600);
        self
    }

    pub fn with_overlap(mut self, overlap_seconds: u32) -> Self {
        self.overlap_samples = (16000 * overlap_seconds as usize).min(self.chunk_samples / 2);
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

    /// Ingest PCM audio for a source. Returns `Some(AudioChunk)` when a full
    /// chunk (with overlap retained) is ready for inference. Thread-safe.
    pub fn ingest_audio(
        &self,
        source: &str,
        pcm: Vec<f32>,
        sample_rate: u32,
    ) -> Option<AudioChunk> {
        if !self.is_running() {
            return None;
        }

        let pcm = AudioProcessor::resample_to_16khz(&pcm, sample_rate);

        let (mut buffer, offset_atomic) = match source {
            "microphone" => (
                self.mic_buffer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
                &self.mic_offset,
            ),
            "system" => (
                self.system_buffer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
                &self.system_offset,
            ),
            _ => return None,
        };

        // Enforce bounded buffer: drop oldest samples if adding would exceed cap.
        if buffer.len() + pcm.len() > self.max_buffer_samples {
            let excess = buffer.len() + pcm.len() - self.max_buffer_samples;
            let drop_count = excess.min(buffer.len());
            buffer.drain(..drop_count);
            offset_atomic.fetch_add(drop_count as u64, Ordering::SeqCst);
            self.dropped_samples
                .fetch_add(drop_count as u64, Ordering::Relaxed);
        }

        buffer.extend(pcm);

        if buffer.len() >= self.chunk_samples {
            let chunk: Vec<f32> = buffer.drain(..self.chunk_samples).collect();

            // Retain overlap from the tail of the chunk for continuity.
            let overlap_start = self.chunk_samples.saturating_sub(self.overlap_samples);
            let overlap: Vec<f32> = chunk[overlap_start..].to_vec();

            let mut new_buffer = overlap;
            new_buffer.extend(buffer.drain(..));
            *buffer = new_buffer;

            let start_ts = offset_atomic.load(Ordering::SeqCst);
            // Advance offset by chunk minus overlap (overlap samples are re-buffered).
            offset_atomic.fetch_add(
                (self.chunk_samples - self.overlap_samples) as u64,
                Ordering::SeqCst,
            );

            let chunk_len = chunk.len();
            return Some(AudioChunk {
                source: source.to_string(),
                pcm: chunk,
                start_time: start_ts,
                end_time: start_ts + chunk_len as u64,
                sample_rate: 16000,
                utterance_id: 0,
                is_final: true,
            });
        }

        None
    }

    /// Drain any remaining buffered audio as a final partial chunk. Thread-safe.
    pub fn flush(&self, source: &str) -> Option<AudioChunk> {
        let (mut buffer, offset_atomic) = match source {
            "microphone" => (
                self.mic_buffer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
                &self.mic_offset,
            ),
            "system" => (
                self.system_buffer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
                &self.system_offset,
            ),
            _ => return None,
        };

        if buffer.is_empty() {
            return None;
        }

        let chunk: Vec<f32> = buffer.drain(..).collect();
        *buffer = Vec::new();
        let start_ts = offset_atomic.load(Ordering::SeqCst);
        offset_atomic.fetch_add(chunk.len() as u64, Ordering::SeqCst);
        let chunk_len = chunk.len();

        Some(AudioChunk {
            source: source.to_string(),
            pcm: chunk,
            start_time: start_ts,
            end_time: start_ts + chunk_len as u64,
            sample_rate: 16000,
            utterance_id: 0,
            is_final: true,
        })
    }
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}
