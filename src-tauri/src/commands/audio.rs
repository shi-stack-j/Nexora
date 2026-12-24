use crate::audio::manager::{AudioManager, get_audio_manager};
use crate::audio::{AudioDevice, CaptureStatus};
use cpal::traits::DeviceTrait;
use cpal::traits::HostTrait;
use std::sync::atomic::Ordering;
use tauri::State;

pub struct AudioState;

impl Default for AudioState {
    fn default() -> Self {
        Self
    }
}

#[tauri::command]
pub fn list_audio_devices_command() -> Result<Vec<AudioDevice>, String> {
    AudioManager::list_devices()
}

#[tauri::command]
pub fn start_microphone_command(device_name: Option<String>) -> Result<(u32, u16, bool), String> {
    AudioManager::start_microphone(device_name)
}

#[tauri::command]
pub fn stop_microphone_command() -> Result<(), String> {
    AudioManager::stop_microphone()
}

#[tauri::command]
pub fn start_system_audio_command(device_name: Option<String>) -> Result<(u32, u16, bool), String> {
    AudioManager::start_system_audio(device_name)
}

#[tauri::command]
pub fn stop_system_audio_command() -> Result<(), String> {
    AudioManager::stop_system_audio()
}

#[tauri::command]
pub fn get_audio_capture_status_command() -> CaptureStatus {
    AudioManager::get_status()
}

#[tauri::command]
pub fn get_mic_samples_count_command() -> Result<u64, String> {
    let samples = AudioManager::get_mic_samples();
    Ok(samples)
}

#[tauri::command]
pub fn get_selected_mic_device_command() -> Result<Option<String>, String> {
    let default_input = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| "No input device found".to_string())?;
    Ok(Some(
        default_input
            .name()
            .unwrap_or_else(|_| "No input device found".to_string()),
    ))
}
