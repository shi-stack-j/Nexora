use crate::intelligence::context_builder::{
    BuiltProfileContext, ContextMode, ProfileContextBuilder,
};
use crate::storage::StorageState;
use crate::storage::document_parser::MAX_DOCUMENT_BYTES;
use crate::storage::profile::{CustomInstructions, PersonalBackground, ProfileView};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use tauri::{Emitter, State};

pub const PROFILE_UPDATED_EVENT: &str = "profile-updated";
const MAX_BASE64_LEN: usize = (MAX_DOCUMENT_BYTES / 3 + 2) * 4 + 64;

fn decode_upload_base64(content_base64: &str) -> Result<Vec<u8>, String> {
    let trimmed = content_base64.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.len() > MAX_BASE64_LEN {
        return Err(format!(
            "File exceeds the maximum allowed size of {} MB.",
            MAX_DOCUMENT_BYTES / (1024 * 1024)
        ));
    }
    STANDARD
        .decode(trimmed)
        .map_err(|_| "Invalid uploaded file encoding.".to_string())
}

fn emit_profile_updated(app: &tauri::AppHandle, view: &ProfileView) {
    let _ = app.emit(
        PROFILE_UPDATED_EVENT,
        serde_json::json!({
            "enabled": view.enabled,
            "active_sections": view.active_sections,
            "context_budget_chars": view.context_budget_chars,
        }),
    );
}

#[tauri::command]
pub fn load_profile_command(state: State<'_, StorageState>) -> Result<ProfileView, String> {
    state.stores()?.profile.load_view()
}

#[tauri::command]
pub fn set_profile_enabled_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    enabled: bool,
    context_budget_chars: Option<usize>,
) -> Result<ProfileView, String> {
    let view = state
        .stores()?
        .profile
        .set_enabled_and_budget(enabled, context_budget_chars)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn save_personal_background_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    background: PersonalBackground,
) -> Result<ProfileView, String> {
    let view = state.stores()?.profile.save_background(background)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn upload_resume_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    file_name: String,
    content_base64: String,
) -> Result<ProfileView, String> {
    let bytes = decode_upload_base64(&content_base64)?;
    let view = state.stores()?.profile.upload_resume(&file_name, &bytes)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn save_resume_text_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    text: String,
    file_name: Option<String>,
) -> Result<ProfileView, String> {
    let view = state
        .stores()?
        .profile
        .save_resume_text(&text, file_name.as_deref())?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn delete_resume_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
) -> Result<ProfileView, String> {
    let view = state.stores()?.profile.delete_resume()?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn save_job_description_meta_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    enabled: bool,
    company_name: String,
    role_title: String,
) -> Result<ProfileView, String> {
    let view =
        state
            .stores()?
            .profile
            .save_job_description_meta(enabled, company_name, role_title)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn upload_job_description_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    file_name: String,
    content_base64: String,
) -> Result<ProfileView, String> {
    let bytes = decode_upload_base64(&content_base64)?;
    let view = state
        .stores()?
        .profile
        .upload_job_description(&file_name, &bytes)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn save_job_description_text_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    text: String,
    file_name: Option<String>,
) -> Result<ProfileView, String> {
    let view = state
        .stores()?
        .profile
        .save_job_description_text(&text, file_name.as_deref())?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn delete_job_description_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
) -> Result<ProfileView, String> {
    let view = state.stores()?.profile.delete_job_description()?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn save_custom_instructions_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    instructions: CustomInstructions,
) -> Result<ProfileView, String> {
    let view = state.stores()?.profile.save_instructions(instructions)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn add_knowledge_entry_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    title: String,
    text: String,
    enabled: bool,
) -> Result<ProfileView, String> {
    let view = state
        .stores()?
        .profile
        .add_knowledge_manual(title, &text, enabled)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn upload_knowledge_document_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    title: Option<String>,
    file_name: String,
    content_base64: String,
    enabled: bool,
) -> Result<ProfileView, String> {
    let bytes = decode_upload_base64(&content_base64)?;
    let view = state
        .stores()?
        .profile
        .upload_knowledge_document(title, &file_name, &bytes, enabled)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn update_knowledge_entry_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    entry_id: String,
    title: Option<String>,
    text: Option<String>,
    enabled: Option<bool>,
) -> Result<ProfileView, String> {
    let view = state
        .stores()?
        .profile
        .update_knowledge_entry(&entry_id, title, text, enabled)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn delete_knowledge_entry_command(
    app: tauri::AppHandle,
    state: State<'_, StorageState>,
    entry_id: String,
) -> Result<ProfileView, String> {
    let view = state.stores()?.profile.delete_knowledge_entry(&entry_id)?;
    emit_profile_updated(&app, &view);
    Ok(view)
}

#[tauri::command]
pub fn preview_profile_context_command(
    state: State<'_, StorageState>,
    query_hint: Option<String>,
    mode: Option<String>,
) -> Result<BuiltProfileContext, String> {
    let ctx_mode = ContextMode::from_optional_str(mode.as_deref());
    ProfileContextBuilder::build_for_store(
        &state.stores()?.profile,
        query_hint.as_deref().unwrap_or(""),
        ctx_mode,
    )
}
