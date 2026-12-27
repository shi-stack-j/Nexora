pub mod devices;
pub mod manager;
pub mod microphone;
pub mod system_audio;

use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub device_type: String, // "input" or "output"
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CaptureStatus {
    pub mic_active: bool,
    pub system_audio_active: bool,
    pub selected_mic: Option<String>,
    pub selected_system_device: Option<String>,
    pub sample_rate: u32,
    pub channels: u16,
    /// Backwards-compatible combined error field (mic error if present, else system error).
    pub error: Option<String>,
    #[serde(default)]
    pub mic_error: Option<String>,
    #[serde(default)]
    pub system_error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PcmFrame {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    /// Monotonic capture timestamp for end-to-end latency instrumentation.
    pub captured_at: Option<Instant>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PcmBufferStats {
    pub buffer_len: usize,
    pub min: f32,
    pub max: f32,
    pub peak_abs: f32,
    pub rms: f32,
    pub non_zero_count: usize,
    pub sample_rate: u32,
    pub channels: u16,
}

impl PcmBufferStats {
    pub fn from_f32(samples: &[f32], sample_rate: u32, channels: u16) -> Self {
        if samples.is_empty() {
            return Self {
                sample_rate,
                channels,
                ..Default::default()
            };
        }
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut peak_abs = 0.0f32;
        let mut sum_sq = 0.0f64;
        let mut non_zero_count = 0usize;

        for &s in samples {
            if s < min {
                min = s;
            }
            if s > max {
                max = s;
            }
            let abs = s.abs();
            if abs > peak_abs {
                peak_abs = abs;
            }
            if s != 0.0 {
                non_zero_count += 1;
            }
            sum_sq += (s as f64) * (s as f64);
        }

        let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
        Self {
            buffer_len: samples.len(),
            min,
            max,
            peak_abs,
            rms,
            non_zero_count,
            sample_rate,
            channels,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SourceCaptureDiagnostics {
    pub active: bool,
    pub device_name: Option<String>,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: Option<String>,
    pub callback_count: u64,
    pub samples_captured: u64,
    pub last_rms: f32,
    pub max_rms: f32,
    pub last_min: f32,
    pub last_max: f32,
    pub last_peak: f32,
    pub peak_ever: f32,
    pub last_non_zero: u64,
    pub total_non_zero: u64,
    pub raw_last_rms: f32,
    pub raw_max_rms: f32,
    pub raw_last_peak: f32,
    pub raw_peak_ever: f32,
    pub raw_total_non_zero: u64,
    pub dropped_frames: u64,
    pub last_error: Option<String>,
}
