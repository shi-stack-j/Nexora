// Runtime download and validation manager for streaming Zipformer ASR models.
// Models are NEVER bundled into the Windows installer; they are downloaded on
// explicit user action into `%LOCALAPPDATA%\com.aidesktop.copilot\models\streaming\<id>`
// using temporary `.part` files, full byte-count & SHA-256 verification, and
// atomic rename.

use crate::transcription::model_manager::{DownloadProgress, ModelManager};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DOWNLOAD_CHUNK_SIZE: usize = 64 * 1024;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(120);
const PROGRESS_EMIT_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamingModelFile {
    /// Role: "encoder", "decoder", "joiner", or "tokens"
    pub role: String,
    pub filename: String,
    pub url: String,
    pub size_bytes: u64,
    /// Full lowercase SHA-256 hex for LFS-backed files; empty when upstream
    /// metadata is non-LFS (byte-count + non-empty check still enforced).
    pub sha256: String,
}

fn default_en_lang() -> String {
    "en".to_string()
}

fn default_latin_script() -> String {
    "Latin".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamingModelSpec {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub repo_id: String,
    pub license: String,
    pub accent_note: String,
    #[serde(default = "default_en_lang")]
    pub language: String,
    #[serde(default = "default_latin_script")]
    pub script: String,
    #[serde(default)]
    pub attribution: String,
    #[serde(default)]
    pub strip_tokens: Vec<String>,
    pub chunk_ms: u32,
    pub approx_ram_mb: u32,
    pub total_size_bytes: u64,
    pub files: Vec<StreamingModelFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamingModelCatalogItem {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub repo_id: String,
    pub license: String,
    pub accent_note: String,
    #[serde(default = "default_en_lang")]
    pub language: String,
    #[serde(default = "default_latin_script")]
    pub script: String,
    #[serde(default)]
    pub attribution: String,
    pub chunk_ms: u32,
    pub approx_ram_mb: u32,
    pub total_size_bytes: u64,
    pub downloaded: bool,
    pub size_on_disk: Option<u64>,
    pub checksum_verified_files: usize,
}

#[derive(Debug, Clone)]
pub struct ResolvedStreamingModelPaths {
    pub model_dir: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
    pub spec: StreamingModelSpec,
}

/// Verified Apache-2.0 streaming Zipformer INT8 models.
/// Exact byte sizes and SHA-256 digests verified against Hugging Face API
/// metadata (`huggingface.co/api/models/<repo>?blobs=true`) on 2026-12-26.
static STREAMING_MODELS: LazyLock<Vec<StreamingModelSpec>> = LazyLock::new(|| {
    vec![
        StreamingModelSpec {
            id: "zipformer-en-2023-06-26".to_string(),
            display_name: "Zipformer English (Low Latency)".to_string(),
            description: "General streaming English RNN-T (chunk-16 / 320 ms step, INT8).".to_string(),
            repo_id: "csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26".to_string(),
            license: "Apache-2.0".to_string(),
            accent_note: "Trained primarily on LibriSpeech/GigaSpeech; for stronger Indian English accuracy, consider the Indian English model.".to_string(),
            language: "en".to_string(),
            script: "Latin".to_string(),
            attribution: String::new(),
            strip_tokens: Vec::new(),
            chunk_ms: 320,
            approx_ram_mb: 160,
            total_size_bytes: 72_654_782,
            files: vec![
                StreamingModelFile {
                    role: "encoder".to_string(),
                    filename: "encoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/main/encoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx".to_string(),
                    size_bytes: 71_083_163,
                    sha256: "563fde436d16cf7607cf408cd6b30909819d03162652ef389c2450ced3f45ac1".to_string(),
                },
                StreamingModelFile {
                    role: "decoder".to_string(),
                    filename: "decoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/main/decoder-epoch-99-avg-1-chunk-16-left-128.int8.onnx".to_string(),
                    size_bytes: 1_307_236,
                    sha256: "98da299f471e38bb4e1a8df579b8cc9122d6039576a77e357b3c60f17dd83b02".to_string(),
                },
                StreamingModelFile {
                    role: "joiner".to_string(),
                    filename: "joiner-epoch-99-avg-1-chunk-16-left-128.int8.onnx".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/main/joiner-epoch-99-avg-1-chunk-16-left-128.int8.onnx".to_string(),
                    size_bytes: 259_335,
                    sha256: "d944208d660d67c8d72cd2acaeac971fa5ceb8c80e76c1968148846fedd6e297".to_string(),
                },
                StreamingModelFile {
                    role: "tokens".to_string(),
                    filename: "tokens.txt".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-2023-06-26/resolve/main/tokens.txt".to_string(),
                    size_bytes: 5_048,
                    sha256: String::new(),
                },
            ],
        },
        StreamingModelSpec {
            id: "zipformer-indian-en".to_string(),
            display_name: "Zipformer Indian English".to_string(),
            description: "Fine-tuned on Indian-accented English (chunk-64 / 640 ms step, INT8).".to_string(),
            repo_id: "Akshatkasera007/STT-streaming-zipformer-indian-en".to_string(),
            license: "Apache-2.0".to_string(),
            accent_note: "Evaluated on Svarah (27.96% int8 WER vs 41.03% LibriSpeech base). Slightly higher chunk step (640 ms) than chunk-16.".to_string(),
            language: "en".to_string(),
            script: "Latin".to_string(),
            attribution: String::new(),
            strip_tokens: Vec::new(),
            chunk_ms: 640,
            approx_ram_mb: 170,
            total_size_bytes: 70_903_115,
            files: vec![
                StreamingModelFile {
                    role: "encoder".to_string(),
                    filename: "encoder-epoch-10-avg-5-chunk-64-left-256.int8.onnx".to_string(),
                    url: "https://huggingface.co/Akshatkasera007/STT-streaming-zipformer-indian-en/resolve/main/encoder-epoch-10-avg-5-chunk-64-left-256.int8.onnx".to_string(),
                    size_bytes: 70_097_963,
                    sha256: "e828f992202ea789ef169a4c205502047a36e72974ad906e680fea783761b40e".to_string(),
                },
                StreamingModelFile {
                    role: "decoder".to_string(),
                    filename: "decoder-epoch-10-avg-5-chunk-64-left-256.int8.onnx".to_string(),
                    url: "https://huggingface.co/Akshatkasera007/STT-streaming-zipformer-indian-en/resolve/main/decoder-epoch-10-avg-5-chunk-64-left-256.int8.onnx".to_string(),
                    size_bytes: 540_688,
                    sha256: "94e469437340393baa5ad70171c321a21bd8dc37b6dc9ee87eedbc59b98783bf".to_string(),
                },
                StreamingModelFile {
                    role: "joiner".to_string(),
                    filename: "joiner-epoch-10-avg-5-chunk-64-left-256.int8.onnx".to_string(),
                    url: "https://huggingface.co/Akshatkasera007/STT-streaming-zipformer-indian-en/resolve/main/joiner-epoch-10-avg-5-chunk-64-left-256.int8.onnx".to_string(),
                    size_bytes: 259_416,
                    sha256: "eaeac84ef0b928bc923f3ff21ad81ece23e119932a11591e24ca8de2da8e91f3".to_string(),
                },
                StreamingModelFile {
                    role: "tokens".to_string(),
                    filename: "tokens.txt".to_string(),
                    url: "https://huggingface.co/Akshatkasera007/STT-streaming-zipformer-indian-en/resolve/main/tokens.txt".to_string(),
                    size_bytes: 5_048,
                    sha256: String::new(),
                },
            ],
        },
        StreamingModelSpec {
            id: "zipformer-en-20M".to_string(),
            display_name: "Zipformer English 20M (Compact)".to_string(),
            description: "Smallest INT8 streaming English model (~44 MB) for tight RAM budgets.".to_string(),
            repo_id: "csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17".to_string(),
            license: "Apache-2.0".to_string(),
            accent_note: "Lower parameter count trades some accuracy for faster CPU and lower RAM usage.".to_string(),
            language: "en".to_string(),
            script: "Latin".to_string(),
            attribution: String::new(),
            strip_tokens: Vec::new(),
            chunk_ms: 320,
            approx_ram_mb: 110,
            total_size_bytes: 43_649_301,
            files: vec![
                StreamingModelFile {
                    role: "encoder".to_string(),
                    filename: "encoder-epoch-99-avg-1.int8.onnx".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/main/encoder-epoch-99-avg-1.int8.onnx".to_string(),
                    size_bytes: 42_845_182,
                    sha256: "3810755ce7c3ab26b42a8bcf39d191308fa27fb0f53358823ba46141d03b7eb3".to_string(),
                },
                StreamingModelFile {
                    role: "decoder".to_string(),
                    filename: "decoder-epoch-99-avg-1.int8.onnx".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/main/decoder-epoch-99-avg-1.int8.onnx".to_string(),
                    size_bytes: 539_499,
                    sha256: "21e2a2acd961b3ac72f55be2f10f1a285e1b0b0ba010d7c0b6eab141411b163c".to_string(),
                },
                StreamingModelFile {
                    role: "joiner".to_string(),
                    filename: "joiner-epoch-99-avg-1.int8.onnx".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/main/joiner-epoch-99-avg-1.int8.onnx".to_string(),
                    size_bytes: 259_572,
                    sha256: "e085d73b593cf9b0707f370dbd656d58327d3fe36d80d849202ef81df02cb01e".to_string(),
                },
                StreamingModelFile {
                    role: "tokens".to_string(),
                    filename: "tokens.txt".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17/resolve/main/tokens.txt".to_string(),
                    size_bytes: 5_048,
                    sha256: String::new(),
                },
            ],
        },
        // Optional Hindi (Devanagari) streaming model — isolated from English baseline.
        // Byte sizes and SHA-256 digests verified via Hugging Face API on 2026-12-26
        // against commit `d13a34654cf84f5db266d3e36737f9f22e1183f4`.
        StreamingModelSpec {
            id: "indic-lekhan-hi".to_string(),
            display_name: "Indic-Lekhan Hindi (Devanagari)".to_string(),
            description: "Streaming Hindi Zipformer RNN-T (joiner-hi, chunk-16 / 320 ms step, INT8).".to_string(),
            repo_id: "Henil1/indic-lekhan".to_string(),
            license: "CC-BY-4.0".to_string(),
            accent_note: "Outputs Devanagari Hindi only (not Hinglish/Latin). For mixed Hindi-English, use Whisper fallback.".to_string(),
            language: "hi".to_string(),
            script: "Devanagari".to_string(),
            attribution: "Model: Henil1/indic-lekhan (CC-BY-4.0). Training datasets: AI4Bharat IndicVoices, Kathbath, and Shrutilipi (CC-BY-4.0).".to_string(),
            strip_tokens: vec![
                "<hi>".to_string(),
                "<ta>".to_string(),
                "<te>".to_string(),
                "<ur>".to_string(),
            ],
            chunk_ms: 320,
            approx_ram_mb: 120,
            total_size_bytes: 28_456_119,
            files: vec![
                StreamingModelFile {
                    role: "encoder".to_string(),
                    filename: "encoder.int8.onnx".to_string(),
                    url: "https://huggingface.co/Henil1/indic-lekhan/resolve/d13a34654cf84f5db266d3e36737f9f22e1183f4/320ms/encoder.int8.onnx".to_string(),
                    size_bytes: 26_601_373,
                    sha256: "b164c1c0a413e48fa20caaefb723295f443e339f220174628765a931dacc89d9".to_string(),
                },
                StreamingModelFile {
                    role: "decoder".to_string(),
                    filename: "decoder.int8.onnx".to_string(),
                    url: "https://huggingface.co/Henil1/indic-lekhan/resolve/d13a34654cf84f5db266d3e36737f9f22e1183f4/320ms/decoder.int8.onnx".to_string(),
                    size_bytes: 1_052_689,
                    sha256: "ffd6830adb9da04c91dfea514a8a5b546ee55dd3b0d61e82cb61ed1966db4100".to_string(),
                },
                StreamingModelFile {
                    role: "joiner".to_string(),
                    filename: "joiner-hi.int8.onnx".to_string(),
                    url: "https://huggingface.co/Henil1/indic-lekhan/resolve/d13a34654cf84f5db266d3e36737f9f22e1183f4/320ms/joiner-hi.int8.onnx".to_string(),
                    size_bytes: 781_479,
                    sha256: "c78586bd1b181b739c68dde3ce1b966176bd56044ab9401a6ebd70eee167d0ed".to_string(),
                },
                StreamingModelFile {
                    role: "tokens".to_string(),
                    filename: "tokens.txt".to_string(),
                    url: "https://huggingface.co/Henil1/indic-lekhan/resolve/d13a34654cf84f5db266d3e36737f9f22e1183f4/320ms/tokens.txt".to_string(),
                    size_bytes: 20_578,
                    sha256: String::new(),
                },
            ],
        },
    ]
});

pub const DEFAULT_STREAMING_MODEL_ID: &str = "zipformer-en-2023-06-26";
pub const HINDI_STREAMING_MODEL_ID: &str = "indic-lekhan-hi";

pub struct StreamingModelManager {
    models_root: PathBuf,
}

impl StreamingModelManager {
    /// Lightweight, runtime-free constructor safe to use and drop on any thread,
    /// including Tokio async workers and the Tauri main thread.
    /// The blocking HTTP client is created lazily only during downloads on a
    /// blocking worker thread.
    pub fn new(app_models_dir: PathBuf) -> Self {
        Self {
            models_root: app_models_dir.join("streaming"),
        }
    }

    fn build_http_client() -> Client {
        Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| Client::new())
    }

    pub fn models_root(&self) -> &Path {
        &self.models_root
    }

    pub fn model_dir(&self, model_id: &str) -> PathBuf {
        self.models_root.join(model_id)
    }

    pub fn spec(model_id: &str) -> Option<StreamingModelSpec> {
        STREAMING_MODELS.iter().find(|m| m.id == model_id).cloned()
    }

    pub fn list_catalog(&self) -> Vec<StreamingModelCatalogItem> {
        STREAMING_MODELS
            .iter()
            .map(|spec| {
                let dir = self.model_dir(&spec.id);
                let mut total_disk = 0u64;
                let mut all_present = true;
                for f in &spec.files {
                    let p = dir.join(&f.filename);
                    match fs::metadata(&p) {
                        Ok(meta) if meta.is_file() && meta.len() > 0 => {
                            total_disk += meta.len();
                        }
                        _ => all_present = false,
                    }
                }
                StreamingModelCatalogItem {
                    id: spec.id.clone(),
                    display_name: spec.display_name.clone(),
                    description: spec.description.clone(),
                    repo_id: spec.repo_id.clone(),
                    license: spec.license.clone(),
                    accent_note: spec.accent_note.clone(),
                    language: spec.language.clone(),
                    script: spec.script.clone(),
                    attribution: spec.attribution.clone(),
                    chunk_ms: spec.chunk_ms,
                    approx_ram_mb: spec.approx_ram_mb,
                    total_size_bytes: spec.total_size_bytes,
                    downloaded: all_present,
                    size_on_disk: if all_present { Some(total_disk) } else { None },
                    checksum_verified_files: spec
                        .files
                        .iter()
                        .filter(|f| !f.sha256.is_empty())
                        .count(),
                }
            })
            .collect()
    }

    pub fn resolve_model_paths(
        &self,
        model_id: &str,
    ) -> Result<ResolvedStreamingModelPaths, String> {
        let spec = Self::spec(model_id).ok_or_else(|| {
            format!(
                "Unsupported streaming model '{}'. Supported: {}.",
                model_id,
                STREAMING_MODELS
                    .iter()
                    .map(|m| m.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        let dir = self.model_dir(model_id);
        let mut encoder = None;
        let mut decoder = None;
        let mut joiner = None;
        let mut tokens = None;

        for f in &spec.files {
            let p = dir.join(&f.filename);
            if !p.is_file() {
                return Err(format!(
                    "Model Not Found: streaming model '{}' missing '{}' at '{}'. Download it first.",
                    model_id,
                    f.filename,
                    dir.display()
                ));
            }
            let len = fs::metadata(&p)
                .map_err(|e| format!("Failed to inspect '{}': {}", p.display(), e))?
                .len();
            if len == 0 {
                return Err(format!(
                    "Streaming model file '{}' is empty (0 bytes). Delete and re-download.",
                    p.display()
                ));
            }
            match f.role.as_str() {
                "encoder" => encoder = Some(p),
                "decoder" => decoder = Some(p),
                "joiner" => joiner = Some(p),
                "tokens" => tokens = Some(p),
                _ => {}
            }
        }

        Ok(ResolvedStreamingModelPaths {
            model_dir: dir,
            encoder: encoder.ok_or("Missing encoder file in model spec")?,
            decoder: decoder.ok_or("Missing decoder file in model spec")?,
            joiner: joiner.ok_or("Missing joiner file in model spec")?,
            tokens: tokens.ok_or("Missing tokens file in model spec")?,
            spec,
        })
    }

    pub fn download_model_with_progress<F>(
        &self,
        model_id: &str,
        cancel_flag: &AtomicBool,
        mut on_progress: F,
    ) -> Result<ResolvedStreamingModelPaths, String>
    where
        F: FnMut(DownloadProgress),
    {
        let spec = Self::spec(model_id)
            .ok_or_else(|| format!("Unsupported streaming model '{}'.", model_id))?;
        let target_dir = self.model_dir(model_id);
        fs::create_dir_all(&target_dir).map_err(|e| {
            format!(
                "Failed to create streaming model directory '{}': {}",
                target_dir.display(),
                e
            )
        })?;

        let total_expected: u64 = spec.files.iter().map(|f| f.size_bytes).sum();
        let mut completed_bytes: u64 = 0;
        let client = Self::build_http_client();

        for file_spec in &spec.files {
            if cancel_flag.load(Ordering::SeqCst) {
                on_progress(DownloadProgress::new(
                    model_id,
                    completed_bytes,
                    Some(total_expected),
                    "cancelled",
                    Some("Download cancelled".to_string()),
                ));
                return Err("Download cancelled".to_string());
            }

            let final_path = target_dir.join(&file_spec.filename);
            let part_path = target_dir.join(format!("{}.part", file_spec.filename));

            // Reuse valid already-downloaded files after confirming size + SHA-256 (when configured).
            if final_path.is_file() {
                if let Ok(meta) = fs::metadata(&final_path) {
                    if meta.len() == file_spec.size_bytes {
                        let ok = if file_spec.sha256.is_empty() {
                            true
                        } else {
                            ModelManager::sha256_file(&final_path)
                                .map(|h| h.eq_ignore_ascii_case(&file_spec.sha256))
                                .unwrap_or(false)
                        };
                        if ok {
                            completed_bytes += meta.len();
                            on_progress(DownloadProgress::new(
                                model_id,
                                completed_bytes,
                                Some(total_expected),
                                "downloading",
                                None,
                            ));
                            continue;
                        }
                    }
                }
            }

            self.download_single_file_with_client(
                &client,
                model_id,
                file_spec,
                &part_path,
                &final_path,
                completed_bytes,
                total_expected,
                cancel_flag,
                &mut on_progress,
            )?;
            completed_bytes += file_spec.size_bytes;
        }

        let resolved = self.resolve_model_paths(model_id)?;
        on_progress(DownloadProgress::new(
            model_id,
            completed_bytes,
            Some(total_expected),
            "completed",
            None,
        ));
        Ok(resolved)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn download_single_file<F>(
        &self,
        model_id: &str,
        file_spec: &StreamingModelFile,
        part_path: &Path,
        final_path: &Path,
        base_bytes: u64,
        total_expected: u64,
        cancel_flag: &AtomicBool,
        on_progress: &mut F,
    ) -> Result<(), String>
    where
        F: FnMut(DownloadProgress),
    {
        let client = Self::build_http_client();
        self.download_single_file_with_client(
            &client,
            model_id,
            file_spec,
            part_path,
            final_path,
            base_bytes,
            total_expected,
            cancel_flag,
            on_progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn download_single_file_with_client<F>(
        &self,
        client: &Client,
        model_id: &str,
        file_spec: &StreamingModelFile,
        part_path: &Path,
        final_path: &Path,
        base_bytes: u64,
        total_expected: u64,
        cancel_flag: &AtomicBool,
        on_progress: &mut F,
    ) -> Result<(), String>
    where
        F: FnMut(DownloadProgress),
    {
        if part_path.exists() {
            let _ = fs::remove_file(part_path);
        }

        let response = client.get(&file_spec.url).send().map_err(|e| {
            let err = format!(
                "Download request failed for '{}': {}",
                file_spec.filename, e
            );
            on_progress(DownloadProgress::new(
                model_id,
                base_bytes,
                Some(total_expected),
                "failed",
                Some(err.clone()),
            ));
            err
        })?;

        let mut response = response.error_for_status().map_err(|e| {
            let err = format!(
                "Download failed with HTTP error for '{}': {}",
                file_spec.filename, e
            );
            on_progress(DownloadProgress::new(
                model_id,
                base_bytes,
                Some(total_expected),
                "failed",
                Some(err.clone()),
            ));
            err
        })?;

        let mut file = File::create(part_path).map_err(|e| {
            let err = format!(
                "Failed to create temporary file '{}': {}",
                part_path.display(),
                e
            );
            on_progress(DownloadProgress::new(
                model_id,
                base_bytes,
                Some(total_expected),
                "failed",
                Some(err.clone()),
            ));
            err
        })?;

        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now();
        let mut last_emit_bytes: u64 = 0;
        let mut buf = vec![0u8; DOWNLOAD_CHUNK_SIZE];

        loop {
            if cancel_flag.load(Ordering::SeqCst) {
                drop(file);
                let _ = fs::remove_file(part_path);
                on_progress(DownloadProgress::new(
                    model_id,
                    base_bytes + downloaded,
                    Some(total_expected),
                    "cancelled",
                    Some("Download cancelled".to_string()),
                ));
                return Err("Download cancelled".to_string());
            }

            let n = match response.read(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    drop(file);
                    let _ = fs::remove_file(part_path);
                    let err = format!("Download interrupted for '{}': {}", file_spec.filename, e);
                    on_progress(DownloadProgress::new(
                        model_id,
                        base_bytes + downloaded,
                        Some(total_expected),
                        "failed",
                        Some(err.clone()),
                    ));
                    return Err(err);
                }
            };
            if n == 0 {
                break;
            }
            if let Err(e) = file.write_all(&buf[..n]) {
                drop(file);
                let _ = fs::remove_file(part_path);
                let err = format!("Disk write failed for '{}': {}", file_spec.filename, e);
                on_progress(DownloadProgress::new(
                    model_id,
                    base_bytes + downloaded,
                    Some(total_expected),
                    "failed",
                    Some(err.clone()),
                ));
                return Err(err);
            }
            downloaded += n as u64;
            if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL
                || downloaded.saturating_sub(last_emit_bytes) >= PROGRESS_EMIT_BYTES
            {
                on_progress(DownloadProgress::new(
                    model_id,
                    base_bytes + downloaded,
                    Some(total_expected),
                    "downloading",
                    None,
                ));
                last_emit = Instant::now();
                last_emit_bytes = downloaded;
            }
        }

        if let Err(e) = file.flush().and_then(|_| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(part_path);
            let err = format!("Failed to flush '{}': {}", file_spec.filename, e);
            on_progress(DownloadProgress::new(
                model_id,
                base_bytes + downloaded,
                Some(total_expected),
                "failed",
                Some(err.clone()),
            ));
            return Err(err);
        }
        drop(file);

        if downloaded == 0 || (file_spec.size_bytes > 0 && downloaded != file_spec.size_bytes) {
            let _ = fs::remove_file(part_path);
            let err = format!(
                "Incomplete download for '{}': received {} of {} bytes.",
                file_spec.filename, downloaded, file_spec.size_bytes
            );
            on_progress(DownloadProgress::new(
                model_id,
                base_bytes + downloaded,
                Some(total_expected),
                "failed",
                Some(err.clone()),
            ));
            return Err(err);
        }

        if !file_spec.sha256.is_empty() {
            let actual = ModelManager::sha256_file(part_path)?;
            if !actual.eq_ignore_ascii_case(&file_spec.sha256) {
                let _ = fs::remove_file(part_path);
                let err = format!(
                    "SHA-256 verification failed for '{}': expected {}, got {}.",
                    file_spec.filename, file_spec.sha256, actual
                );
                on_progress(DownloadProgress::new(
                    model_id,
                    base_bytes + downloaded,
                    Some(total_expected),
                    "failed",
                    Some(err.clone()),
                ));
                return Err(err);
            }
        }

        fs::rename(part_path, final_path).map_err(|e| {
            let _ = fs::remove_file(part_path);
            let err = format!(
                "Failed to finalize '{}' at '{}': {}",
                file_spec.filename,
                final_path.display(),
                e
            );
            on_progress(DownloadProgress::new(
                model_id,
                base_bytes + downloaded,
                Some(total_expected),
                "failed",
                Some(err.clone()),
            ));
            err
        })?;

        Ok(())
    }
}
