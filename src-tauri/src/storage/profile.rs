use super::document_parser::{
    DocumentFileType, ExtractionStatus, extract_document_text, normalize_extracted_text,
};
use super::files::{backup_corrupted_file, now_epoch_ms, write_json_atomic};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub const PROFILE_SCHEMA_VERSION: u32 = 1;
pub const PROFILE_DIR_NAME: &str = "profile";
pub const PROFILE_FILE_NAME: &str = "profile.json";
pub const DOCUMENTS_DIR_NAME: &str = "documents";
pub const EXTRACTED_DIR_NAME: &str = "extracted";

pub const DEFAULT_CONTEXT_BUDGET_CHARS: usize = 12_000;
pub const MIN_CONTEXT_BUDGET_CHARS: usize = 1_000;
pub const MAX_CONTEXT_BUDGET_CHARS: usize = 32_000;

static DOC_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_id(prefix: &str) -> String {
    let seq = DOC_ID_COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("{}-{}-{}", prefix, now_epoch_ms(), seq)
}

/// Sanitizes an untrusted filename into a safe ASCII basename with no path separators or traversal.
pub fn sanitize_file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("document").trim();
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
        .take(80)
        .collect();
    let collapsed = cleaned.trim().replace("..", "_").replace(' ', "_");
    if collapsed.is_empty() || collapsed == "." || collapsed == "_" {
        "document".to_string()
    } else {
        collapsed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersonalBackground {
    pub full_name: String,
    pub headline: String,
    pub summary: String,
    pub skills: String,
    pub education: String,
    pub experience: String,
    pub projects: String,
}

impl Default for PersonalBackground {
    fn default() -> Self {
        Self {
            full_name: String::new(),
            headline: String::new(),
            summary: String::new(),
            skills: String::new(),
            education: String::new(),
            experience: String::new(),
            projects: String::new(),
        }
    }
}

impl PersonalBackground {
    pub fn is_empty(&self) -> bool {
        self.full_name.trim().is_empty()
            && self.headline.trim().is_empty()
            && self.summary.trim().is_empty()
            && self.skills.trim().is_empty()
            && self.education.trim().is_empty()
            && self.experience.trim().is_empty()
            && self.projects.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomInstructions {
    pub preferred_language: String,
    pub response_style: String,
    pub response_length: String,
    pub interview_style: String,
    pub priorities: String,
    pub additional_instructions: String,
}

impl Default for CustomInstructions {
    fn default() -> Self {
        Self {
            preferred_language: String::new(),
            response_style: String::new(),
            response_length: String::new(),
            interview_style: String::new(),
            priorities: String::new(),
            additional_instructions: String::new(),
        }
    }
}

impl CustomInstructions {
    pub fn is_empty(&self) -> bool {
        self.preferred_language.trim().is_empty()
            && self.response_style.trim().is_empty()
            && self.response_length.trim().is_empty()
            && self.interview_style.trim().is_empty()
            && self.priorities.trim().is_empty()
            && self.additional_instructions.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentSource {
    Upload,
    Manual,
}

/// Compact metadata stored in `profile.json`. Raw document bytes live under
/// `profile/documents/` and extracted/edited text lives under `profile/extracted/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentRecord {
    pub id: String,
    pub original_file_name: String,
    pub stored_file_name: Option<String>,
    pub file_type: Option<DocumentFileType>,
    pub file_size_bytes: usize,
    pub source: DocumentSource,
    pub extraction_status: ExtractionStatus,
    pub extraction_error: Option<String>,
    pub extracted_text_file: Option<String>,
    pub content_text_file: Option<String>,
    pub char_count: usize,
    pub uploaded_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobDescription {
    pub enabled: bool,
    pub company_name: String,
    pub role_title: String,
    pub document: Option<DocumentRecord>,
}

impl Default for JobDescription {
    fn default() -> Self {
        Self {
            enabled: true,
            company_name: String::new(),
            role_title: String::new(),
            document: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeEntry {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub source: DocumentSource,
    pub document: Option<DocumentRecord>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileData {
    pub version: u32,
    pub enabled: bool,
    pub context_budget_chars: usize,
    pub background: PersonalBackground,
    pub resume: Option<DocumentRecord>,
    pub job_description: JobDescription,
    pub instructions: CustomInstructions,
    pub knowledge: Vec<KnowledgeEntry>,
}

impl Default for ProfileData {
    fn default() -> Self {
        Self {
            version: PROFILE_SCHEMA_VERSION,
            enabled: true,
            context_budget_chars: DEFAULT_CONTEXT_BUDGET_CHARS,
            background: PersonalBackground::default(),
            resume: None,
            job_description: JobDescription::default(),
            instructions: CustomInstructions::default(),
            knowledge: Vec::new(),
        }
    }
}

impl ProfileData {
    pub fn sanitized(mut self) -> Self {
        self.version = PROFILE_SCHEMA_VERSION;
        self.context_budget_chars = self
            .context_budget_chars
            .clamp(MIN_CONTEXT_BUDGET_CHARS, MAX_CONTEXT_BUDGET_CHARS);
        self
    }
}

/// View returned to the frontend (includes loaded text content alongside metadata).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentView {
    pub record: DocumentRecord,
    pub text: String,
    pub extracted_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobDescriptionView {
    pub enabled: bool,
    pub company_name: String,
    pub role_title: String,
    pub document: Option<DocumentView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeEntryView {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub source: DocumentSource,
    pub document: Option<DocumentView>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileView {
    pub version: u32,
    pub enabled: bool,
    pub context_budget_chars: usize,
    pub background: PersonalBackground,
    pub resume: Option<DocumentView>,
    pub job_description: JobDescriptionView,
    pub instructions: CustomInstructions,
    pub knowledge: Vec<KnowledgeEntryView>,
    pub active_sections: Vec<String>,
    pub recovered_from_corruption: bool,
    pub warning: Option<String>,
}

/// Loaded text snapshot used by `ProfileContextBuilder` without holding locks.
#[derive(Debug, Clone)]
pub struct LoadedProfileSnapshot {
    pub enabled: bool,
    pub context_budget_chars: usize,
    pub background: PersonalBackground,
    pub resume_file_name: Option<String>,
    pub resume_text: String,
    pub job_description_enabled: bool,
    pub company_name: String,
    pub role_title: String,
    pub job_description_text: String,
    pub instructions: CustomInstructions,
    pub knowledge: Vec<LoadedKnowledgeItem>,
}

#[derive(Debug, Clone)]
pub struct LoadedKnowledgeItem {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub text: String,
    pub updated_at_ms: u64,
}

pub struct ProfileStore {
    profile_dir: PathBuf,
    profile_path: PathBuf,
    docs_dir: PathBuf,
    extracted_dir: PathBuf,
    lock: Mutex<()>,
}

impl ProfileStore {
    pub fn new(storage_dir: PathBuf) -> Self {
        let profile_dir = storage_dir.join(PROFILE_DIR_NAME);
        let profile_path = profile_dir.join(PROFILE_FILE_NAME);
        let docs_dir = profile_dir.join(DOCUMENTS_DIR_NAME);
        let extracted_dir = profile_dir.join(EXTRACTED_DIR_NAME);
        Self {
            profile_dir,
            profile_path,
            docs_dir,
            extracted_dir,
            lock: Mutex::new(()),
        }
    }

    pub fn profile_path(&self) -> &Path {
        &self.profile_path
    }

    pub fn docs_dir(&self) -> &Path {
        &self.docs_dir
    }

    fn ensure_dirs(&self) -> Result<(), String> {
        fs::create_dir_all(&self.profile_dir).map_err(|e| {
            format!(
                "Failed to create profile directory '{}': {}",
                self.profile_dir.display(),
                e
            )
        })?;
        fs::create_dir_all(&self.docs_dir).map_err(|e| {
            format!(
                "Failed to create documents directory '{}': {}",
                self.docs_dir.display(),
                e
            )
        })?;
        fs::create_dir_all(&self.extracted_dir).map_err(|e| {
            format!(
                "Failed to create extracted text directory '{}': {}",
                self.extracted_dir.display(),
                e
            )
        })?;
        Ok(())
    }

    /// Resolves a stored filename strictly inside `base_dir`, blocking traversal attempts.
    fn safe_child_path(base_dir: &Path, stored_name: &str) -> Result<PathBuf, String> {
        let trimmed = stored_name.trim();
        if trimmed.is_empty()
            || trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains("..")
            || trimmed.starts_with('.')
        {
            return Err("Invalid stored filename (path traversal rejected).".to_string());
        }
        Ok(base_dir.join(trimmed))
    }

    fn write_text_atomic(path: &Path, text: &str) -> Result<(), String> {
        let parent = path.parent().ok_or("Invalid text storage path.")?;
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create dir: {}", e))?;
        let tmp = parent.join(format!(
            "{}.tmp.{}.{}",
            path.file_name().and_then(|s| s.to_str()).unwrap_or("doc"),
            std::process::id(),
            now_epoch_ms()
        ));
        if let Err(err) = fs::write(&tmp, text.as_bytes()) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("Failed to write text file: {}", err));
        }
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("Failed to replace text file: {}", err));
        }
        Ok(())
    }

    fn read_text_file(&self, file_name: &Option<String>) -> String {
        let Some(name) = file_name else {
            return String::new();
        };
        let Ok(path) = Self::safe_child_path(&self.extracted_dir, name) else {
            return String::new();
        };
        fs::read_to_string(path).unwrap_or_default()
    }

    fn remove_doc_files(&self, record: &DocumentRecord) {
        if let Some(ref stored) = record.stored_file_name {
            if let Ok(p) = Self::safe_child_path(&self.docs_dir, stored) {
                let _ = fs::remove_file(p);
            }
        }
        if let Some(ref ext) = record.extracted_text_file {
            if let Ok(p) = Self::safe_child_path(&self.extracted_dir, ext) {
                let _ = fs::remove_file(p);
            }
        }
        if let Some(ref content) = record.content_text_file {
            if let Ok(p) = Self::safe_child_path(&self.extracted_dir, content) {
                let _ = fs::remove_file(p);
            }
        }
    }

    fn load_data_locked(&self) -> (ProfileData, bool, Option<String>) {
        if !self.profile_path.exists() {
            return (ProfileData::default(), false, None);
        }
        let raw = match fs::read_to_string(&self.profile_path) {
            Ok(s) => s,
            Err(err) => {
                let msg = format!("Failed to read profile.json: {}. Using defaults.", err);
                tracing::warn!(error = %err, "Failed to read profile.json");
                return (ProfileData::default(), true, Some(msg));
            }
        };
        match serde_json::from_str::<ProfileData>(&raw) {
            Ok(data) => (data.sanitized(), false, None),
            Err(err) => {
                let backup = backup_corrupted_file(&self.profile_path);
                let defaults = ProfileData::default();
                let _ = write_json_atomic(&self.profile_path, &defaults);
                let msg = match backup {
                    Some(bak) => format!(
                        "Profile file was corrupted ({}) and backed up to {}. Defaults restored.",
                        err,
                        bak.file_name().and_then(|s| s.to_str()).unwrap_or("backup")
                    ),
                    None => format!("Profile file was corrupted ({}). Defaults restored.", err),
                };
                tracing::warn!(warning = %msg, "Recovered corrupted profile.json");
                (defaults, true, Some(msg))
            }
        }
    }

    fn save_data_locked(&self, data: &ProfileData) -> Result<(), String> {
        self.ensure_dirs()?;
        write_json_atomic(&self.profile_path, data)
    }

    fn to_document_view(&self, record: &DocumentRecord) -> DocumentView {
        let extracted = self.read_text_file(&record.extracted_text_file);
        let edited = self.read_text_file(&record.content_text_file);
        let text = if !edited.is_empty() {
            edited
        } else {
            extracted.clone()
        };
        DocumentView {
            record: record.clone(),
            text,
            extracted_text: extracted,
        }
    }

    fn active_sections_for(&self, data: &ProfileData) -> Vec<String> {
        if !data.enabled {
            return Vec::new();
        }
        let mut sections = Vec::new();
        if !data.instructions.is_empty() {
            sections.push("Custom Instructions".to_string());
        }
        if data.job_description.enabled {
            let jd_text = data
                .job_description
                .document
                .as_ref()
                .map(|r| self.to_document_view(r).text)
                .unwrap_or_default();
            if !data.job_description.company_name.trim().is_empty()
                || !data.job_description.role_title.trim().is_empty()
                || !jd_text.trim().is_empty()
            {
                sections.push("Job Description".to_string());
            }
        }
        if !data.background.is_empty() {
            sections.push("Background".to_string());
        }
        if let Some(ref resume) = data.resume {
            if !self.to_document_view(resume).text.trim().is_empty() {
                sections.push("Resume".to_string());
            }
        }
        let enabled_notes = data
            .knowledge
            .iter()
            .filter(|k| {
                k.enabled
                    && k.document
                        .as_ref()
                        .is_some_and(|r| !self.to_document_view(r).text.trim().is_empty())
            })
            .count();
        if enabled_notes > 0 {
            sections.push(format!(
                "{} Knowledge {}",
                enabled_notes,
                if enabled_notes == 1 {
                    "Entry"
                } else {
                    "Entries"
                }
            ));
        }
        sections
    }

    fn build_view_locked(
        &self,
        data: &ProfileData,
        recovered: bool,
        warning: Option<String>,
    ) -> ProfileView {
        let active_sections = self.active_sections_for(data);
        ProfileView {
            version: data.version,
            enabled: data.enabled,
            context_budget_chars: data.context_budget_chars,
            background: data.background.clone(),
            resume: data.resume.as_ref().map(|r| self.to_document_view(r)),
            job_description: JobDescriptionView {
                enabled: data.job_description.enabled,
                company_name: data.job_description.company_name.clone(),
                role_title: data.job_description.role_title.clone(),
                document: data
                    .job_description
                    .document
                    .as_ref()
                    .map(|r| self.to_document_view(r)),
            },
            instructions: data.instructions.clone(),
            knowledge: data
                .knowledge
                .iter()
                .map(|k| KnowledgeEntryView {
                    id: k.id.clone(),
                    title: k.title.clone(),
                    enabled: k.enabled,
                    source: k.source.clone(),
                    document: k.document.as_ref().map(|r| self.to_document_view(r)),
                    created_at_ms: k.created_at_ms,
                    updated_at_ms: k.updated_at_ms,
                })
                .collect(),
            active_sections,
            recovered_from_corruption: recovered,
            warning,
        }
    }

    fn persist_uploaded_document(
        &self,
        prefix: &str,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<DocumentRecord, String> {
        self.ensure_dirs()?;
        let outcome = extract_document_text(file_name, bytes)?;
        let doc_id = next_id(prefix);
        let safe_base = sanitize_file_name(file_name);
        let ext = outcome.file_type.as_ext();
        let stored_file_name = if safe_base
            .to_ascii_lowercase()
            .ends_with(&format!(".{}", ext))
        {
            format!("{}_{}", doc_id, safe_base)
        } else {
            format!("{}_{}.{}", doc_id, safe_base, ext)
        };

        let doc_path = Self::safe_child_path(&self.docs_dir, &stored_file_name)?;
        fs::write(&doc_path, bytes)
            .map_err(|e| format!("Failed to save uploaded document: {}", e))?;

        let (extracted_file, content_file) = if !outcome.text.is_empty() {
            let ext_name = format!("{}.extracted.txt", doc_id);
            let cnt_name = format!("{}.content.txt", doc_id);
            Self::write_text_atomic(
                &Self::safe_child_path(&self.extracted_dir, &ext_name)?,
                &outcome.text,
            )?;
            Self::write_text_atomic(
                &Self::safe_child_path(&self.extracted_dir, &cnt_name)?,
                &outcome.text,
            )?;
            (Some(ext_name), Some(cnt_name))
        } else {
            (None, None)
        };

        let now = now_epoch_ms();
        tracing::info!(
            doc_id = %doc_id,
            file_type = ext,
            size_bytes = bytes.len(),
            char_count = outcome.char_count,
            status = ?outcome.status,
            "Stored uploaded profile document"
        );

        Ok(DocumentRecord {
            id: doc_id,
            original_file_name: sanitize_file_name(file_name),
            stored_file_name: Some(stored_file_name),
            file_type: Some(outcome.file_type),
            file_size_bytes: bytes.len(),
            source: DocumentSource::Upload,
            extraction_status: outcome.status,
            extraction_error: outcome.error,
            extracted_text_file: extracted_file,
            content_text_file: content_file,
            char_count: outcome.char_count,
            uploaded_at_ms: now,
            updated_at_ms: now,
        })
    }

    fn persist_manual_text(
        &self,
        existing: Option<&DocumentRecord>,
        prefix: &str,
        file_name: &str,
        raw_text: &str,
    ) -> Result<DocumentRecord, String> {
        self.ensure_dirs()?;
        let normalized = normalize_extracted_text(raw_text);
        let now = now_epoch_ms();

        if let Some(prev) = existing {
            let doc_id = prev.id.clone();
            let cnt_name = prev
                .content_text_file
                .clone()
                .unwrap_or_else(|| format!("{}.content.txt", doc_id));
            Self::write_text_atomic(
                &Self::safe_child_path(&self.extracted_dir, &cnt_name)?,
                &normalized,
            )?;
            let char_count = normalized.chars().count();
            return Ok(DocumentRecord {
                id: doc_id,
                original_file_name: if prev.source == DocumentSource::Manual
                    && !file_name.trim().is_empty()
                {
                    sanitize_file_name(file_name)
                } else {
                    prev.original_file_name.clone()
                },
                stored_file_name: prev.stored_file_name.clone(),
                file_type: prev.file_type,
                file_size_bytes: if prev.source == DocumentSource::Manual {
                    normalized.len()
                } else {
                    prev.file_size_bytes
                },
                source: prev.source.clone(),
                extraction_status: if normalized.is_empty() {
                    ExtractionStatus::Empty
                } else {
                    ExtractionStatus::Succeeded
                },
                extraction_error: if normalized.is_empty() {
                    Some("No content entered.".to_string())
                } else {
                    None
                },
                extracted_text_file: prev.extracted_text_file.clone(),
                content_text_file: Some(cnt_name),
                char_count,
                uploaded_at_ms: prev.uploaded_at_ms,
                updated_at_ms: now,
            });
        }

        let doc_id = next_id(prefix);
        let cnt_name = format!("{}.content.txt", doc_id);
        Self::write_text_atomic(
            &Self::safe_child_path(&self.extracted_dir, &cnt_name)?,
            &normalized,
        )?;
        let char_count = normalized.chars().count();
        let display_name = if file_name.trim().is_empty() {
            "pasted-text.txt".to_string()
        } else {
            sanitize_file_name(file_name)
        };
        Ok(DocumentRecord {
            id: doc_id,
            original_file_name: display_name,
            stored_file_name: None,
            file_type: Some(DocumentFileType::Txt),
            file_size_bytes: normalized.len(),
            source: DocumentSource::Manual,
            extraction_status: if normalized.is_empty() {
                ExtractionStatus::Empty
            } else {
                ExtractionStatus::Succeeded
            },
            extraction_error: if normalized.is_empty() {
                Some("No content entered.".to_string())
            } else {
                None
            },
            extracted_text_file: None,
            content_text_file: Some(cnt_name),
            char_count,
            uploaded_at_ms: now,
            updated_at_ms: now,
        })
    }

    // -----------------------------------------------------------------------
    // Public CRUD methods
    // -----------------------------------------------------------------------

    pub fn load_view(&self) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (data, recovered, warning) = self.load_data_locked();
        Ok(self.build_view_locked(&data, recovered, warning))
    }

    pub fn load_snapshot(&self) -> Result<LoadedProfileSnapshot, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (data, _, _) = self.load_data_locked();

        let resume_text = data
            .resume
            .as_ref()
            .map(|r| self.to_document_view(r).text)
            .unwrap_or_default();
        let resume_file_name = data.resume.as_ref().map(|r| r.original_file_name.clone());
        let job_description_text = data
            .job_description
            .document
            .as_ref()
            .map(|r| self.to_document_view(r).text)
            .unwrap_or_default();
        let knowledge = data
            .knowledge
            .iter()
            .map(|k| LoadedKnowledgeItem {
                id: k.id.clone(),
                title: k.title.clone(),
                enabled: k.enabled,
                text: k
                    .document
                    .as_ref()
                    .map(|r| self.to_document_view(r).text)
                    .unwrap_or_default(),
                updated_at_ms: k.updated_at_ms,
            })
            .collect();

        Ok(LoadedProfileSnapshot {
            enabled: data.enabled,
            context_budget_chars: data.context_budget_chars,
            background: data.background,
            resume_file_name,
            resume_text,
            job_description_enabled: data.job_description.enabled,
            company_name: data.job_description.company_name,
            role_title: data.job_description.role_title,
            job_description_text,
            instructions: data.instructions,
            knowledge,
        })
    }

    pub fn set_enabled_and_budget(
        &self,
        enabled: bool,
        context_budget_chars: Option<usize>,
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        data.enabled = enabled;
        if let Some(budget) = context_budget_chars {
            data.context_budget_chars =
                budget.clamp(MIN_CONTEXT_BUDGET_CHARS, MAX_CONTEXT_BUDGET_CHARS);
        }
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn save_background(&self, background: PersonalBackground) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        data.background = background;
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn upload_resume(&self, file_name: &str, bytes: &[u8]) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let next_record = self.persist_uploaded_document("resume", file_name, bytes)?;
        if let Some(old) = data.resume.take() {
            self.remove_doc_files(&old);
        }
        data.resume = Some(next_record);
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn save_resume_text(
        &self,
        text: &str,
        file_name: Option<&str>,
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let record = self.persist_manual_text(
            data.resume.as_ref(),
            "resume",
            file_name.unwrap_or("resume.txt"),
            text,
        )?;
        data.resume = Some(record);
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn delete_resume(&self) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        if let Some(old) = data.resume.take() {
            self.remove_doc_files(&old);
        }
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn save_job_description_meta(
        &self,
        enabled: bool,
        company_name: String,
        role_title: String,
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        data.job_description.enabled = enabled;
        data.job_description.company_name = company_name.trim().to_string();
        data.job_description.role_title = role_title.trim().to_string();
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn upload_job_description(
        &self,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let next_record = self.persist_uploaded_document("jd", file_name, bytes)?;
        if let Some(old) = data.job_description.document.take() {
            self.remove_doc_files(&old);
        }
        data.job_description.document = Some(next_record);
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn save_job_description_text(
        &self,
        text: &str,
        file_name: Option<&str>,
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let record = self.persist_manual_text(
            data.job_description.document.as_ref(),
            "jd",
            file_name.unwrap_or("job-description.txt"),
            text,
        )?;
        data.job_description.document = Some(record);
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn delete_job_description(&self) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        if let Some(old) = data.job_description.document.take() {
            self.remove_doc_files(&old);
        }
        data.job_description.company_name.clear();
        data.job_description.role_title.clear();
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn save_instructions(
        &self,
        instructions: CustomInstructions,
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        data.instructions = instructions;
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn add_knowledge_manual(
        &self,
        title: String,
        text: &str,
        enabled: bool,
    ) -> Result<ProfileView, String> {
        let clean_title = title.trim().to_string();
        if clean_title.is_empty() {
            return Err("Knowledge entry title must not be empty.".to_string());
        }
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let doc = self.persist_manual_text(None, "kb", &format!("{}.txt", clean_title), text)?;
        let now = now_epoch_ms();
        data.knowledge.push(KnowledgeEntry {
            id: next_id("entry"),
            title: clean_title,
            enabled,
            source: DocumentSource::Manual,
            document: Some(doc),
            created_at_ms: now,
            updated_at_ms: now,
        });
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn upload_knowledge_document(
        &self,
        title: Option<String>,
        file_name: &str,
        bytes: &[u8],
        enabled: bool,
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let doc = self.persist_uploaded_document("kb", file_name, bytes)?;
        let resolved_title = title
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let name = doc.original_file_name.as_str();
                name.rsplit_once('.')
                    .map(|(stem, _)| stem.replace('_', " "))
                    .unwrap_or_else(|| name.to_string())
            });
        let now = now_epoch_ms();
        data.knowledge.push(KnowledgeEntry {
            id: next_id("entry"),
            title: resolved_title,
            enabled,
            source: DocumentSource::Upload,
            document: Some(doc),
            created_at_ms: now,
            updated_at_ms: now,
        });
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn update_knowledge_entry(
        &self,
        entry_id: &str,
        title: Option<String>,
        text: Option<String>,
        enabled: Option<bool>,
    ) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let idx = data
            .knowledge
            .iter()
            .position(|k| k.id == entry_id)
            .ok_or_else(|| "Knowledge entry not found.".to_string())?;

        if let Some(new_title) = title {
            let trimmed = new_title.trim();
            if trimmed.is_empty() {
                return Err("Knowledge entry title must not be empty.".to_string());
            }
            data.knowledge[idx].title = trimmed.to_string();
        }
        if let Some(new_enabled) = enabled {
            data.knowledge[idx].enabled = new_enabled;
        }
        if let Some(new_text) = text {
            let current_title = data.knowledge[idx].title.clone();
            let existing_doc = data.knowledge[idx].document.as_ref();
            let updated_doc = self.persist_manual_text(
                existing_doc,
                "kb",
                &format!("{}.txt", current_title),
                &new_text,
            )?;
            data.knowledge[idx].document = Some(updated_doc);
        }
        data.knowledge[idx].updated_at_ms = now_epoch_ms();
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }

    pub fn delete_knowledge_entry(&self, entry_id: &str) -> Result<ProfileView, String> {
        let _guard = self.lock.lock().map_err(|_| "Profile lock poisoned.")?;
        let (mut data, _, _) = self.load_data_locked();
        let idx = data
            .knowledge
            .iter()
            .position(|k| k.id == entry_id)
            .ok_or_else(|| "Knowledge entry not found.".to_string())?;
        let removed = data.knowledge.remove(idx);
        if let Some(doc) = removed.document {
            self.remove_doc_files(&doc);
        }
        self.save_data_locked(&data)?;
        Ok(self.build_view_locked(&data, false, None))
    }
}
