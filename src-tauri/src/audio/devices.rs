use super::AudioDevice;
use cpal::traits::{DeviceTrait, HostTrait};

pub fn list_audio_devices() -> Result<Vec<AudioDevice>, String> {
    let host = cpal::default_host();
    let mut devices_list = Vec::new();

    // List input devices (microphones)
    let default_input = host.default_input_device();
    let input_devices = host.input_devices().map_err(|e| e.to_string())?;

    for device in input_devices {
        let name = device
            .name()
            .unwrap_or_else(|_| "Unknown Microphone".to_string());
        let is_default = default_input
            .as_ref()
            .map_or(false, |d| d.name().map_or(false, |n| n == name));
        devices_list.push(AudioDevice {
            id: format!("input-{}", name),
            name,
            is_default,
            device_type: "input".to_string(),
        });
    }

    // List output devices (speakers / system loopback targets)
    let default_output = host.default_output_device();
    let output_devices = host.output_devices().map_err(|e| e.to_string())?;

    for device in output_devices {
        let name = device
            .name()
            .unwrap_or_else(|_| "Unknown Speaker".to_string());
        let is_default = default_output
            .as_ref()
            .map_or(false, |d| d.name().map_or(false, |n| n == name));
        devices_list.push(AudioDevice {
            id: format!("output-{}", name),
            name,
            is_default,
            device_type: "output".to_string(),
        });
    }

    Ok(devices_list)
}

pub fn get_default_microphone() -> Result<AudioDevice, String> {
    let devices = list_audio_devices()?;
    devices
        .into_iter()
        .find(|d| d.device_type == "input" && d.is_default)
        .or_else(|| {
            let devices = list_audio_devices().ok()?;
            devices.into_iter().find(|d| d.device_type == "input")
        })
        .ok_or_else(|| "No microphone device found".to_string())
}

pub fn get_default_system_audio_device() -> Result<AudioDevice, String> {
    let devices = list_audio_devices()?;
    devices
        .into_iter()
        .find(|d| d.device_type == "output" && d.is_default)
        .or_else(|| {
            let devices = list_audio_devices().ok()?;
            devices.into_iter().find(|d| d.device_type == "output")
        })
        .ok_or_else(|| "No output/system audio device found".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_device_struct() {
        let dev = AudioDevice {
            id: "test-1".into(),
            name: "Test Mic".into(),
            is_default: true,
            device_type: "input".into(),
        };
        assert_eq!(dev.name, "Test Mic");
        assert!(dev.is_default);
    }
}
