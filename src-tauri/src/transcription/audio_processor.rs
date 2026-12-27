// Audio processor for PCM normalization, multi-channel downmixing, and
// 16 kHz resampling for Whisper inference.

#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub source: String, // "microphone" | "system"
    pub pcm: Vec<f32>,
    pub start_time: u64,
    pub end_time: u64,
    pub sample_rate: u32,
    pub utterance_id: u64,
    pub is_final: bool,
}

pub struct AudioProcessor;

impl AudioProcessor {
    pub fn new() -> Self {
        Self
    }

    // Normalize PCM from i16 range to f32 in [-1.0, 1.0].
    pub fn normalize_i16_to_f32(samples: &[i16]) -> Vec<f32> {
        samples.iter().map(|&s| s as f32 / 32768.0).collect()
    }

    // Normalize PCM from u16 range to f32 in [-1.0, 1.0].
    pub fn normalize_u16_to_f32(samples: &[u16]) -> Vec<f32> {
        samples
            .iter()
            .map(|&s| (s as i32 - 32768) as f32 / 32768.0)
            .collect()
    }

    // Downmix interleaved f32 channels to mono safely.
    pub fn downmix_f32(samples: &[f32], channels: usize) -> Vec<f32> {
        if samples.is_empty() {
            return Vec::new();
        }
        if channels <= 1 {
            return samples.to_vec();
        }
        let mut mono = Vec::with_capacity(samples.len() / channels);
        for frame in samples.chunks_exact(channels) {
            let sum: f32 = frame.iter().sum();
            mono.push(sum / channels as f32);
        }
        mono
    }

    pub fn downmix_and_normalize_f32(samples: &[f32], channels: usize) -> Vec<f32> {
        Self::downmix_f32(samples, channels)
    }

    pub fn downmix_to_mono(samples: &[f32], channels: u16) -> Vec<f32> {
        Self::downmix_f32(samples, channels as usize)
    }

    /// Replaces non-finite (`NaN`/`Inf`) samples with `0.0` and clamps amplitudes
    /// to `[-1.0, 1.0]`, returning the sanitized buffer and the number of
    /// corrupted or clipped samples encountered.
    pub fn sanitize_pcm_f32(samples: &[f32]) -> (Vec<f32>, usize) {
        let mut out = Vec::with_capacity(samples.len());
        let mut corrected = 0usize;
        for &s in samples {
            if !s.is_finite() {
                out.push(0.0);
                corrected += 1;
            } else if s > 1.0 {
                out.push(1.0);
                corrected += 1;
            } else if s < -1.0 {
                out.push(-1.0);
                corrected += 1;
            } else {
                out.push(s);
            }
        }
        (out, corrected)
    }

    // Linear-interpolation resampler to Whisper's 16 kHz mono sample rate.
    pub fn resample_to_16khz(samples: &[f32], source_rate: u32) -> Vec<f32> {
        if samples.is_empty() || source_rate == 0 {
            return Vec::new();
        }
        let (clean, _) = Self::sanitize_pcm_f32(samples);
        if source_rate == 16000 || clean.len() == 1 {
            return clean;
        }

        let ratio = source_rate as f64 / 16000.0;
        let out_len = ((clean.len() as f64) / ratio).round().max(1.0) as usize;
        let last_idx = clean.len() - 1;
        let mut out = Vec::with_capacity(out_len);

        for i in 0..out_len {
            let src_idx = i as f64 * ratio;
            let idx0 = (src_idx.floor() as usize).min(last_idx);
            let idx1 = (idx0 + 1).min(last_idx);
            let frac = (src_idx - idx0 as f64).clamp(0.0, 1.0) as f32;
            let val = clean[idx0] * (1.0 - frac) + clean[idx1] * frac;
            out.push(val);
        }

        out
    }
}

/// Continuous linear-interpolation resampler to 16 kHz mono that preserves
/// fractional phase and the trailing input sample across consecutive audio
/// callback chunks, avoiding phase discontinuities and clicks at boundaries.
#[derive(Debug, Clone)]
pub struct StatefulResampler {
    source_rate: u32,
    phase: f64,
    prev_sample: Option<f32>,
}

impl Default for StatefulResampler {
    fn default() -> Self {
        Self::new(16000)
    }
}

impl StatefulResampler {
    pub fn new(source_rate: u32) -> Self {
        Self {
            source_rate,
            phase: 0.0,
            prev_sample: None,
        }
    }

    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.prev_sample = None;
    }

    pub fn source_rate(&self) -> u32 {
        self.source_rate
    }

    /// Resamples the next contiguous mono PCM chunk to 16 kHz, sanitizing
    /// non-finite/out-of-range samples with zero extra allocation when already
    /// clean 16 kHz.
    pub fn process(&mut self, samples: &[f32], source_rate: u32) -> Vec<f32> {
        if samples.is_empty() || source_rate == 0 {
            return Vec::new();
        }
        if self.source_rate != source_rate {
            self.source_rate = source_rate;
            self.reset();
        }

        if source_rate == 16000 {
            let needs_clean = samples
                .iter()
                .any(|&s| !s.is_finite() || !(-1.0..=1.0).contains(&s));
            return if needs_clean {
                AudioProcessor::sanitize_pcm_f32(samples).0
            } else {
                samples.to_vec()
            };
        }

        let (clean, _) = AudioProcessor::sanitize_pcm_f32(samples);
        let ratio = source_rate as f64 / 16000.0;
        let len = clean.len();
        let estimated = ((len as f64) / ratio).ceil().max(1.0) as usize + 2;
        let mut out = Vec::with_capacity(estimated);

        let mut phase = self.phase;

        // If we have a carried sample from the previous chunk, it sits at virtual
        // index -1.0; interpolate seamlessly across the chunk boundary into clean[0].
        if let Some(prev) = self.prev_sample {
            while phase < 0.0 {
                let frac = (phase + 1.0).clamp(0.0, 1.0) as f32;
                out.push(prev * (1.0 - frac) + clean[0] * frac);
                phase += ratio;
            }
        } else if phase < 0.0 {
            phase = 0.0;
        }

        let max_idx = (len - 1) as f64;
        while phase < max_idx {
            let idx0 = phase.floor() as usize;
            let frac = (phase - idx0 as f64).clamp(0.0, 1.0) as f32;
            out.push(clean[idx0] * (1.0 - frac) + clean[idx0 + 1] * frac);
            phase += ratio;
        }

        self.phase = phase - len as f64;
        self.prev_sample = Some(clean[len - 1]);
        out
    }
}
