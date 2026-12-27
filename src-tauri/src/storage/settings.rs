use super::files::{backup_corrupted_file, write_json_atomic};
use crate::intelligence::ProviderId;
use crate::intelligence::types::{
    DEFAULT_ANTHROPIC_BASE_URL, DEFAULT_CEREBRAS_BASE_URL, DEFAULT_DEEPSEEK_BASE_URL,
    DEFAULT_FIREWORKS_BASE_URL, DEFAULT_FREELLMAPI_BASE_URL, DEFAULT_FREELLMAPI_MODEL,
    DEFAULT_GEMINI_BASE_URL, DEFAULT_GROQ_BASE_URL, DEFAULT_MISTRAL_BASE_URL,
    DEFAULT_OLLAMA_BASE_URL, DEFAULT_OPENAI_BASE_URL, DEFAULT_OPENROUTER_BASE_URL,
    DEFAULT_PERPLEXITY_BASE_URL, DEFAULT_TOGETHER_BASE_URL, DEFAULT_XAI_BASE_URL,
};
use crate::windows::shortcuts::{
    DEFAULT_SHORTCUT_OPEN_ASSISTANT, DEFAULT_SHORTCUT_OPEN_TRANSCRIPTION,
    DEFAULT_SHORTCUT_TOGGLE_WINDOW,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

pub const SETTINGS_SCHEMA_VERSION: u32 = 1;
pub const SETTINGS_FILE_NAME: &str = "settings.json";
pub const DEFAULT_LIVE_TRANSPARENCY: u8 = 50;

fn default_live_transparency() -> u8 {
    DEFAULT_LIVE_TRANSPARENCY
}

/// Clamps any numeric JSON value to 0..=100 and falls back to the default
/// if the field has an unexpected type so unrelated settings never fail to load.
fn deserialize_live_transparency<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    let clamped = match value {
        serde_json::Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                u.min(100) as u8
            } else if let Some(i) = n.as_i64() {
                i.clamp(0, 100) as u8
            } else if let Some(f) = n.as_f64()
                && f.is_finite()
            {
                f.round().clamp(0.0, 100.0) as u8
            } else {
                DEFAULT_LIVE_TRANSPARENCY
            }
        }
        _ => DEFAULT_LIVE_TRANSPARENCY,
    };
    Ok(clamped)
}

pub fn clamp_live_transparency(value: u8) -> u8 {
    value.min(100)
}

/// Non-secret persisted application settings.
/// API keys MUST NEVER be added to this struct; they live exclusively in
/// Windows Credential Manager via `credentials.rs`.
fn default_asr_engine() -> String {
    "whisper".to_string()
}

fn default_streaming_model() -> String {
    "zipformer-en-2023-06-26".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub version: u32,
    pub provider: ProviderId,
    pub freellmapi_base_url: String,
    pub freellmapi_model: String,
    pub openai_base_url: String,
    pub openai_model: String,
    pub groq_base_url: String,
    pub groq_model: String,
    pub openrouter_base_url: String,
    pub openrouter_model: String,
    pub ollama_base_url: String,
    pub ollama_model: String,
    pub gemini_base_url: String,
    pub gemini_model: String,
    pub anthropic_base_url: String,
    pub anthropic_model: String,
    pub deepseek_base_url: String,
    pub deepseek_model: String,
    pub mistral_base_url: String,
    pub mistral_model: String,
    pub xai_base_url: String,
    pub xai_model: String,
    pub together_base_url: String,
    pub together_model: String,
    pub cerebras_base_url: String,
    pub cerebras_model: String,
    pub fireworks_base_url: String,
    pub fireworks_model: String,
    pub perplexity_base_url: String,
    pub perplexity_model: String,
    pub custom_base_url: String,
    pub custom_model: String,
    pub theme: String,
    pub density: String,
    #[serde(
        default = "default_live_transparency",
        deserialize_with = "deserialize_live_transparency"
    )]
    pub live_transparency: u8,
    pub language: String,
    pub initial_prompt: String,
    #[serde(default = "default_asr_engine")]
    pub asr_engine: String,
    #[serde(default = "default_streaming_model")]
    pub streaming_model: String,
    pub whisper_model: String,
    pub selected_mic: Option<String>,
    pub selected_system_device: Option<String>,
    pub exclude_from_capture: bool,
    pub always_on_top: bool,
    pub close_to_tray: bool,
    pub shortcut_toggle_window: String,
    pub shortcut_open_assistant: String,
    pub shortcut_open_transcription: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: SETTINGS_SCHEMA_VERSION,
            provider: ProviderId::FreeLlmApi,
            freellmapi_base_url: DEFAULT_FREELLMAPI_BASE_URL.to_string(),
            freellmapi_model: DEFAULT_FREELLMAPI_MODEL.to_string(),
            openai_base_url: DEFAULT_OPENAI_BASE_URL.to_string(),
            openai_model: String::new(),
            groq_base_url: DEFAULT_GROQ_BASE_URL.to_string(),
            groq_model: String::new(),
            openrouter_base_url: DEFAULT_OPENROUTER_BASE_URL.to_string(),
            openrouter_model: String::new(),
            ollama_base_url: DEFAULT_OLLAMA_BASE_URL.to_string(),
            ollama_model: String::new(),
            gemini_base_url: DEFAULT_GEMINI_BASE_URL.to_string(),
            gemini_model: String::new(),
            anthropic_base_url: DEFAULT_ANTHROPIC_BASE_URL.to_string(),
            anthropic_model: String::new(),
            deepseek_base_url: DEFAULT_DEEPSEEK_BASE_URL.to_string(),
            deepseek_model: String::new(),
            mistral_base_url: DEFAULT_MISTRAL_BASE_URL.to_string(),
            mistral_model: String::new(),
            xai_base_url: DEFAULT_XAI_BASE_URL.to_string(),
            xai_model: String::new(),
            together_base_url: DEFAULT_TOGETHER_BASE_URL.to_string(),
            together_model: String::new(),
            cerebras_base_url: DEFAULT_CEREBRAS_BASE_URL.to_string(),
            cerebras_model: String::new(),
            fireworks_base_url: DEFAULT_FIREWORKS_BASE_URL.to_string(),
            fireworks_model: String::new(),
            perplexity_base_url: DEFAULT_PERPLEXITY_BASE_URL.to_string(),
            perplexity_model: "sonar".to_string(),
            custom_base_url: String::new(),
            custom_model: String::new(),
            theme: "dark".to_string(),
            density: "comfortable".to_string(),
            live_transparency: DEFAULT_LIVE_TRANSPARENCY,
            language: "Hinglish".to_string(),
            initial_prompt: String::new(),
            asr_engine: default_asr_engine(),
            streaming_model: default_streaming_model(),
            whisper_model: "base".to_string(),
            selected_mic: None,
            selected_system_device: None,
            exclude_from_capture: false,
            always_on_top: false,
            close_to_tray: false,
            shortcut_toggle_window: DEFAULT_SHORTCUT_TOGGLE_WINDOW.to_string(),
            shortcut_open_assistant: DEFAULT_SHORTCUT_OPEN_ASSISTANT.to_string(),
            shortcut_open_transcription: DEFAULT_SHORTCUT_OPEN_TRANSCRIPTION.to_string(),
        }
    }
}

