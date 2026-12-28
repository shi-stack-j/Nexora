import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AlertTriangle, CheckCircle2, Loader2, RefreshCw, X } from "lucide-react";

const ATTENTION_STATES = new Set([
  "conflict_skipped",
  "partial_conflict",
  "deferred_low_disk",
  "source_corrupt",
  "partial_source_missing_docs",
  "verification_failed",
  "partial_failure",
  "failed",
  "error",
]);

function needsBanner(status) {
  if (!status) return false;
  if (status.tier1_active || status.models_active || status.locked_by_other) {
    return true;
  }
  const j = status.journal;
  if (!j) return false;
  return (
    ATTENTION_STATES.has(j.overall) ||
    ATTENTION_STATES.has(j.storage) ||
    ATTENTION_STATES.has(j.credentials) ||
    ATTENTION_STATES.has(j.models)
  );
}

export function MigrationBanner() {
  const [status, setStatus] = useState(null);
  const [dismissed, setDismissed] = useState(false);
  const [retrying, setRetrying] = useState(false);

  useEffect(() => {
    let active = true;
    let unlisten;

    invoke("get_migration_status_command")
      .then((snap) => {
        if (active && snap) setStatus(snap);
      })
      .catch(() => {});

    listen("migration-status-updated", (event) => {
      if (active && event.payload) {
        setStatus(event.payload);
        setDismissed(false);
      }
    })
      .then((stop) => {
        if (active) unlisten = stop;
        else stop();
      })
      .catch(() => {});

    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, []);

  if (dismissed || !needsBanner(status)) {
    return null;
  }

  const isBusy = Boolean(status.tier1_active || status.models_active);
  const isLocked = Boolean(status.locked_by_other);
  const j = status.journal || {};
  const hasAttention =
    isLocked ||
    ATTENTION_STATES.has(j.overall) ||
    ATTENTION_STATES.has(j.storage) ||
    ATTENTION_STATES.has(j.credentials) ||
    ATTENTION_STATES.has(j.models);

  let title = "Migrating data from Nexora…";
  let detail = "Your existing Nexora data and credentials remain untouched.";

  if (isLocked) {
    title = "Another VeilCopilot instance is migrating data";
    detail = "Please close duplicate windows and retry once migration finishes.";
  } else if (status.tier1_active) {
    title = "Migrating settings, profile, and API keys…";
    detail = "Storage will unlock automatically as soon as verification completes.";
  } else if (status.models_active) {
    const doneMb = Math.round((status.models_bytes_done || 0) / (1024 * 1024));
    const totalMb = Math.round((status.models_bytes_total || 0) / (1024 * 1024));
    title = "Copying local speech models in background…";
    detail =
      totalMb > 0
        ? `${doneMb} / ${totalMb} MB copied. Legacy Nexora models remain untouched.`
        : "Legacy Nexora models remain untouched.";
  } else if (j.models === "deferred_low_disk") {
    title = "Model migration deferred (low disk space)";
    detail =
      j.warnings?.[0] ||
      "Free disk space and click Retry to copy existing Whisper/Sherpa models.";
  } else if (hasAttention) {
    title = "Migration completed with items requiring attention";
    detail =
      j.warnings?.[0] ||
      "Existing VeilCopilot data and legacy Nexora files were preserved safely.";
  }

  const handleRetry = async () => {
    setRetrying(true);
    try {
      const next = await invoke("retry_migration_command");
      if (next) setStatus(next);
    } catch {
      // Status event/state already reflects any error safely.
    } finally {
      setRetrying(false);
    }
  };

  const Icon = isBusy ? Loader2 : hasAttention ? AlertTriangle : CheckCircle2;
  const accentBorder = hasAttention ? "rgba(245, 158, 11, 0.45)" : "rgba(0, 242, 254, 0.35)";
  const accentBg = hasAttention ? "rgba(245, 158, 11, 0.1)" : "rgba(0, 242, 254, 0.08)";

  return (
    <div
      role="status"
      aria-live="polite"
      style={{
        display: "flex",
        alignItems: "center",
        gap: 10,
        margin: "8px 16px 0",
        padding: "10px 12px",
        borderRadius: 8,
        border: `1px solid ${accentBorder}`,
        background: accentBg,
        color: "var(--text-primary)",
        fontSize: 12.5,
      }}
    >
      <Icon
        size={15}
        style={{
          flexShrink: 0,
          animation: isBusy ? "spin 1s linear infinite" : undefined,
        }}
      />
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontWeight: 600 }}>{title}</div>
        <div style={{ opacity: 0.85, marginTop: 2 }}>{detail}</div>
      </div>
      {hasAttention && !isBusy && (
        <button
          type="button"
          onClick={handleRetry}
          disabled={retrying}
          className="btn btn--secondary btn--sm"
          style={{ display: "inline-flex", alignItems: "center", gap: 6, flexShrink: 0 }}
        >
          <RefreshCw size={13} />
          {retrying ? "Retrying…" : "Retry"}
        </button>
      )}
      {!isBusy && (
        <button
          type="button"
          onClick={() => setDismissed(true)}
          aria-label="Dismiss migration notice"
          style={{
            background: "transparent",
            border: "none",
            color: "var(--text-secondary)",
            padding: 4,
            display: "inline-flex",
            flexShrink: 0,
          }}
        >
          <X size={14} />
        </button>
      )}
    </div>
  );
}
