pub mod audio_processor;
pub mod engine;
pub mod model_manager;
pub mod queue;
pub mod scheduler;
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
}