impl AppSettings {
    pub fn sanitized(mut self) -> Self {
        self.version = SETTINGS_SCHEMA_VERSION;
        self.freellmapi_base_url =
            clean_or_default(&self.freellmapi_base_url, DEFAULT_FREELLMAPI_BASE_URL);
        self.freellmapi_model = clean_or_default(&self.freellmapi_model, DEFAULT_FREELLMAPI_MODEL);
        self.openai_base_url = clean_or_default(&self.openai_base_url, DEFAULT_OPENAI_BASE_URL);
        self.openai_model = self.openai_model.trim().to_string();
        self.groq_base_url = clean_or_default(&self.groq_base_url, DEFAULT_GROQ_BASE_URL);
        self.groq_model = self.groq_model.trim().to_string();
        self.openrouter_base_url =
            clean_or_default(&self.openrouter_base_url, DEFAULT_OPENROUTER_BASE_URL);
        self.openrouter_model = self.openrouter_model.trim().to_string();
        self.ollama_base_url = clean_or_default(&self.ollama_base_url, DEFAULT_OLLAMA_BASE_URL);
        self.ollama_model = self.ollama_model.trim().to_string();
        self.gemini_base_url = clean_or_default(&self.gemini_base_url, DEFAULT_GEMINI_BASE_URL);
        self.gemini_model = self.gemini_model.trim().to_string();
        self.anthropic_base_url =
            clean_or_default(&self.anthropic_base_url, DEFAULT_ANTHROPIC_BASE_URL);
        self.anthropic_model = self.anthropic_model.trim().to_string();
        self.deepseek_base_url =
            clean_or_default(&self.deepseek_base_url, DEFAULT_DEEPSEEK_BASE_URL);
        self.deepseek_model = self.deepseek_model.trim().to_string();
        self.mistral_base_url = clean_or_default(&self.mistral_base_url, DEFAULT_MISTRAL_BASE_URL);
        self.mistral_model = self.mistral_model.trim().to_string();
        self.xai_base_url = clean_or_default(&self.xai_base_url, DEFAULT_XAI_BASE_URL);
        self.xai_model = self.xai_model.trim().to_string();
        self.together_base_url =
            clean_or_default(&self.together_base_url, DEFAULT_TOGETHER_BASE_URL);
        self.together_model = self.together_model.trim().to_string();
        self.cerebras_base_url =
            clean_or_default(&self.cerebras_base_url, DEFAULT_CEREBRAS_BASE_URL);
        self.cerebras_model = self.cerebras_model.trim().to_string();
        self.fireworks_base_url =
            clean_or_default(&self.fireworks_base_url, DEFAULT_FIREWORKS_BASE_URL);
        self.fireworks_model = self.fireworks_model.trim().to_string();
        self.perplexity_base_url =
            clean_or_default(&self.perplexity_base_url, DEFAULT_PERPLEXITY_BASE_URL);
        self.perplexity_model = clean_or_default(&self.perplexity_model, "sonar");
        self.custom_base_url = self.custom_base_url.trim().to_string();
        self.custom_model = self.custom_model.trim().to_string();

        if self.theme != "dark" && self.theme != "light" {
            self.theme = "dark".to_string();
        }
        if self.density != "comfortable" && self.density != "compact" {
            self.density = "comfortable".to_string();
        }
        self.live_transparency = clamp_live_transparency(self.live_transparency);
        if !matches!(self.language.as_str(), "English" | "Hindi" | "Hinglish") {
            self.language = "Hinglish".to_string();
        }
        if !matches!(
            self.asr_engine.as_str(),
            "sherpa_onnx_streaming" | "whisper"
        ) {
            self.asr_engine = default_asr_engine();
        }
        if !matches!(
            self.streaming_model.as_str(),
            "zipformer-en-2023-06-26"
                | "zipformer-indian-en"
                | "zipformer-en-20M"
                | "indic-lekhan-hi"
        ) {
            self.streaming_model = default_streaming_model();
        }
        if !matches!(
            self.whisper_model.as_str(),
            "base" | "small" | "medium" | "hinglish-swift-q5_1"
        ) {
            self.whisper_model = "base".to_string();
        }
        self.selected_mic = self
            .selected_mic
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.selected_system_device = self
            .selected_system_device
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.shortcut_toggle_window =
            clean_or_default(&self.shortcut_toggle_window, DEFAULT_SHORTCUT_TOGGLE_WINDOW);
        self.shortcut_open_assistant = clean_or_default(
            &self.shortcut_open_assistant,
            DEFAULT_SHORTCUT_OPEN_ASSISTANT,
        );
        self.shortcut_open_transcription = clean_or_default(
            &self.shortcut_open_transcription,
            DEFAULT_SHORTCUT_OPEN_TRANSCRIPTION,
        );
        self
    }
}

