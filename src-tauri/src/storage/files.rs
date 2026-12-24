use serde::Serialize;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Writes JSON atomically via a sibling temp file + `sync_all` + rename so
/// crashes or concurrent readers never observe truncated or half-written data.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("Invalid storage path (no parent): {}", path.display()))?;
    fs::create_dir_all(parent).map_err(|e| {
        format!(
            "Failed to create storage directory '{}': {}",
            parent.display(),
            e
        )
    })?;

    let payload = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("Failed to serialize storage data: {}", e))?;

    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("data.json");
    let temp_path = parent.join(format!("{}.tmp.{}.{}", file_name, std::process::id(), seq));

    let write_res = (|| -> Result<(), String> {
        let mut file = File::create(&temp_path).map_err(|e| {
            format!(
                "Failed to create temp file '{}': {}",
                temp_path.display(),
                e
            )
        })?;
        file.write_all(&payload)
            .map_err(|e| format!("Failed to write temp file '{}': {}", temp_path.display(), e))?;
        file.sync_all()
            .map_err(|e| format!("Failed to sync temp file '{}': {}", temp_path.display(), e))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(format!(
            "Failed to atomically replace '{}': {}",
            path.display(),
            err
        ));
    }

    Ok(())
}

/// Preserves a corrupted JSON file beside its original location instead of
/// silently destroying user data, returning the backup path if created.
pub fn backup_corrupted_file(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("data.json");
    let backup = path
        .parent()?
        .join(format!("{}.corrupt.{}.bak", file_name, now_epoch_ms()));
    match fs::rename(path, &backup) {
        Ok(()) => Some(backup),
        Err(err) => {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "Failed to back up corrupted storage file"
            );
            None
        }
    }
}
