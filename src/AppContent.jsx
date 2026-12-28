import { useApp } from "./context/AppContext";
import { Sidebar } from "./components/Sidebar";
import { TopHeader } from "./components/TopHeader";
import { AssistantWorkspace } from "./components/AssistantWorkspace";
import { TranscriptionWorkspace } from "./components/TranscriptionWorkspace";
import { AudioSettingsPage } from "./components/AudioSettingsPage";
import { ProvidersPage } from "./components/ProvidersPage";
import { ProfilePage } from "./components/ProfilePage";
import { SettingsPage } from "./components/SettingsPage";
import { MigrationBanner } from "./components/MigrationBanner";
import { ToastStack } from "./components/ui";

export default function AppContent() {
  const { activeNav, toasts, dismissToast } = useApp();

  return (
    <div className="app-shell">
      <Sidebar />

      <div className="app-main">
        <TopHeader />
        <MigrationBanner />
        <main className="app-content">
          {activeNav === "assistant" && <AssistantWorkspace />}
          {activeNav === "transcription" && <TranscriptionWorkspace />}
          {activeNav === "audio" && <AudioSettingsPage />}
          {activeNav === "profile" && <ProfilePage />}
          {activeNav === "providers" && <ProvidersPage />}
          {activeNav === "settings" && <SettingsPage />}
        </main>
      </div>

      <ToastStack toasts={toasts} onDismiss={dismissToast} />
    </div>
  );
}
