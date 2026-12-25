import { useState } from "react";
import {
  AudioLines,
  Check,
  Cpu,
  MessageSquare,
  Mic,
  Pencil,
  Plus,
  Settings,
  SlidersHorizontal,
  Trash2,
  UserRound,
  Volume2,
  X,
} from "lucide-react";
import { useApp } from "../context/AppContext";
import { BRAND_NAME, BrandMark } from "./BrandLogo";
import { Button, IconButton, SidebarNavItem, StatusIndicator } from "./ui";

export function Sidebar() {
  const {
    activeNav,
    setActiveNav,
    mobileMenuOpen,
    setMobileMenuOpen,
    sessions,
    activeSessionId,
    createNewSession,
    selectSession,
    renameSession,
    deleteSession,
    sessionActive,
    toggleSession,
    micActive,
    systemAudioActive,
    appStatus,
    appStatusLoading,
    appStatusError,
  } = useApp();

  const [editingId, setEditingId] = useState(null);
  const [editingTitle, setEditingTitle] = useState("");

  const startRename = (session, e) => {
    e.stopPropagation();
    setEditingId(session.id);
    setEditingTitle(session.title);
  };

  const commitRename = async (sessionId) => {
    const trimmed = editingTitle.trim();
    setEditingId(null);
    if (!trimmed) return;
    await renameSession(sessionId, trimmed);
  };

  const navigate = (id) => {
    setActiveNav(id);
    setMobileMenuOpen(false);
  };

  const backendTone = appStatusLoading
    ? "warning"
    : appStatus && !appStatusError
      ? "success"
      : "danger";

  const backendLabel = appStatusLoading
    ? "Checking…"
    : appStatus && !appStatusError
      ? "Connected"
      : "Unavailable";

  return (
    <>
      <div
        className={`sidebar-backdrop ${mobileMenuOpen ? "sidebar-backdrop--visible" : ""}`}
        onClick={() => setMobileMenuOpen(false)}
        aria-hidden="true"
      />
      <aside className={`sidebar ${mobileMenuOpen ? "sidebar--open" : ""}`} aria-label="Primary navigation">
        {/* Brand */}
        <div className="sidebar__brand">
          <div className="sidebar__brand-main">
            <div className="sidebar__logo" aria-hidden="true">
              <BrandMark size={16} />
            </div>
            <div className="sidebar__brand-text">
              <div className="sidebar__brand-name truncate">{BRAND_NAME}</div>
              <div className="sidebar__brand-tag">Your AI. Your Workspace.</div>
            </div>
          </div>
          <IconButton
            icon={X}
            label="Close navigation"
            size="sm"
            className="sidebar__close-mobile"
            onClick={() => setMobileMenuOpen(false)}
          />
        </div>

        {/* New Session */}
        <div className="sidebar__new-session">
          <Button
            variant="secondary"
            size="sm"
            fullWidth
            icon={Plus}
            onClick={createNewSession}
          >
            New Session
          </Button>
        </div>

        {/* Scrollable Navigation + History */}
        <div className="sidebar__scroll">
          <nav className="sidebar__section" aria-label="Workspace">
            <div className="sidebar__section-label">Workspace</div>
            <SidebarNavItem
              icon={MessageSquare}
              label="Assistant"
              active={activeNav === "assistant"}
              onClick={() => navigate("assistant")}
            />
            <SidebarNavItem
              icon={AudioLines}
              label="Transcription"
              active={activeNav === "transcription"}
              onClick={() => navigate("transcription")}
            />
          </nav>

          <section className="sidebar__section" aria-label="Session history">
            <div className="sidebar__section-label">
              <span>Sessions</span>
              <span>{sessions.length}</span>
            </div>
            {sessions.length === 0 ? (
              <div className="sidebar__history-empty">No active sessions</div>
            ) : (
              sessions.map((session) => {
                const isSelected = activeNav === "assistant" && session.id === activeSessionId;
                const isEditing = editingId === session.id;
                return (
                  <div
                    key={session.id}
                    className={`sidebar__history-item ${isSelected ? "sidebar__history-item--active" : ""}`}
                  >
                    {isEditing ? (
                      <form
                        className="sidebar__history-rename"
                        autoComplete="off"
                        onSubmit={(e) => {
                          e.preventDefault();
                          commitRename(session.id);
                        }}
                      >
                        <input
                          type="text"
                          value={editingTitle}
                          onChange={(e) => setEditingTitle(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Escape") setEditingId(null);
                          }}
                          autoFocus
                          aria-label="Conversation title"
                          className="sidebar__history-input"
                          autoComplete="off"
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                          writingsuggestions="false"
                        />
                        <IconButton
                          type="submit"
                          icon={Check}
                          label="Save title"
                          size="sm"
                        />
                      </form>
                    ) : (
                      <>
                        <button
                          type="button"
                          className="sidebar__history-btn"
                          onClick={() => selectSession(session.id)}
                          title={session.title}
                        >
                          <MessageSquare size={12} strokeWidth={1.8} style={{ flexShrink: 0, opacity: 0.6 }} />
                          <span className="truncate">{session.title}</span>
                        </button>
                        <div className="sidebar__history-actions">
                          <IconButton
                            icon={Pencil}
                            label={`Rename ${session.title}`}
                            size="sm"
                            className="sidebar__history-del"
                            onClick={(e) => startRename(session, e)}
                          />
                          <IconButton
                            icon={Trash2}
                            label={`Delete ${session.title}`}
                            size="sm"
                            danger
                            className="sidebar__history-del"
                            onClick={(e) => {
                              e.stopPropagation();
                              deleteSession(session.id);
                            }}
                          />
                        </div>
                      </>
                    )}
                  </div>
                );
              })
            )}
          </section>

          <nav className="sidebar__section" aria-label="Configuration">
            <div className="sidebar__section-label">Configuration</div>
            <SidebarNavItem
              icon={UserRound}
              label="My Context"
              active={activeNav === "profile"}
              onClick={() => navigate("profile")}
            />
            <SidebarNavItem
              icon={SlidersHorizontal}
              label="Audio Sources"
              active={activeNav === "audio"}
              onClick={() => navigate("audio")}
            />
            <SidebarNavItem
              icon={Cpu}
              label="AI Providers"
              active={activeNav === "providers"}
              onClick={() => navigate("providers")}
            />
            <SidebarNavItem
              icon={Settings}
              label="Settings"
              active={activeNav === "settings"}
              onClick={() => navigate("settings")}
            />
          </nav>
        </div>

        {/* Bottom Status Footer */}
        <div className="sidebar__footer">
          <div className="sidebar__status-box">
            <div className="sidebar__status-row">
              <span className="sidebar__status-label">Backend</span>
              <StatusIndicator label={backendLabel} tone={backendTone} />
            </div>
            <div className="sidebar__status-row">
              <span className="sidebar__status-label">
                <Mic size={11} strokeWidth={2} />
                Microphone
              </span>
              <StatusIndicator
                label={micActive ? "Active" : "Off"}
                tone={micActive ? "success" : "neutral"}
                pulse={micActive}
              />
            </div>
            <div className="sidebar__status-row">
              <span className="sidebar__status-label">
                <Volume2 size={11} strokeWidth={2} />
                System Audio
              </span>
              <StatusIndicator
                label={systemAudioActive ? "Active" : "Off"}
                tone={systemAudioActive ? "success" : "neutral"}
                pulse={systemAudioActive}
              />
            </div>
            <Button
              variant={sessionActive ? "danger" : "outline"}
              size="sm"
              fullWidth
              onClick={toggleSession}
              style={{ marginTop: 2 }}
            >
              {sessionActive ? "Stop Capture" : "Start Capture"}
            </Button>
          </div>
          <div className="sidebar__meta">
            <span>Saved locally</span>
            <span className="mono">v{appStatus?.version || "0.1.1"}</span>
          </div>
        </div>
      </aside>
    </>
  );
}