fn clean_or_default(value: &str, fallback: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsLoadResult {
    pub settings: AppSettings,
    pub recovered_from_corruption: bool,
    pub warning: Option<String>,
}

pub struct SettingsStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl SettingsStore {
    pub fn new(storage_dir: PathBuf) -> Self {
        Self {
            path: storage_dir.join(SETTINGS_FILE_NAME),
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub fn load(&self) -> Result<SettingsLoadResult, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Settings store lock poisoned.".to_string())?;

        if !self.path.exists() {
            return Ok(SettingsLoadResult {
                settings: AppSettings::default(),
                recovered_from_corruption: false,
                warning: None,
            });
        }

        let content = match fs::read_to_string(&self.path) {
            Ok(c) => c,
            Err(err) => {
                let msg = format!("Failed to read settings file: {}. Using defaults.", err);
                tracing::warn!(error = %err, "Failed to read settings.json");
                return Ok(SettingsLoadResult {
                    settings: AppSettings::default(),
                    recovered_from_corruption: true,
                    warning: Some(msg),
                });
            }
        };

        match serde_json::from_str::<AppSettings>(&content) {
            Ok(parsed) => Ok(SettingsLoadResult {
                settings: parsed.sanitized(),
                recovered_from_corruption: false,
                warning: None,
            }),
            Err(err) => {
                let backup = backup_corrupted_file(&self.path);
                let defaults = AppSettings::default();
                let _ = write_json_atomic(&self.path, &defaults);
                let warning = match backup {
                    Some(bak) => format!(
                        "Settings file was corrupted ({}) and backed up to {}. Defaults restored.",
                        err,
                        bak.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("backup file")
                    ),
                    None => format!("Settings file was corrupted ({}). Defaults restored.", err),
                };
                tracing::warn!(warning = %warning, "Recovered corrupted settings.json");
                Ok(SettingsLoadResult {
                    settings: defaults,
                    recovered_from_corruption: true,
                    warning: Some(warning),
                })
            }
        }
    }

    pub fn save(&self, settings: AppSettings) -> Result<AppSettings, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Settings store lock poisoned.".to_string())?;

        let clean = settings.sanitized();
        write_json_atomic(&self.path, &clean)?;
        Ok(clean)
    }

    /// Atomically updates only `live_transparency` without disturbing any other
    /// persisted application settings.
    pub fn update_live_transparency(&self, transparency: u8) -> Result<AppSettings, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Settings store lock poisoned.".to_string())?;

        let mut settings = if self.path.exists() {
            fs::read_to_string(&self.path)
                .ok()
                .and_then(|c| serde_json::from_str::<AppSettings>(&c).ok())
                .map(AppSettings::sanitized)
                .unwrap_or_default()
        } else {
            AppSettings::default()
        };

        settings.live_transparency = clamp_live_transparency(transparency);
        write_json_atomic(&self.path, &settings)?;
        Ok(settings)
    }
}
