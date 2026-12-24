import { Component, useEffect } from "react";
import { AppProvider } from "./context/AppContext";
import AppContent from "./AppContent";
import { FloatingWidget } from "./components/FloatingWidget";
import { LiveAssistancePanel } from "./components/LiveAssistancePanel";

function resolveWindowMode() {
  if (typeof window === "undefined") return "main";
  const param = new URLSearchParams(window.location.search).get("window");
  if (param === "widget" || param === "live") return param;
  return "main";
}

class AppErrorBoundary extends Component {
  constructor(props) {
    super(props);
    this.state = { error: null };
  }

  static getDerivedStateFromError(error) {
    return { error };
  }

  render() {
    if (this.state.error) {
      return (
        <div
          role="alert"
          style={{
            minHeight: "100%",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            padding: 24,
            background: "var(--bg-app, #0c0d10)",
            color: "var(--text-primary, #f3f4f6)",
            fontFamily: "var(--font-sans, system-ui, sans-serif)",
          }}
        >
          <div
            style={{
              maxWidth: 520,
              width: "100%",
              padding: 20,
              borderRadius: 10,
              border: "1px solid var(--border-default, #2a2d35)",
              background: "var(--bg-surface, #14161b)",
            }}
          >
            <h1 style={{ margin: "0 0 8px", fontSize: 16, fontWeight: 600 }}>
              Application failed to render
            </h1>
            <p
              style={{
                margin: "0 0 16px",
                fontSize: 13,
                color: "var(--text-secondary, #9ca3af)",
                whiteSpace: "pre-wrap",
                wordBreak: "break-word",
              }}
            >
              {this.state.error?.message || String(this.state.error)}
            </p>
            <button
              type="button"
              onClick={() => window.location.reload()}
              style={{
                padding: "6px 14px",
                fontSize: 13,
                borderRadius: 6,
                border: "1px solid var(--border-default, #2a2d35)",
                background: "var(--bg-elevated, #1e2128)",
                color: "inherit",
                cursor: "pointer",
              }}
            >
              Reload
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

export default function App() {
  const mode = resolveWindowMode();

  useEffect(() => {
    document.documentElement.dataset.windowMode = mode;
  }, [mode]);

  if (mode === "widget") {
    return (
      <AppErrorBoundary>
        <FloatingWidget />
      </AppErrorBoundary>
    );
  }

  if (mode === "live") {
    return (
      <AppErrorBoundary>
        <LiveAssistancePanel />
      </AppErrorBoundary>
    );
  }

  return (
    <AppErrorBoundary>
      <AppProvider>
        <AppContent />
      </AppProvider>
    </AppErrorBoundary>
  );
}
