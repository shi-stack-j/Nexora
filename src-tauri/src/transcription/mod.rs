pub mod audio_processor;
pub mod engine;
pub mod model_manager;
pub mod queue;
pub mod scheduler;
pub mod sherpa_engine;
pub mod streaming_asr;
pub mod streaming_models;
pub mod streaming_worker;
pub mod transcript;
pub mod vad;

#[cfg(test)]
mod tests;

pub use audio_processor::AudioProcessor;
pub use engine::TranscriptionEngine;
pub use model_manager::ModelManager;
pub use scheduler::Scheduler;
pub use transcript::TranscriptStore;
pub use vad::{VadConfig, VadDetector, VadScheduler};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptionSegment {
    pub id: String,
    pub source: String, // "microphone" | "system"
    pub text: String,
    pub start_timestamp: u64,
    pub end_timestamp: u64,
    pub language: Option<String>,
    pub is_final: bool,
    /// Stable locked prefix during streaming recognition (None for batch Whisper).
    #[serde(default)]
    pub confirmed_text: Option<String>,
    /// Unstable trailing suffix during streaming recognition.
    #[serde(default)]
    pub provisional_text: Option<String>,
    /// Engine identifier ("sherpa_onnx_streaming" | "whisper").
    #[serde(default)]
    pub engine: Option<String>,
}
