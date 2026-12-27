use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use tracing;

use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MODEL_BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";
pub const HINGLISH_SWIFT_MODEL_NAME: &str = "hinglish-swift-q5_1";
pub const HINGLISH_SWIFT_FILENAME: &str = "ggml-hinglish-swift-q5_1.bin";
pub const HINGLISH_SWIFT_URL: &str = "https://huggingface.co/rohitag13/whisper-hindi2Hinglish-swift-GGUF/resolve/c630ccae346b7d84a809c9f758b72b2825d14aae/ggml-hinglish-swift-q5_1.bin";
pub const HINGLISH_SWIFT_SHA256: &str =
    "30ba7b988bb0f7b3e3abc4b8aca1a5028cf56060d2142233d240c10f3d5b070a";
pub const HINGLISH_SWIFT_SIZE_BYTES: u64 = 59_707_625;
const DOWNLOAD_CHUNK_SIZE: usize = 64 * 1024;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(120);
const PROGRESS_EMIT_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub name: String,
    pub url: String,
    pub checksum: String,
    pub size_bytes: Option<u64>,
}

impl ModelInfo {
    pub fn filename(&self) -> String {
        format!("ggml-{}.bin", self.name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCatalogItem {
    pub name: String,
    pub filename: String,
    pub url: String,
    pub approx_size_bytes: Option<u64>,
    pub downloaded: bool,
    pub size_on_disk: Option<u64>,
    pub checksum_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DownloadProgress {
    pub model_name: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percentage: Option<f64>,
    /// One of: "downloading", "completed", "failed", "cancelled"
    pub status: String,
    pub error: Option<String>,
}

impl DownloadProgress {
    pub fn new(
        model_name: &str,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        status: &str,
        error: Option<String>,
    ) -> Self {
        let percentage = match total_bytes {
            Some(total) if total > 0 => {
                Some(((downloaded_bytes as f64 / total as f64) * 100.0).min(100.0))
            }
            _ => None,
        };
        Self {
            model_name: model_name.to_string(),
            downloaded_bytes,
            total_bytes,
            percentage,
            status: status.to_string(),
            error,
        }
    }
}

// Checksums are intentionally left empty until authoritatively verified
// against official whisper.cpp model releases. Verification is skipped when
// empty, preserving the download-and-atomic-rename behavior.
// See: https://github.com/ggerganov/whisper.cpp/blob/master/models/README.md
static KNOWN_MODELS: LazyLock<Vec<ModelInfo>> = LazyLock::new(|| {
    vec![
        ModelInfo {
            name: String::from("base"),
            url: format!("{}/ggml-base.bin", MODEL_BASE_URL),
            checksum: String::new(),
            size_bytes: Some(142_000_000),
        },
        ModelInfo {
            name: String::from("small"),
            url: format!("{}/ggml-small.bin", MODEL_BASE_URL),
            checksum: String::new(),
            size_bytes: Some(490_000_000),
        },
        ModelInfo {
            name: String::from("medium"),
            url: format!("{}/ggml-medium.bin", MODEL_BASE_URL),
            checksum: String::new(),
            size_bytes: Some(1_500_000_000),
        },
        ModelInfo {
            name: String::from(HINGLISH_SWIFT_MODEL_NAME),
            url: String::from(HINGLISH_SWIFT_URL),
            checksum: String::from(HINGLISH_SWIFT_SHA256),
            size_bytes: Some(HINGLISH_SWIFT_SIZE_BYTES),
        },
    ]
});

fn build_http_client() -> Client {
    tracing::debug!("Building HTTP client for model download");

    Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| Client::new())
}

pub struct ModelManager {
    base_path: PathBuf,
    client: Client,
}

impl ModelManager {
    pub fn new(base_path: PathBuf) -> Self {
        Self {
            base_path,
            client: build_http_client(),
        }
    }

    pub fn base_path(&self) -> &Path {
        &self.base_path
    }

    pub fn list_available_models(&self) -> Vec<String> {
        KNOWN_MODELS.iter().map(|m| m.name.clone()).collect()
    }

    pub fn list_catalog(&self) -> Vec<ModelCatalogItem> {
        KNOWN_MODELS
            .iter()
            .map(|m| {
                let path = self.model_path(&m.name);
                let size_on_disk = fs::metadata(&path)
                    .ok()
                    .filter(|meta| meta.is_file() && meta.len() > 0)
                    .map(|meta| meta.len());
                ModelCatalogItem {
                    name: m.name.clone(),
                    filename: m.filename(),
                    url: m.url.clone(),
                    approx_size_bytes: m.size_bytes,
                    downloaded: size_on_disk.is_some(),
                    size_on_disk,
                    checksum_available: !m.checksum.trim().is_empty(),
                }
            })
            .collect()
    }

    pub fn model_info(&self, name: &str) -> Option<ModelInfo> {
        KNOWN_MODELS.iter().find(|m| m.name == name).cloned()
    }

    pub fn model_path(&self, name: &str) -> PathBuf {
        self.base_path.join(format!("ggml-{}.bin", name))
    }

    pub fn part_path(&self, name: &str) -> PathBuf {
        self.base_path.join(format!("ggml-{}.bin.part", name))
    }

    pub fn is_model_present(&self, name: &str) -> bool {
        let path = self.model_path(name);
        path.is_file() && fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false)
    }

    pub fn cleanup_part_file(&self, name: &str) {
        let part = self.part_path(name);
        if part.exists() {
            let _ = fs::remove_file(&part);
        }
    }

    pub fn validate_model_file(&self, name: &str) -> Result<PathBuf, String> {
        let info = self.model_info(name).ok_or_else(|| {
            let supported = self.list_available_models().join(", ");
            format!(
                "Unsupported Whisper model '{}'. Supported models: {}.",
                name, supported
            )
        })?;

        let path = self.model_path(name);
        if !path.exists() {
            return Err(format!(
                "Model Not Found: '{}' expected at '{}' ({}). Download the model before starting transcription.",
                name,
                path.display(),
                info.filename()
            ));
        }
        if !path.is_file() {
            return Err(format!(
                "Model Not Found: '{}' at '{}' is not a regular file.",
                name,
                path.display()
            ));
        }
        let len = fs::metadata(&path)
            .map_err(|e| format!("Failed to inspect model file '{}': {}", path.display(), e))?
            .len();
        if len == 0 {
            return Err(format!(
                "Model file '{}' at '{}' is empty (0 bytes).",
                info.filename(),
                path.display()
            ));
        }

        if !info.checksum.trim().is_empty() {
            if let Err(err) = self.verify_checksum(&path, &info.checksum) {
                return Err(format!(
                    "Model file '{}' at '{}' failed integrity verification ({}). Re-download the model to restore it.",
                    info.filename(),
                    path.display(),
                    err
                ));
            }
        }

        Ok(path)
    }

    /// Computes SHA-256 using a fixed 64 KiB streaming buffer so verifying
    /// multi-hundred-MB / 1.5 GB models does not allocate the entire file in RAM.
    pub fn sha256_file(path: &Path) -> Result<String, String> {
        let mut file = File::open(path).map_err(|e| format!("Failed to open model file: {}", e))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; DOWNLOAD_CHUNK_SIZE];
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| format!("Failed to read model file: {}", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(format!("{:x}", hasher.finalize()))
    }

    pub fn verify_checksum(&self, path: &Path, expected_checksum: &str) -> Result<(), String> {
        let expected = expected_checksum.trim().to_ascii_lowercase();
        if expected.is_empty() {
            tracing::info!(
                path = %path.display(),
                "Checksum verification unavailable (no authoritative upstream checksum configured)"
            );
            return Ok(());
        }
        let hash = Self::sha256_file(path)?;
        if hash != expected {
            tracing::error!(path = %path.display(), expected = %expected, actual = %hash, "Checksum mismatch");
            return Err(format!(
                "Checksum mismatch: expected {}, got {}",
                expected, hash
            ));
        }
        tracing::info!(path = %path.display(), "Checksum verified successfully");
        Ok(())
    }

    pub fn download_model_with_progress<F>(
        &self,
        model_name: &str,
        cancel_flag: &AtomicBool,
        mut on_progress: F,
    ) -> Result<PathBuf, String>
    where
        F: FnMut(DownloadProgress),
    {
        let info = self.model_info(model_name).ok_or_else(|| {
            let supported = self.list_available_models().join(", ");
            format!(
                "Unsupported Whisper model '{}'. Supported models: {}.",
                model_name, supported
            )
        })?;

        let model_path = self.model_path(model_name);
        let part_path = self.part_path(model_name);

        // Never overwrite an existing valid model unnecessarily, but reject
        // corrupted local copies whenever an authoritative SHA-256 is configured.
        if self.is_model_present(model_name) {
            if !info.checksum.trim().is_empty() {
                if let Err(err) = self.verify_checksum(&model_path, &info.checksum) {
                    let msg = format!(
                        "Existing model file '{}' failed integrity verification ({}). Remove or replace the corrupted file before retrying download.",
                        info.filename(),
                        err
                    );
                    on_progress(DownloadProgress::new(
                        model_name,
                        0,
                        info.size_bytes,
                        "failed",
                        Some(msg.clone()),
                    ));
                    return Err(msg);
                }
            }
            let existing_size = fs::metadata(&model_path).map(|m| m.len()).unwrap_or(0);
            on_progress(DownloadProgress::new(
                model_name,
                existing_size,
                Some(existing_size),
                "completed",
                None,
            ));
            return Ok(model_path);
        }

        self.download_from_url_to_paths(
            model_name,
            &info.url,
            &info.checksum,
            &part_path,
            &model_path,
            cancel_flag,
            on_progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn download_from_url_to_paths<F>(
        &self,
        model_name: &str,
        url: &str,
        expected_checksum: &str,
        part_path: &Path,
        final_path: &Path,
        cancel_flag: &AtomicBool,
        mut on_progress: F,
    ) -> Result<PathBuf, String>
    where
        F: FnMut(DownloadProgress),
    {
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = fs::remove_file(part_path);
            on_progress(DownloadProgress::new(
                model_name,
                0,
                None,
                "cancelled",
                Some("Download cancelled".to_string()),
            ));
            return Err("Download cancelled".to_string());
        }

        if let Some(parent) = final_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                let err = format!(
                    "Failed to create models directory '{}': {}",
                    parent.display(),
                    e
                );
                on_progress(DownloadProgress::new(
                    model_name,
                    0,
                    None,
                    "failed",
                    Some(err.clone()),
                ));
                err
            })?;
        }

        // Remove any stale partial file from a previous interrupted run.
        if part_path.exists() {
            let _ = fs::remove_file(part_path);
        }

        let response = self.client.get(url).send().map_err(|e| {
            let err = format!("Download request failed: {}", e);
            on_progress(DownloadProgress::new(
                model_name,
                0,
                None,
                "failed",
                Some(err.clone()),
            ));
            err
        })?;

        let mut response = response.error_for_status().map_err(|e| {
            let err = format!("Download failed with HTTP error: {}", e);
            on_progress(DownloadProgress::new(
                model_name,
                0,
                None,
                "failed",
                Some(err.clone()),
            ));
            err
        })?;

        let total_bytes = response.content_length();
        on_progress(DownloadProgress::new(
            model_name,
            0,
            total_bytes,
            "downloading",
            None,
        ));

        let mut file = File::create(part_path).map_err(|e| {
            let err = format!(
                "Failed to create temporary file '{}': {}",
                part_path.display(),
                e
            );
            on_progress(DownloadProgress::new(
                model_name,
                0,
                total_bytes,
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
                    model_name,
                    downloaded,
                    total_bytes,
                    "cancelled",
                    Some("Download cancelled".to_string()),
                ));
                return Err("Download cancelled".to_string());
            }

            let read_bytes = match response.read(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    drop(file);
                    let _ = fs::remove_file(part_path);
                    let err = format!("Download interrupted: {}", e);
                    on_progress(DownloadProgress::new(
                        model_name,
                        downloaded,
                        total_bytes,
                        "failed",
                        Some(err.clone()),
                    ));
                    return Err(err);
                }
            };

            if read_bytes == 0 {
                break;
            }

            if let Err(e) = file.write_all(&buf[..read_bytes]) {
                drop(file);
                let _ = fs::remove_file(part_path);
                let err = format!("Disk write failed while saving model: {}", e);
                on_progress(DownloadProgress::new(
                    model_name,
                    downloaded,
                    total_bytes,
                    "failed",
                    Some(err.clone()),
                ));
                return Err(err);
            }

            downloaded += read_bytes as u64;

            if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL
                || downloaded.saturating_sub(last_emit_bytes) >= PROGRESS_EMIT_BYTES
            {
                on_progress(DownloadProgress::new(
                    model_name,
                    downloaded,
                    total_bytes,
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
            let err = format!("Failed to flush downloaded model to disk: {}", e);
            on_progress(DownloadProgress::new(
                model_name,
                downloaded,
                total_bytes,
                "failed",
                Some(err.clone()),
            ));
            return Err(err);
        }
        drop(file);

        if downloaded == 0 {
            let _ = fs::remove_file(part_path);
            let err = "Downloaded model file is empty (0 bytes).".to_string();
            on_progress(DownloadProgress::new(
                model_name,
                0,
                total_bytes,
                "failed",
                Some(err.clone()),
            ));
            return Err(err);
        }

        if let Some(expected) = total_bytes {
            if downloaded != expected {
                let _ = fs::remove_file(part_path);
                let err = format!(
                    "Incomplete download: received {} of {} bytes.",
                    downloaded, expected
                );
                on_progress(DownloadProgress::new(
                    model_name,
                    downloaded,
                    total_bytes,
                    "failed",
                    Some(err.clone()),
                ));
                return Err(err);
            }
        }

        if let Err(e) = self.verify_checksum(part_path, expected_checksum) {
            let _ = fs::remove_file(part_path);
            on_progress(DownloadProgress::new(
                model_name,
                downloaded,
                total_bytes,
                "failed",
                Some(e.clone()),
            ));
            return Err(e);
        }

        if cancel_flag.load(Ordering::SeqCst) {
            let _ = fs::remove_file(part_path);
            on_progress(DownloadProgress::new(
                model_name,
                downloaded,
                total_bytes,
                "cancelled",
                Some("Download cancelled".to_string()),
            ));
            return Err("Download cancelled".to_string());
        }

        fs::rename(part_path, final_path).map_err(|e| {
            let _ = fs::remove_file(part_path);
            let err = format!(
                "Failed to finalize model file at '{}': {}",
                final_path.display(),
                e
            );
            on_progress(DownloadProgress::new(
                model_name,
                downloaded,
                total_bytes,
                "failed",
                Some(err.clone()),
            ));
            err
        })?;

        on_progress(DownloadProgress::new(
            model_name,
            downloaded,
            Some(downloaded),
            "completed",
            None,
        ));

        Ok(final_path.to_path_buf())
    }

    pub fn download_model(
        &self,
        model_name: &str,
        on_progress: Option<fn(u64, u64)>,
    ) -> Result<(), String> {
        let cancel_flag = AtomicBool::new(false);
        self.download_model_with_progress(model_name, &cancel_flag, |progress| {
            if let Some(cb) = on_progress {
                cb(progress.downloaded_bytes, progress.total_bytes.unwrap_or(0));
            }
        })?;
        Ok(())
    }
}
