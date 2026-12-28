use crate::intelligence::ProviderId;
use serde::{Deserialize, Serialize};
use std::fmt;

pub const LEGACY_CREDENTIAL_SERVICE_PREFIX: &str = "com.aidesktop.copilot/provider";
pub const CREDENTIAL_SERVICE_PREFIX: &str = "app.veilcopilot.desktop/provider";
pub const MAX_CREDENTIAL_BYTES: usize = 2560; // Win32 CRED_MAX_CREDENTIAL_BLOB_SIZE

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialStatus {
    pub provider: ProviderId,
    pub has_key: bool,
    pub storage_backend: String,
    pub available: bool,
    pub message: Option<String>,
}

/// Wrapper around a retrieved secret so `Debug` output never exposes plaintext.
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn into_string(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        zeroize_bytes(unsafe { self.0.as_bytes_mut() });
        self.0.clear();
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

pub fn zeroize_bytes(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    InvalidInput(String),
    Unavailable(String),
    OsError { code: Option<i32>, message: String },
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialError::InvalidInput(msg) => write!(f, "Invalid credential input: {}", msg),
            CredentialError::Unavailable(msg) => {
                write!(f, "Windows Credential Manager is unavailable: {}", msg)
            }
            CredentialError::OsError { code, message } => match code {
                Some(c) => write!(f, "Credential storage error ({}): {}", c, message),
                None => write!(f, "Credential storage error: {}", message),
            },
        }
    }
}

impl std::error::Error for CredentialError {}

pub fn credential_target_name(provider: ProviderId) -> String {
    format!("{}/{}", CREDENTIAL_SERVICE_PREFIX, provider)
}

pub fn validate_api_key(raw: &str) -> Result<String, CredentialError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CredentialError::InvalidInput(
            "API key must not be empty.".to_string(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(CredentialError::InvalidInput(
            "API key contains invalid control characters.".to_string(),
        ));
    }
    if trimmed.len() > MAX_CREDENTIAL_BYTES {
        return Err(CredentialError::InvalidInput(format!(
            "API key exceeds Windows Credential Manager maximum size ({} bytes).",
            MAX_CREDENTIAL_BYTES
        )));
    }
    Ok(trimmed.to_string())
}

/// Abstract credential store so unit tests can exercise credential workflows
/// without mutating the developer's Windows Credential Manager vault.
pub trait CredentialStore: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn is_available(&self) -> bool;

    fn set_api_key(&self, provider: ProviderId, key: &str) -> Result<(), CredentialError> {
        let validated = validate_api_key(key)?;
        self.set_target(&credential_target_name(provider), &validated)
    }

    fn get_api_key(&self, provider: ProviderId) -> Result<Option<SecretString>, CredentialError> {
        self.get_target(&credential_target_name(provider))
    }

    fn delete_api_key(&self, provider: ProviderId) -> Result<bool, CredentialError> {
        self.delete_target(&credential_target_name(provider))
    }

    fn has_api_key(&self, provider: ProviderId) -> Result<bool, CredentialError> {
        Ok(self.get_api_key(provider)?.is_some())
    }

    fn status(&self, provider: ProviderId) -> CredentialStatus {
        if !self.is_available() {
            return CredentialStatus {
                provider,
                has_key: false,
                storage_backend: self.backend_name().to_string(),
                available: false,
                message: Some("Windows Credential Manager is unavailable.".to_string()),
            };
        }
        match self.has_api_key(provider) {
            Ok(has_key) => CredentialStatus {
                provider,
                has_key,
                storage_backend: self.backend_name().to_string(),
                available: true,
                message: None,
            },
            Err(err) => CredentialStatus {
                provider,
                has_key: false,
                storage_backend: self.backend_name().to_string(),
                available: false,
                message: Some(err.to_string()),
            },
        }
    }

    fn set_target(&self, target: &str, secret: &str) -> Result<(), CredentialError>;
    fn get_target(&self, target: &str) -> Result<Option<SecretString>, CredentialError>;
    fn delete_target(&self, target: &str) -> Result<bool, CredentialError>;
}

/// Native Windows Credential Manager implementation backed by Win32 `advapi32`
/// (`CredWriteW`, `CredReadW`, `CredDeleteW`, `CredFree`).
/// Stores generic per-user credentials encrypted by Windows DPAPI with
/// `CRED_PERSIST_LOCAL_MACHINE`. Never falls back to plaintext storage.
#[cfg(target_os = "windows")]
pub struct WindowsCredentialStore;

