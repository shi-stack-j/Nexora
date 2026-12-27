import { invoke } from "@tauri-apps/api/core";

export function getAppStatus() {
  return invoke("get_app_status");
}

export async function listAudioDevices() {
  return invoke("list_audio_devices_command");
}

export async function startMicrophone(deviceName) {
  return invoke("start_microphone_command", { deviceName });
}

export async function stopMicrophone() {
  return invoke("stop_microphone_command");
}

export async function startSystemAudio(deviceName) {
  return invoke("start_system_audio_command", { deviceName });
}

export async function stopSystemAudio() {
  return invoke("stop_system_audio_command");
}

export async function getAudioCaptureStatus() {
  return invoke("get_audio_capture_status_command");
}

export async function listWhisperModels() {
  return invoke("list_models_command");
}

export async function listModelCatalog() {
  return invoke("list_model_catalog_command");
}

export async function initModelManager() {
  return invoke("init_model_manager_command");
}

export async function getModelStatus(modelName = "base") {
  return invoke("get_model_status_command", { modelName });
}

export async function downloadWhisperModel(modelName) {
  return invoke("download_model_command", { modelName });
}

export async function cancelModelDownload(modelName) {
  return invoke("cancel_model_download_command", { modelName });
}

export async function startTranscription(model, language) {
  return invoke("start_transcription_command", { modelName: model, language });
}

export async function stopTranscription() {
  return invoke("stop_transcription_command");
}

export async function startTranscriptionPipeline(model, language) {
  return invoke("start_transcription_pipeline_command", { modelName: model, language });
}

export async function stopTranscriptionPipeline() {
  return invoke("stop_transcription_pipeline_command");
}

export async function startCompleteSession(options = {}) {
  return invoke("start_complete_session_command", { options });
}

export async function stopCompleteSession(stopAudio = false) {
  return invoke("stop_complete_session_command", { stopAudio });
}

export async function getTranscript(source) {
  return invoke("get_transcript_command", { source });
}

export async function getTranscriptionMetrics() {
  return invoke("get_transcription_metrics_command");
}

export async function getPipelineDiagnostics() {
  return invoke("get_pipeline_diagnostics_command");
}

export async function setTranscriptionLanguage(language) {
  return invoke("set_transcription_language_command", { language });
}

export async function setTranscriptionPrompt(prompt) {
  return invoke("set_transcription_prompt_command", { prompt: prompt || null });
}

export async function listStreamingModels() {
  return invoke("list_streaming_models_command");
}

export async function getStreamingModelStatus(modelId = "zipformer-en-2023-06-26") {
  return invoke("get_streaming_model_status_command", { modelId });
}

export async function downloadStreamingModel(modelId) {
  return invoke("download_streaming_model_command", { modelId });
}

export async function cancelStreamingModelDownload(modelId) {
  return invoke("cancel_streaming_model_download_command", { modelId });
}

export async function initStreamingAsr(modelId = "zipformer-en-2023-06-26") {
  return invoke("init_streaming_asr_command", { modelId });
}

export async function unloadStreamingAsr() {
  return invoke("unload_streaming_asr_command");
}

export async function setAsrEngine(engine) {
  return invoke("set_asr_engine_command", { engine });
}

export async function getLlmProviders() {
  return invoke("get_llm_providers_command");
}

export async function getProviderHealth(provider) {
  return invoke("get_provider_health_command", { provider: provider || null });
}

export async function resetProviderHealth(provider) {
  return invoke("reset_provider_health_command", { provider: provider || null });
}

export async function testLlmConnection(config) {
  return invoke("test_llm_connection_command", { config });
}

export async function sendLlmCompletion(config, request) {
  return invoke("send_llm_completion_command", { config, request });
}

export async function startLlmStream(config, request) {
  return invoke("start_llm_stream_command", { config, request });
}

export async function cancelLlmRequest(requestId) {
  return invoke("cancel_llm_request_command", { requestId });
}

export async function setProviderApiKey(provider, apiKey) {
  return invoke("set_provider_api_key_command", { provider, apiKey });
}

export async function deleteProviderApiKey(provider) {
  return invoke("delete_provider_api_key_command", { provider });
}

export async function getProviderCredentialStatus(provider) {
  return invoke("get_provider_credential_status_command", { provider });
}

export async function listProviderCredentialStatuses() {
  return invoke("list_provider_credential_statuses_command");
}

export async function loadAppSettings() {
  return invoke("load_app_settings_command");
}

export async function saveAppSettings(settings) {
  return invoke("save_app_settings_command", { settings });
}

export async function setLiveTransparency(transparency) {
  return invoke("set_live_transparency_command", { transparency });
}

export async function loadConversations() {
  return invoke("load_conversations_command");
}

export async function createConversation(title) {
  return invoke("create_conversation_command", { title: title || null });
}

