import {
  Cpu,
  Menu,
  Mic,
  MicOff,
  Moon,
  PanelRightOpen,
  PictureInPicture2,
  Settings,
  SlidersHorizontal,
  Sun,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useApp } from "../context/AppContext";
import { getProviderMeta } from "../utils/providerConfig";
import { Badge, DropdownMenu, IconButton, StatusIndicator, Tooltip } from "./ui";

const PAGE_TITLES = {
  assistant: "Assistant",
  transcription: "Live Transcription",
  profile: "My Context",
  audio: "Audio Sources",
  providers: "AI Providers",
  settings: "Settings",
};

export function TopHeader() {
  const {
    activeNav,
    setActiveNav,
    setMobileMenuOpen,
    micActive,
    systemAudioActive,
    startMicCapture,
    stopMicCapture,
    startSystemAudioCapture,
    stopSystemAudioCapture,
    aiSettings,
    providerStatus,
    appStatus,
    appStatusError,
    appStatusLoading,
    generalSettings,
    updateGeneralSettings,
    transcriptionActive,
    openWidgetWindow,
    openLivePanel,
  } = useApp();

  const handleMicToggle = async () => {
    try {
      if (micActive) await stopMicCapture();
      else await startMicCapture();
    } catch {
      // Handled by context toast & error state
    }
  };

  const handleSystemToggle = async () => {
    try {
      if (systemAudioActive) await stopSystemAudioCapture();
      else await startSystemAudioCapture();
    } catch {
      // Handled by context toast & error state
    }
  };

  const isDark = generalSettings.theme === "dark";

  return (
    <header className="topbar">
      <div className="topbar__left">
        <IconButton
          icon={Menu}
          label="Open navigation"
          size="md"
          bordered
          className="topbar__menu-btn"
          onClick={() => setMobileMenuOpen(true)}
        />
        <div className="topbar__title-group">
          <h1 className="topbar__title">{PAGE_TITLES[activeNav] || "VeilCopilot"}</h1>
          {activeNav === "assistant" && (
            <Badge variant={providerStatus.badgeVariant} className="topbar__hide-sm">
              {providerStatus.headerLabel}
            </Badge>
          )}
          {activeNav === "transcription" && (
            <Badge
              variant={transcriptionActive ? "success" : "neutral"}
              className="topbar__hide-sm"
            >
              {transcriptionActive ? "Pipeline running" : "Pipeline idle"}
            </Badge>
          )}
        </div>
      </div>

      <div className="topbar__right">
        <div style={{ display: "flex", alignItems: "center", gap: 4 }} className="topbar__hide-sm">
          <Tooltip content="Open floating assistant widget" position="bottom">
            <IconButton
              icon={PictureInPicture2}
              label="Open floating widget"
              size="sm"
              onClick={() => openWidgetWindow()}
            />
          </Tooltip>
          <Tooltip content="Open Live Assistance panel" position="bottom">
            <IconButton
              icon={PanelRightOpen}
              label="Open Live Assistance panel"
              size="sm"
              onClick={() => openLivePanel()}
            />
          </Tooltip>
        </div>

        {(activeNav === "assistant" || activeNav === "providers") && (
          <Tooltip content={providerStatus.tooltip} position="bottom">
            <button
              type="button"
              className="ui-btn ui-btn--ghost ui-btn--sm topbar__hide-sm"
              onClick={() => setActiveNav("providers")}
            >
              <Cpu size={13} strokeWidth={1.85} />
              <span>{getProviderMeta(aiSettings.provider).name}</span>
              <StatusIndicator tone={providerStatus.tone} />
            </button>
          </Tooltip>
        )}

        <div className="topbar__audio-group" role="group" aria-label="Audio capture controls">
          <Tooltip content={micActive ? "Stop microphone" : "Start microphone"} position="bottom">
            <IconButton
              icon={micActive ? Mic : MicOff}
              label={micActive ? "Stop microphone" : "Start microphone"}
              size="sm"
              active={micActive}
              onClick={handleMicToggle}
            />
          </Tooltip>
          <Tooltip
            content={systemAudioActive ? "Stop system audio" : "Start system audio"}
            position="bottom"
          >
            <IconButton
              icon={systemAudioActive ? Volume2 : VolumeX}
              label={systemAudioActive ? "Stop system audio" : "Start system audio"}
              size="sm"
              active={systemAudioActive}
              onClick={handleSystemToggle}
            />
          </Tooltip>
        </div>

        <div className="topbar__divider" />

        <Tooltip content={appStatusLoading ? "Checking backend" : appStatus && !appStatusError ? "Tauri backend ready" : "Tauri backend unreachable"} position="bottom">
          <StatusIndicator
            tone={appStatusLoading ? "warning" : appStatus && !appStatusError ? "success" : "danger"}
            className="topbar__hide-sm"
          />
        </Tooltip>

        <DropdownMenu
          trigger={
            <IconButton
              icon={Settings}
              label="Quick settings"
              size="md"
            />
          }
          items={[
            {
              label: isDark ? "Switch to Light theme" : "Switch to Dark theme",
              icon: isDark ? Sun : Moon,
              onClick: () => updateGeneralSettings({ theme: isDark ? "light" : "dark" }),
            },
            { divider: true },
            {
              label: "Audio Sources",
              icon: SlidersHorizontal,
              onClick: () => setActiveNav("audio"),
            },
            {
              label: "AI Providers",
              icon: Cpu,
              onClick: () => setActiveNav("providers"),
            },
            {
              label: "All Settings",
              icon: Settings,
              onClick: () => setActiveNav("settings"),
            },
          ]}
        />
      </div>
    </header>
  );
}
