import { useEffect, useState } from "react";
import {
  Info,
  Keyboard,
  Moon,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
} from "lucide-react";
import { useApp } from "../context/AppContext";
import { BRAND_NAME, BRAND_TAGLINE, BrandLogo } from "./BrandLogo";
import {
  Badge,
  Button,
  Callout,
  Card,
  Input,
  StatusIndicator,
  Toggle,
} from "./ui";

const DEFAULT_SHORTCUTS = {
  toggle_window: "Ctrl+Shift+Space",
  open_assistant: "Ctrl+Shift+A",
  open_transcription: "Ctrl+Shift+T",
};

const SHORTCUT_FIELDS = [
  { key: "toggle_window", label: "Show / Hide Application", hint: "Default: Ctrl+Shift+Space" },
  { key: "open_assistant", label: "Open Assistant Workspace", hint: "Default: Ctrl+Shift+A" },
  {
    key: "open_transcription",
    label: "Open Transcription Workspace",
    hint: "Default: Ctrl+Shift+T",
  },
];

export function SettingsPage() {
  const {
    generalSettings,
    updateGeneralSettings,
    windowSettings,
    windowStatus,
    windowBusy,
    toggleScreenPrivacy,
    toggleAlwaysOnTop,
    toggleCloseToTray,
    saveGlobalShortcuts,
    appStatus,
    appStatusLoading,
    appStatusError,
    refreshAppStatus,
    captureStatus,
    audioDevices,
    setActiveNav,
  } = useApp();

  const [shortcutDraft, setShortcutDraft] = useState(windowSettings.shortcuts);
  const [shortcutError, setShortcutError] = useState(null);

  useEffect(() => {
    setShortcutDraft(windowSettings.shortcuts);
  }, [windowSettings.shortcuts]);

  const inputCount = audioDevices.filter((d) => d.device_type === "input").length;
  const outputCount = audioDevices.filter((d) => d.device_type === "output").length;

  const privacyApplied = Boolean(windowStatus?.privacy?.applied);
  const privacySupported = windowStatus?.privacy?.supported !== false;
  const privacyBadgeTone = !privacySupported
    ? "warning"
    : privacyApplied
      ? "success"
      : windowSettings.excludeFromCapture
        ? "danger"
        : "neutral";
  const privacyBadgeLabel = !privacySupported
    ? "Unsupported on this OS"
    : privacyApplied
      ? "Protection active"
      : windowSettings.excludeFromCapture
        ? "Not applied"
        : "Disabled";

  const handleSaveShortcuts = async () => {
    setShortcutError(null);
    try {
      await saveGlobalShortcuts(shortcutDraft);
    } catch (err) {
      setShortcutError(err?.message || String(err));
    }
  };

  const handleResetShortcuts = async () => {
    setShortcutError(null);
    setShortcutDraft(DEFAULT_SHORTCUTS);
    try {
      await saveGlobalShortcuts(DEFAULT_SHORTCUTS);
    } catch (err) {
      setShortcutError(err?.message || String(err));
    }
  };

  const shortcutStatusFor = (key) =>
    (windowStatus?.shortcuts || []).find((s) => s.action === key);

  return (
    <div className="page-scroll">
      <div className="page-inner">
        <div className="page-header">
          <div>
            <h2 className="page-header__title">Settings</h2>
            <p className="page-header__subtitle">
              Privacy, native window controls, global keyboard shortcuts, appearance, and backend status.
            </p>
          </div>
        </div>

        {/* Privacy */}
        <Card
          title="Privacy"
          subtitle="Native Windows Display Affinity screen-sharing exclusion and local data handling."
          action={<Badge variant={privacyBadgeTone} icon={ShieldCheck}>{privacyBadgeLabel}</Badge>}
        >
          <div className="form-stack">
            <Toggle
              checked={privacyApplied}
              disabled={windowBusy || !privacySupported}
              onChange={(checked) => {
                toggleScreenPrivacy(checked).catch(() => {});
              }}
              label="Exclude window and taskbar icon from supported screen capture"
              description={
                windowStatus?.privacy?.taskbar_message
                  ? `${windowStatus.privacy.message} ${windowStatus.privacy.taskbar_message}`
                  : windowStatus?.privacy?.message || "Uses Windows SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) and ITaskbarList::DeleteTab."
              }
            />

            <Callout tone="warning" title="Known Windows capture limitations">
              Display affinity (<code>WDA_EXCLUDEFROMCAPTURE</code>) hides this window only from Windows capture APIs that respect display affinity (e.g., standard desktop sharing on Windows 10 2004+ / Windows 11). It is <strong>not</strong> a universal guarantee against all screen recorders, remote desktop software, driver-level capture, or external cameras. Your window stays visible on your own monitor, and audio capture/transcription are unaffected.
            </Callout>

            <Callout tone="info" title="Separate credential vault and local persistence">
              Non-secret preferences and conversation history are stored locally in your application data directory using atomic JSON writes. Provider API keys are stored exclusively in <strong>Windows Credential Manager</strong>.
            </Callout>
          </div>
        </Card>

        {/* Window */}
        <Card
          title="Window"
          subtitle="Native desktop window behavior and system tray integration."
          action={
            <StatusIndicator
              label={windowStatus?.tray_available ? "Tray active" : "Tray unavailable"}
              tone={windowStatus?.tray_available ? "success" : "warning"}
            />
          }
        >
          <div className="form-stack">
            <Toggle
              checked={Boolean(windowStatus?.always_on_top)}
              disabled={windowBusy}
              onChange={(checked) => {
                toggleAlwaysOnTop(checked).catch(() => {});
              }}
              label="Always on top"
              description="Keeps the VeilCopilot window above other desktop windows."
            />

            <div className="ui-divider" style={{ margin: "2px 0" }} />

            <Toggle
              checked={Boolean(windowStatus?.close_to_tray)}
              disabled={windowBusy || !windowStatus?.tray_available}
              onChange={(checked) => {
                toggleCloseToTray(checked).catch(() => {});
              }}
              label="Close to system tray"
              description={
                windowStatus?.tray_available
                  ? "Clicking close hides the window to the tray. Right-click the tray icon and choose Quit Application to terminate cleanly."
                  : "System tray icon is unavailable in this environment."
              }
            />
          </div>
        </Card>

        {/* Keyboard Shortcuts */}
        <Card
          title="Keyboard Shortcuts"
          subtitle="Global hotkeys work even when the window is minimized or in the background."
          action={<Keyboard size={15} aria-hidden="true" style={{ opacity: 0.7 }} />}
        >
          <div className="form-stack">
            {SHORTCUT_FIELDS.map((field) => {
              const st = shortcutStatusFor(field.key);
              const hasErr = st && !st.registered && st.error;
              return (
                <div key={field.key} style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                    <span className="ui-field__label">{field.label}</span>
                    {st && (
                      <Badge variant={st.registered ? "success" : "danger"}>
                        {st.registered ? "Registered" : "Conflict / Error"}
                      </Badge>
                    )}
                  </div>
                  <Input
                    value={shortcutDraft[field.key] || ""}
                    onChange={(e) =>
                      setShortcutDraft((prev) => ({ ...prev, [field.key]: e.target.value }))
                    }
                    placeholder={DEFAULT_SHORTCUTS[field.key]}
                    hint={hasErr ? st.error : field.hint}
                  />
                </div>
              );
            })}

            {shortcutError && (
              <Callout tone="danger" title="Shortcut configuration error">
                {shortcutError}
              </Callout>
            )}

            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12, flexWrap: "wrap" }}>
              <span className="inline-meta-row">
                <Info size={13} aria-hidden="true" />
                <span>Require Ctrl, Alt, or Win so normal typing is never intercepted.</span>
              </span>
              <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                <Button
                  variant="ghost"
                  size="sm"
                  icon={RotateCcw}
                  disabled={windowBusy}
                  onClick={handleResetShortcuts}
                >
                  Reset defaults
                </Button>
                <Button
                  variant="secondary"
                  size="sm"
                  icon={Save}
                  loading={windowBusy}
                  disabled={windowBusy}
                  onClick={handleSaveShortcuts}
                >
                  Save shortcuts
                </Button>
              </div>
            </div>
          </div>
        </Card>

        {/* Appearance */}
        <Card
          title="Appearance"
          subtitle="Changes apply immediately to the current window."
        >
          <div className="form-stack">
            <div>
              <div className="ui-field__label" style={{ marginBottom: 8 }}>Theme</div>
              <div className="theme-grid">
                <button
                  type="button"
                  onClick={() => updateGeneralSettings({ theme: "dark" })}
                  className={`theme-option ${generalSettings.theme === "dark" ? "theme-option--active" : ""}`}
                >
                  <Moon size={16} strokeWidth={1.85} aria-hidden="true" />
                  <div>
                    <div className="theme-option__label">Dark</div>
                    <div className="theme-option__desc">Low-glare near-black workspace</div>
                  </div>
                </button>
                <button
                  type="button"
                  onClick={() => updateGeneralSettings({ theme: "light" })}
                  className={`theme-option ${generalSettings.theme === "light" ? "theme-option--active" : ""}`}
                >
                  <Sun size={16} strokeWidth={1.85} aria-hidden="true" />
                  <div>
                    <div className="theme-option__label">Light</div>
                    <div className="theme-option__desc">Crisp high-contrast daylight palette</div>
                  </div>
                </button>
              </div>
            </div>

            <div className="ui-divider" style={{ margin: "2px 0" }} />

            <Toggle
              checked={generalSettings.density === "compact"}
              onChange={(checked) =>
                updateGeneralSettings({ density: checked ? "compact" : "comfortable" })
              }
              label="Compact layout density"
              description="Reduces header height and card padding to fit more content in smaller windows."
            />
          </div>
        </Card>

        {/* Audio Quick Summary */}
        <Card
          title="Audio Preferences"
          subtitle="Live summary from the native audio capture manager."
          action={
            <Button
              variant="outline"
              size="sm"
              icon={SlidersHorizontal}
              onClick={() => setActiveNav("audio")}
            >
              Configure Audio
            </Button>
          }
        >
          <div className="kv-list">
            <div className="kv-row">
              <span className="kv-row__key">Input devices detected</span>
              <span className="kv-row__val">{inputCount}</span>
            </div>
            <div className="kv-row">
              <span className="kv-row__key">Output devices detected</span>
              <span className="kv-row__val">{outputCount}</span>
            </div>
            <div className="kv-row">
              <span className="kv-row__key">Sample rate</span>
              <span className="kv-row__val">{captureStatus.sample_rate || 16000} Hz</span>
            </div>
            <div className="kv-row">
              <span className="kv-row__key">Channels</span>
              <span className="kv-row__val">{captureStatus.channels || 1}</span>
            </div>
          </div>
        </Card>

        {/* Application Information */}
        <Card
          title="Application Information"
          subtitle="Live status returned by the native Tauri get_app_status command."
          action={
            <Button
              variant="secondary"
              size="sm"
              icon={RefreshCw}
              loading={appStatusLoading}
              onClick={refreshAppStatus}
            >
              Refresh
            </Button>
          }
        >
          {appStatusError ? (
            <Callout tone="danger" title="Could not reach Tauri backend">
              {appStatusError}
            </Callout>
          ) : (
            <div className="kv-list">
              <div style={{ paddingBottom: 10 }}>
                <BrandLogo markSize={26} subtitle={BRAND_TAGLINE} />
              </div>
              <div className="kv-row">
                <span className="kv-row__key">Application</span>
                <span className="kv-row__val">{appStatus?.application || BRAND_NAME}</span>
              </div>
              <div className="kv-row">
                <span className="kv-row__key">Version</span>
                <span className="kv-row__val">{appStatus?.version || "—"}</span>
              </div>
              <div className="kv-row">
                <span className="kv-row__key">Backend status</span>
                <StatusIndicator
                  label={appStatusLoading ? "Checking…" : appStatus?.status || "unknown"}
                  tone={appStatusLoading ? "warning" : appStatus ? "success" : "danger"}
                />
              </div>
              <div className="kv-row">
                <span className="kv-row__key">UI stack</span>
                <span className="kv-row__val">React 19 · Vite 8 · Tauri 2</span>
              </div>
            </div>
          )}

          <div className="inline-meta-row" style={{ marginTop: 14 }}>
            <Info size={13} aria-hidden="true" />
            <span>Preferences persist locally across restarts.</span>
          </div>
        </Card>
      </div>
    </div>
  );
}
