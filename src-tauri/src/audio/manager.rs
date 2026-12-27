use super::devices::list_audio_devices;
use super::microphone::MicrophoneCapture;
use super::system_audio::SystemAudioCapture;
use super::{AudioDevice, CaptureStatus, PcmFrame, SourceCaptureDiagnostics};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use tracing;

const PCM_SINK_CAPACITY: usize = 256;

pub struct AudioManager {
    mic: MicrophoneCapture,
    system_audio: SystemAudioCapture,
}

pub fn get_audio_manager() -> &'static Mutex<AudioManager> {
    static INSTANCE: OnceLock<Mutex<AudioManager>> = OnceLock::new();
    INSTANCE.get_or_init(|| Mutex::new(AudioManager::new()))
}

impl Default for AudioManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioManager {
    pub fn new() -> Self {
        Self {
            mic: MicrophoneCapture::new(),
            system_audio: SystemAudioCapture::new(),
        }
    }

    pub fn setup_mic_pcm_sink(&mut self) -> mpsc::Receiver<PcmFrame> {
        let (tx, rx) = mpsc::sync_channel(PCM_SINK_CAPACITY);
        self.mic.set_pcm_sink(tx);
        rx
    }

    pub fn clear_mic_pcm_sink(&mut self) {
        self.mic.clear_pcm_sink();
    }

    pub fn setup_system_pcm_sink(&mut self) -> mpsc::Receiver<PcmFrame> {
        let (tx, rx) = mpsc::sync_channel(PCM_SINK_CAPACITY);
        self.system_audio.set_pcm_sink(tx);
        rx
    }

    pub fn clear_system_pcm_sink(&mut self) {
        self.system_audio.clear_pcm_sink();
    }

    pub fn list_devices() -> Result<Vec<AudioDevice>, String> {
        list_audio_devices()
    }

    pub fn start_microphone(device_name: Option<String>) -> Result<(u32, u16, bool), String> {
        tracing::info!(device = ?device_name, "Starting microphone capture");
        let mut manager = get_audio_manager().lock().map_err(|e| e.to_string())?;
        match manager.mic.start(device_name) {
            Ok(res) => {
                tracing::info!(
                    sample_rate = res.0,
                    channels = res.1,
                    "Microphone capture started successfully"
                );
                Ok((res.0, res.1, true))
            }
            Err(e) => {
                tracing::error!(error = %e, "Failed to start microphone capture");
                Err(e)
            }
        }
    }

    pub fn stop_microphone() -> Result<(), String> {
        tracing::info!("Stopping microphone capture");
        let mut manager = get_audio_manager().lock().map_err(|e| e.to_string())?;
        manager.mic.stop();
        Ok(())
    }

    pub fn start_system_audio(device_name: Option<String>) -> Result<(u32, u16, bool), String> {
        tracing::info!(device = ?device_name, "Starting system audio capture");
        let mut manager = get_audio_manager().lock().map_err(|e| e.to_string())?;
        match manager.system_audio.start(device_name) {
            Ok(res) => {
                tracing::info!(
                    sample_rate = res.0,
                    channels = res.1,
                    "System audio capture started successfully"
                );
                Ok((res.0, res.1, true))
            }
            Err(e) => {
                tracing::error!(error = %e, "Failed to start system audio capture");
                Err(e)
            }
        }
    }

    pub fn stop_system_audio() -> Result<(), String> {
        tracing::info!("Stopping system audio capture");
        let mut manager = get_audio_manager().lock().map_err(|e| e.to_string())?;
        manager.system_audio.stop();
        Ok(())
    }

    pub fn clear_all_pcm_sinks() {
        if let Ok(mut manager) = get_audio_manager().lock() {
            manager.clear_mic_pcm_sink();
            manager.clear_system_pcm_sink();
        }
    }

    /// Safely stops both microphone and system audio capture and detaches sinks.
    /// Idempotent when neither or only one capture source was started.
    pub fn stop_all() -> Result<(), String> {
        let mut manager = get_audio_manager().lock().map_err(|e| e.to_string())?;
        manager.clear_mic_pcm_sink();
        manager.clear_system_pcm_sink();
        manager.mic.stop();
        manager.system_audio.stop();
        Ok(())
    }

    #[cfg(test)]
    pub fn stop_captures(mic: &mut MicrophoneCapture, system: &mut SystemAudioCapture) {
        mic.clear_pcm_sink();
        system.clear_pcm_sink();
        mic.stop();
        system.stop();
    }

    pub fn get_status() -> CaptureStatus {
        match get_audio_manager().lock() {
            Ok(manager) => {
                let mic_error = manager.mic.last_error();
                let system_error = manager.system_audio.last_error();
                let error = mic_error.clone().or_else(|| system_error.clone());
                CaptureStatus {
                    mic_active: manager.mic.is_active(),
                    system_audio_active: manager.system_audio.is_active(),
                    selected_mic: manager.mic.device_name(),
                    selected_system_device: manager.system_audio.device_name(),
                    sample_rate: manager.mic.sample_rate,
                    channels: manager.mic.channels,
                    error,
                    mic_error,
                    system_error,
                }
            }
            Err(e) => {
                let msg = Some(format!("Audio manager lock poisoned: {}", e));
                CaptureStatus {
                    mic_active: false,
                    system_audio_active: false,
                    selected_mic: None,
                    selected_system_device: None,
                    sample_rate: 16000,
                    channels: 1,
                    error: msg.clone(),
                    mic_error: msg.clone(),
                    system_error: msg,
                }
            }
        }
    }

    pub fn get_diagnostics() -> (SourceCaptureDiagnostics, SourceCaptureDiagnostics) {
        match get_audio_manager().lock() {
            Ok(manager) => (
                manager.mic.diagnostics(),
                manager.system_audio.diagnostics(),
            ),
            Err(e) => {
                let err = Some(format!("Audio manager lock poisoned: {}", e));
                (
                    SourceCaptureDiagnostics {
                        last_error: err.clone(),
                        ..Default::default()
                    },
                    SourceCaptureDiagnostics {
                        last_error: err,
                        ..Default::default()
                    },
                )
            }
        }
    }

    pub fn get_mic_samples() -> u64 {
        get_audio_manager()
            .lock()
            .map(|m| m.mic.get_samples_count())
            .unwrap_or(0)
    }

    pub fn get_system_samples() -> u64 {
        get_audio_manager()
            .lock()
            .map(|m| m.system_audio.get_samples_count())
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub fn reset() {
        if let Ok(mut manager) = get_audio_manager().lock() {
            manager.mic.stop();
            manager.system_audio.stop();
        }
    }
}
