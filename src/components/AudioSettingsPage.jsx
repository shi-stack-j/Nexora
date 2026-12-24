import { Mic, RefreshCw, ShieldAlert, Volume2 } from "lucide-react";
import { useApp } from "../context/AppContext";
import {
  Badge,
  Button,
  Callout,
  Card,
  Dropdown,
  StatusIndicator,
  Toggle,
} from "./ui";

export function AudioSettingsPage() {
  const {
    audioDevices,
    devicesLoading,
    refreshAudioDevices,
    selectedMic,
    setSelectedMic,
    selectedSystemDevice,
    setSelectedSystemDevice,
    micActive,
    systemAudioActive,
    startMicCapture,
    stopMicCapture,
    startSystemAudioCapture,
    stopSystemAudioCapture,
    captureStatus,
  } = useApp();

  const inputDevices = audioDevices.filter((d) => d.device_type === "input");
  const outputDevices = audioDevices.filter((d) => d.device_type === "output");

  const handleMicToggle = async (next) => {
    try {
      if (next) await startMicCapture();
      else await stopMicCapture();
    } catch {
      // Handled by context toast & error state
    }
  };

  const handleSystemToggle = async (next) => {
    try {
      if (next) await startSystemAudioCapture();
      else await stopSystemAudioCapture();
    } catch {
      // Handled by context toast & error state
    }
  };

  return (
    <div className="page-scroll">
      <div className="page-inner">
        <div className="page-header">
          <div>
            <h2 className="page-header__title">Audio Sources</h2>
            <p className="page-header__subtitle">
              Configure Windows microphone and system loopback capture directly through the native backend.
            </p>
          </div>
          <div className="page-header__actions">
            <Button
              variant="secondary"
              size="sm"
              icon={RefreshCw}
              loading={devicesLoading}
              onClick={() => refreshAudioDevices(true)}
            >
              {devicesLoading ? "Scanning…" : "Refresh Devices"}
            </Button>
          </div>
        </div>

        {captureStatus.error && (
          <Callout tone="danger" title="Audio backend error">
            {captureStatus.error}
          </Callout>
        )}

        {/* Microphone Input */}
        <Card
          title="Microphone Input"
          subtitle="Captures your voice for live transcription via the selected Windows input device."
          action={
            <StatusIndicator
              label={micActive ? "Active" : "Inactive"}
              tone={micActive ? "success" : "neutral"}
              pulse={micActive}
            />
          }
        >
          <div className="form-stack">
            <Dropdown
              label="Input device"
              value={selectedMic ? selectedMic.name : ""}
              disabled={inputDevices.length === 0}
              onChange={(e) => {
                const found = inputDevices.find((d) => d.name === e.target.value);
                if (found) setSelectedMic(found);
              }}
              hint={
                inputDevices.length === 0
                  ? "No input devices reported by the native audio backend."
                  : `${inputDevices.length} input device${inputDevices.length === 1 ? "" : "s"} detected.`
              }
            >
              {inputDevices.length === 0 ? (
                <option value="">No microphone devices detected</option>
              ) : (
                inputDevices.map((d) => (
                  <option key={d.id || d.name} value={d.name}>
                    {d.name}
                    {d.is_default ? " (Default)" : ""}
                  </option>
                ))
              )}
            </Dropdown>

            <div className="ui-divider" style={{ margin: "2px 0" }} />

            <Toggle
              checked={micActive}
              tone="success"
              onChange={handleMicToggle}
              disabled={inputDevices.length === 0 && !micActive}
              label="Capture microphone audio"
              description="Starts or stops native CPAL input capture on the selected microphone."
            />

            <div className="inline-meta-row">
              <Badge variant="neutral" icon={Mic}>
                {selectedMic?.is_default ? "System default" : selectedMic ? "Custom device" : "None selected"}
              </Badge>
              <span className="mono">
                {captureStatus.sample_rate || 16000} Hz · {captureStatus.channels || 1} channel
              </span>
            </div>
          </div>
        </Card>

        {/* System Audio Loopback */}
        <Card
          title="System Audio Loopback"
          subtitle="Captures speaker output so meeting participants and desktop audio can be transcribed."
          action={
            <StatusIndicator
              label={systemAudioActive ? "Active" : "Inactive"}
              tone={systemAudioActive ? "success" : "neutral"}
              pulse={systemAudioActive}
            />
          }
        >
          <div className="form-stack">
            <Dropdown
              label="Output device"
              value={selectedSystemDevice ? selectedSystemDevice.name : ""}
              disabled={outputDevices.length === 0}
              onChange={(e) => {
                const found = outputDevices.find((d) => d.name === e.target.value);
                if (found) setSelectedSystemDevice(found);
              }}
              hint={
                outputDevices.length === 0
                  ? "No output devices reported by the native audio backend."
                  : `${outputDevices.length} output device${outputDevices.length === 1 ? "" : "s"} detected.`
              }
            >
              {outputDevices.length === 0 ? (
                <option value="">No output devices detected</option>
              ) : (
                outputDevices.map((d) => (
                  <option key={d.id || d.name} value={d.name}>
                    {d.name}
                    {d.is_default ? " (Default)" : ""}
                  </option>
                ))
              )}
            </Dropdown>

            <div className="ui-divider" style={{ margin: "2px 0" }} />

            <Toggle
              checked={systemAudioActive}
              tone="success"
              onChange={handleSystemToggle}
              disabled={outputDevices.length === 0 && !systemAudioActive}
              label="Capture system loopback audio"
              description="Starts or stops native WASAPI loopback capture on the selected playback device."
            />

            <div className="inline-meta-row">
              <Badge variant="neutral" icon={Volume2}>
                {selectedSystemDevice?.is_default
                  ? "System default"
                  : selectedSystemDevice
                    ? "Custom device"
                    : "None selected"}
              </Badge>
            </div>
          </div>
        </Card>

        <Callout tone="info" title="Permissions & availability">
          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
            <ShieldAlert size={13} aria-hidden="true" />
            Windows does not expose a dedicated permission probe command in this backend yet. If capture fails, verify microphone access in Windows Settings → Privacy &amp; Security → Microphone.
          </span>
        </Callout>
      </div>
    </div>
  );
}
