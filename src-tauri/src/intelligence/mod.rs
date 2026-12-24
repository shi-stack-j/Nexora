pub mod anthropic;
pub mod context_builder;
pub mod freellmapi;
pub mod gemini;
pub mod manager;
pub mod ollama;
pub mod openai_compat;
pub mod perplexity;
pub mod provider;
pub mod resilience;
pub mod types;

#[cfg(test)]
mod provider_tests;
#[cfg(test)]
mod resilience_tests;
#[cfg(test)]
mod tests;

pub use context_builder::{ContextMode, ProfileContextBuilder};
pub use manager::IntelligenceState;
pub use types::{
    CompletionRequest, CompletionResponse, ConnectionTestResult, ProviderConfig, ProviderId,
    ProviderInfo,
};