#[cfg(target_os = "windows")]
impl WindowsCredentialStore {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(target_os = "windows")]
impl Default for WindowsCredentialStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::{CredentialError, SecretString, zeroize_bytes};
    use std::ffi::c_void;
    use std::io;
    use std::ptr;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
    const ERROR_NOT_FOUND: i32 = 1168;
    const ERROR_NO_SUCH_LOGON_SESSION: i32 = 1312;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    struct CredentialW {
        flags: u32,
        cred_type: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FileTime,
        credential_blob_size: u32,
        credential_blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;
        fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            flags: u32,
            credential: *mut *mut CredentialW,
        ) -> i32;
        fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut c_void);
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn map_os_error(action: &str) -> CredentialError {
        let err = io::Error::last_os_error();
        let code = err.raw_os_error();
        if code == Some(ERROR_NO_SUCH_LOGON_SESSION) {
            return CredentialError::Unavailable(
                "No interactive Windows logon session is available for Credential Manager."
                    .to_string(),
            );
        }
        CredentialError::OsError {
            code,
            message: format!("Failed to {}: {}", action, err),
        }
    }

    pub fn write_generic(target: &str, secret: &str) -> Result<(), CredentialError> {
        let mut target_w = to_wide_null(target);
        let mut user_w = to_wide_null("ai-desktop-copilot");
        let mut blob = secret.as_bytes().to_vec();

        let cred = CredentialW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: target_w.as_mut_ptr(),
            comment: ptr::null_mut(),
            last_written: FileTime {
                dw_low_date_time: 0,
                dw_high_date_time: 0,
            },
            credential_blob_size: blob.len() as u32,
            credential_blob: blob.as_mut_ptr(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: ptr::null_mut(),
            target_alias: ptr::null_mut(),
            user_name: user_w.as_mut_ptr(),
        };

        let ok = unsafe { CredWriteW(&cred, 0) };
        zeroize_bytes(&mut blob);

        if ok == 0 {
            Err(map_os_error("store credential"))
        } else {
            Ok(())
        }
    }

    pub fn read_generic(target: &str) -> Result<Option<SecretString>, CredentialError> {
        let target_w = to_wide_null(target);
        let mut out_ptr: *mut CredentialW = ptr::null_mut();

        let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut out_ptr) };
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NOT_FOUND) {
                return Ok(None);
            }
            return Err(map_os_error("read credential"));
        }

        if out_ptr.is_null() {
            return Ok(None);
        }

        let result = unsafe {
            let cred = &*out_ptr;
            if cred.credential_blob.is_null() || cred.credential_blob_size == 0 {
                Ok(None)
            } else {
                let slice = std::slice::from_raw_parts(
                    cred.credential_blob,
                    cred.credential_blob_size as usize,
                );
                let copied = slice.to_vec();
                match String::from_utf8(copied) {
                    Ok(s) => Ok(Some(SecretString::new(s))),
                    Err(err) => {
                        let mut bad = err.into_bytes();
                        zeroize_bytes(&mut bad);
                        Err(CredentialError::OsError {
                            code: None,
                            message: "Stored credential is not valid UTF-8.".to_string(),
                        })
                    }
                }
            }
        };

        unsafe { CredFree(out_ptr.cast::<c_void>()) };
        result
    }

    pub fn delete_generic(target: &str) -> Result<bool, CredentialError> {
        let target_w = to_wide_null(target);
        let ok = unsafe { CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NOT_FOUND) {
                return Ok(false);
            }
            Err(map_os_error("delete credential"))
        } else {
            Ok(true)
        }
    }
}

#[cfg(target_os = "windows")]
impl CredentialStore for WindowsCredentialStore {
    fn backend_name(&self) -> &'static str {
        "Windows Credential Manager"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn set_target(&self, target: &str, secret: &str) -> Result<(), CredentialError> {
        win32::write_generic(target, secret)
    }

    fn get_target(&self, target: &str) -> Result<Option<SecretString>, CredentialError> {
        win32::read_generic(target)
    }

    fn delete_target(&self, target: &str) -> Result<bool, CredentialError> {
        win32::delete_generic(target)
    }
}

#[cfg(not(target_os = "windows"))]
pub struct WindowsCredentialStore;

#[cfg(not(target_os = "windows"))]
impl WindowsCredentialStore {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(not(target_os = "windows"))]
impl Default for WindowsCredentialStore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_os = "windows"))]
impl CredentialStore for WindowsCredentialStore {
    fn backend_name(&self) -> &'static str {
        "Windows Credential Manager"
    }

    fn is_available(&self) -> bool {
        false
    }

    fn set_target(&self, _target: &str, _secret: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable(
            "Only supported on Windows.".to_string(),
        ))
    }

    fn get_target(&self, _target: &str) -> Result<Option<SecretString>, CredentialError> {
        Err(CredentialError::Unavailable(
            "Only supported on Windows.".to_string(),
        ))
    }

    fn delete_target(&self, _target: &str) -> Result<bool, CredentialError> {
        Err(CredentialError::Unavailable(
            "Only supported on Windows.".to_string(),
        ))
    }
}