export async function renameConversation(conversationId, title) {
  return invoke("rename_conversation_command", { conversationId, title });
}

export async function deleteConversation(conversationId) {
  return invoke("delete_conversation_command", { conversationId });
}

export async function setActiveConversation(conversationId) {
  return invoke("set_active_conversation_command", { conversationId });
}

export async function saveConversationMessages(conversationId, title, messages) {
  return invoke("save_conversation_messages_command", {
    conversationId,
    title: title || null,
    messages,
  });
}

export async function clearConversationMessages(conversationId) {
  return invoke("clear_conversation_messages_command", { conversationId });
}

export async function getWindowStatus() {
  return invoke("get_window_status_command");
}

export async function setScreenPrivacy(enabled) {
  return invoke("set_screen_privacy_command", { enabled });
}

export async function setAlwaysOnTop(enabled) {
  return invoke("set_always_on_top_command", { enabled });
}

export async function setCloseToTray(enabled) {
  return invoke("set_close_to_tray_command", { enabled });
}

export async function updateGlobalShortcuts(bindings) {
  return invoke("update_global_shortcuts_command", { bindings });
}

export async function openWidgetWindow() {
  return invoke("open_widget_window_command");
}

export async function hideWidgetWindow() {
  return invoke("hide_widget_window_command");
}

export async function toggleWidgetWindow() {
  return invoke("toggle_widget_window_command");
}

export async function openLivePanel() {
  return invoke("open_live_panel_command");
}

export async function hideLivePanel() {
  return invoke("hide_live_panel_command");
}

export async function toggleLivePanel() {
  return invoke("toggle_live_panel_command");
}

export async function focusMainWindow() {
  return invoke("focus_main_window_command");
}

export async function startWindowDrag() {
  return invoke("start_window_drag_command");
}

export async function getWindowOuterPosition() {
  return invoke("get_window_outer_position_command");
}

export async function setWindowOuterPosition(x, y) {
  return invoke("set_window_outer_position_command", { x, y });
}

export async function minimizeCurrentWindow() {
  return invoke("minimize_current_window_command");
}

export async function setSessionTimer(active) {
  return invoke("set_session_timer_command", { active });
}

export async function getOverlaySessionState() {
  return invoke("get_overlay_session_state_command");
}

export async function toggleSessionCapture() {
  return invoke("toggle_session_capture_command");
}

export async function toggleMicCapture() {
  return invoke("toggle_mic_capture_command");
}

export async function toggleSystemAudioCapture() {
  return invoke("toggle_system_audio_capture_command");
}

// Profile & Context Management commands
export async function loadProfile() {
  return invoke("load_profile_command");
}

export async function setProfileEnabled(enabled, contextBudgetChars) {
  return invoke("set_profile_enabled_command", {
    enabled,
    contextBudgetChars:
      typeof contextBudgetChars === "number" ? contextBudgetChars : null,
  });
}

export async function savePersonalBackground(background) {
  return invoke("save_personal_background_command", { background });
}

export async function uploadResume(fileName, contentBase64) {
  return invoke("upload_resume_command", { fileName, contentBase64 });
}

export async function saveResumeText(text, fileName) {
  return invoke("save_resume_text_command", { text, fileName: fileName || null });
}

export async function deleteResume() {
  return invoke("delete_resume_command");
}

export async function saveJobDescriptionMeta(enabled, companyName, roleTitle) {
  return invoke("save_job_description_meta_command", {
    enabled,
    companyName,
    roleTitle,
  });
}

export async function uploadJobDescription(fileName, contentBase64) {
  return invoke("upload_job_description_command", { fileName, contentBase64 });
}

export async function saveJobDescriptionText(text, fileName) {
  return invoke("save_job_description_text_command", {
    text,
    fileName: fileName || null,
  });
}

export async function deleteJobDescription() {
  return invoke("delete_job_description_command");
}

export async function saveCustomInstructions(instructions) {
  return invoke("save_custom_instructions_command", { instructions });
}

export async function addKnowledgeEntry(title, text, enabled = true) {
  return invoke("add_knowledge_entry_command", { title, text, enabled });
}

export async function uploadKnowledgeDocument(title, fileName, contentBase64, enabled = true) {
  return invoke("upload_knowledge_document_command", {
    title: title || null,
    fileName,
    contentBase64,
    enabled,
  });
}

export async function updateKnowledgeEntry(entryId, { title, text, enabled }) {
  return invoke("update_knowledge_entry_command", {
    entryId,
    title: title !== undefined ? title : null,
    text: text !== undefined ? text : null,
    enabled: enabled !== undefined ? enabled : null,
  });
}

export async function deleteKnowledgeEntry(entryId) {
  return invoke("delete_knowledge_entry_command", { entryId });
}

export async function previewProfileContext(queryHint = "", mode = "assistant") {
  return invoke("preview_profile_context_command", {
    queryHint: queryHint || null,
    mode,
  });
}
