import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import {
  cancelLlmRequest,
  getAudioCaptureStatus,
  getOverlaySessionState,
  getPipelineDiagnostics,
  getTranscript,
  listProviderCredentialStatuses,
  loadAppSettings,
  loadConversations,
  loadProfile,
  saveConversationMessages,
  setLiveTransparency,
  startLlmStream,
  toggleMicCapture,
  toggleSessionCapture,
  toggleSystemAudioCapture,
} from "../services/tauri";
import {
  DEFAULT_LIVE_TRANSPARENCY,
  normalizeLiveTransparency,
} from "../utils/liveTransparency";
import { deriveProviderStatus } from "../utils/providerStatus";
import {
  getProviderMeta,
  readProviderConfigFromStoredSettings,
} from "../utils/providerConfig";
import {
  mergeTranscriptBatch,
  mergeTranscriptSegment,
  normalizeTranscriptPayload,
} from "../utils/transcriptState";
import {
  INITIAL_OVERLAY_TX_STATE,
  applyPipelineDiagnosticsSnapshot,
  applyStreamingInitEvent,
  applyTranscriptionFinalizedEvent,
  applyTranscriptionStatusEvent,
  deriveLegacyTranscriptionState,
} from "../utils/overlayTranscriptionState";

function formatClock(date = new Date()) {
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function formatClockWithSeconds(date = new Date()) {
  return date.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function toStoredMessages(list) {
  return (list || []).map((m) => ({
    id: m.id,
    sender: m.sender || "notice",
    text: m.text || "",
    timestamp: m.timestamp || "",
    created_at_ms: m.created_at_ms || Date.now(),
    model: m.model || null,
    routed_via: m.routedVia || m.routed_via || null,
    interrupted: Boolean(m.interrupted),
  }));
}

function fromStoredConversation(conv) {
  return {
    id: conv.id,
    title: conv.title || "Current session",
    messages: (conv.messages || []).map((m) => ({
      id: m.id,
      sender: m.sender,
      text: m.text,
      timestamp: m.timestamp,
      created_at_ms: m.created_at_ms,
      model: m.model || undefined,
      routedVia: m.routed_via || undefined,
      interrupted: Boolean(m.interrupted),
      streaming: false,
    })),
  };
}

/**
 * Lightweight state bridge exclusively for the `widget` and `live` overlay
 * windows. Avoids mounting the heavy dashboard `AppProvider` in secondary
 * windows (which previously caused timer resets, duplicate device scans, and
 * settings write races).
 */
export function useOverlayBridge({ withAssistant = false } = {}) {
  const [captureStatus, setCaptureStatus] = useState({
    mic_active: false,
    system_audio_active: false,
    error: null,
  });
  const [overlayState, setOverlayState] = useState({
    widget_visible: false,
    live_visible: false,
    session_started_at_ms: 0,
    close_to_tray: false,
    tray_available: false,
    privacy_applied: false,
  });
  const [sessionBusy, setSessionBusy] = useState(false);
  const [micBusy, setMicBusy] = useState(false);
  const [systemBusy, setSystemBusy] = useState(false);
  const [actionError, setActionError] = useState(null);

  // Real-time transcript & LLM state (shared live across main, live, and widget)
  const [transcripts, setTranscripts] = useState([]);
  const [txLifecycle, setTxLifecycle] = useState(INITIAL_OVERLAY_TX_STATE);
  const transcriptionError = txLifecycle.error;
  const transcriptionInitStage = txLifecycle.initStage;
  const transcriptionState = deriveLegacyTranscriptionState(txLifecycle);
  const [providerConfig, setProviderConfig] = useState({
    provider: "freellmapi",
    base_url: "http://localhost:3001/v1",
    model: "auto",
    requires_api_key: true,
  });
  const [credentialMap, setCredentialMap] = useState({});
  const [providerTestStatuses, setProviderTestStatuses] = useState({});
  const [profileSummary, setProfileSummary] = useState({
    enabled: false,
    active_sections: [],
  });
  const [conversationId, setConversationId] = useState(null);
  const [conversationTitle, setConversationTitle] = useState("Current session");
  const [messages, setMessages] = useState([]);
  const [streaming, setStreaming] = useState(false);
  const [liveTransparency, setLiveTransparencyState] = useState(DEFAULT_LIVE_TRANSPARENCY);
  const [theme, setTheme] = useState(() =>
    typeof document !== "undefined" && document.documentElement.dataset.theme === "light"
      ? "light"
      : "dark",
  );

  const activeRequestIdRef = useRef(null);
  const transparencySaveTimerRef = useRef(null);
  const credSeqRef = useRef(0);
  const providerConfigRef = useRef(providerConfig);
  useEffect(() => {
    providerConfigRef.current = providerConfig;
  }, [providerConfig]);
  const conversationRef = useRef({ id: null, title: "Current session", messages: [] });
  useEffect(() => {
    conversationRef.current = {
      id: conversationId,
      title: conversationTitle,
      messages,
    };
  }, [conversationId, conversationTitle, messages]);

  const refreshCredentialStatus = useCallback(async () => {
    const seq = ++credSeqRef.current;
    try {
      const credsRes = await listProviderCredentialStatuses();
      if (seq !== credSeqRef.current || !Array.isArray(credsRes)) return;
      const map = {};
      for (const item of credsRes) {
        if (item?.provider) map[item.provider] = Boolean(item.has_key);
      }
      setCredentialMap(map);
    } catch {
      // Outside Tauri runtime or transient credential read error
    }
  }, []);

  // Shared audio status & authoritative Rust session timer (no side effects on mount!)
  useEffect(() => {
    let active = true;
    let unlistenOverlay;

    const refreshAudio = async () => {
      try {
        const st = await getAudioCaptureStatus();
        if (active && st) setCaptureStatus(st);
      } catch {
        // Ignore outside Tauri runtime
      }
    };

    const loadOverlay = async () => {
      try {
        const st = await getOverlaySessionState();
        if (active && st) setOverlayState(st);
      } catch {
        // Ignore outside Tauri runtime
      }
    };

    refreshAudio();
    loadOverlay();
    const interval = setInterval(refreshAudio, 1000);

    const setupListener = async () => {
      try {
        const stop = await listen("overlay-session-state", (event) => {
          if (active && event.payload) {
            setOverlayState(event.payload);
          }
        });
        if (active) unlistenOverlay = stop;
        else stop();
      } catch {
        // Outside Tauri runtime
      }
    };
    setupListener();

    return () => {
      active = false;
      clearInterval(interval);
      if (unlistenOverlay) unlistenOverlay();
    };
  }, []);

  // Subscribe to authoritative live transcript & pipeline status in BOTH widget and live windows.
  useEffect(() => {
    let active = true;
    const unlisteners = [];

    getTranscript()
      .then((segs) => {
        if (!active || !Array.isArray(segs) || segs.length === 0) return;
        const clock = formatClockWithSeconds(new Date());
        const normalized = segs
          .map((seg) => normalizeTranscriptPayload(seg, clock))
          .filter(Boolean);
        setTranscripts((prev) => mergeTranscriptBatch(prev, normalized));
      })
      .catch(() => {});

    const hydrateDiagnostics = () => {
      getPipelineDiagnostics()
        .then((diag) => {
          if (!active || !diag) return;
          setTxLifecycle((prev) => applyPipelineDiagnosticsSnapshot(prev, diag));
        })
        .catch(() => {});
    };

    hydrateDiagnostics();

    const handleVisibilityChange = () => {
      if (document.visibilityState === "visible") {
        hydrateDiagnostics();
      }
    };
    document.addEventListener("visibilitychange", handleVisibilityChange);

    const setupTxListeners = async () => {
      try {
        const stopSeg = await listen("transcription-segment", (event) => {
          const seg = event.payload;
          if (!active || !seg?.text) return;
          const entry = normalizeTranscriptPayload(seg, formatClockWithSeconds(new Date()));
          if (!entry) return;
          setTranscripts((prev) => mergeTranscriptSegment(prev, entry));
        });
        if (active) unlisteners.push(stopSeg);
        else stopSeg();

        const stopStatus = await listen("transcription-status", (event) => {
          if (!active || !event.payload) return;
          setTxLifecycle((prev) => applyTranscriptionStatusEvent(prev, event.payload));
        });
        if (active) unlisteners.push(stopStatus);
        else stopStatus();

        const stopInitStatus = await listen("streaming-init-status", (event) => {
          if (!active || !event.payload?.stage) return;
          setTxLifecycle((prev) => applyStreamingInitEvent(prev, event.payload));
        });
        if (active) unlisteners.push(stopInitStatus);
        else stopInitStatus();

        const stopFinal = await listen("transcription-finalized", () => {
          if (active) {
            setTxLifecycle((prev) => applyTranscriptionFinalizedEvent(prev));
          }
        });
        if (active) unlisteners.push(stopFinal);
        else stopFinal();

        const stopErr = await listen("transcription-error", (event) => {
          if (active && event.payload?.error) {
            setTxLifecycle((prev) => ({ ...prev, error: event.payload.error }));
          }
        });
        if (active) unlisteners.push(stopErr);
        else stopErr();
      } catch {
        // Outside Tauri runtime
      }
    };

    setupTxListeners();
    return () => {
      active = false;
      document.removeEventListener("visibilitychange", handleVisibilityChange);
      unlisteners.forEach((fn) => fn());
    };
  }, []);

  // Hydrate Live Assistance LLM state (read-only settings, credential status, active conversation)
  useEffect(() => {
    if (!withAssistant) return;
    let active = true;
    const unlisteners = [];

    const hydrate = async () => {
      const [settingsRes, credsRes, convRes, profileRes] = await Promise.allSettled([
        loadAppSettings(),
        listProviderCredentialStatuses(),
        loadConversations(),
        loadProfile(),
      ]);
      if (!active) return;

      if (profileRes.status === "fulfilled" && profileRes.value) {
        setProfileSummary({
          enabled: Boolean(profileRes.value.enabled),
          active_sections: Array.isArray(profileRes.value.active_sections)
            ? profileRes.value.active_sections
            : [],
        });
      }

      if (settingsRes.status === "fulfilled" && settingsRes.value?.settings) {
        setProviderConfig(readProviderConfigFromStoredSettings(settingsRes.value.settings));
        const nextTheme = settingsRes.value.settings.theme;
        if (nextTheme === "light" || nextTheme === "dark") {
          document.documentElement.dataset.theme = nextTheme;
          setTheme(nextTheme);
        }
        setLiveTransparencyState(
          normalizeLiveTransparency(settingsRes.value.settings.live_transparency),
        );
      }

      if (credsRes.status === "fulfilled" && Array.isArray(credsRes.value)) {
        const seq = ++credSeqRef.current;
        if (seq === credSeqRef.current) {
          const map = {};
          for (const item of credsRes.value) {
            if (item?.provider) map[item.provider] = Boolean(item.has_key);
          }
          setCredentialMap(map);
        }
      }

      if (convRes.status === "fulfilled" && convRes.value?.conversations?.length > 0) {
        const targetId = convRes.value.active_conversation_id;
        const found =
          convRes.value.conversations.find((c) => c.id === targetId) ||
          convRes.value.conversations[0];
        const hydrated = fromStoredConversation(found);
        setConversationId(hydrated.id);
        setConversationTitle(hydrated.title);
        setMessages(hydrated.messages);
      }
    };

    const setupListeners = async () => {
      try {
        const stopStream = await listen("llm-stream-event", (event) => {
          const payload = event.payload;
          if (!active || !payload?.request_id) return;
          const reqId = payload.request_id;
          const isTerminal =
            payload.status === "completed" ||
            payload.status === "cancelled" ||
            payload.status === "error";

          setMessages((prev) => {
            if (!prev.some((m) => m.requestId === reqId)) return prev;
            const next = prev.map((msg) => {
              if (msg.requestId !== reqId) return msg;
              if (payload.status === "delta") {
                return {
                  ...msg,
                  text: `${msg.text}${payload.delta}`,
                  streaming: true,
                  routedVia: payload.routed_via || msg.routedVia,
                  model: payload.model || msg.model,
                };
              }
              if (payload.status === "started") {
                return {
                  ...msg,
                  streaming: true,
                  routedVia: payload.routed_via || msg.routedVia,
                  model: payload.model || msg.model,
                };
              }
              if (payload.status === "completed") {
                return {
                  ...msg,
                  streaming: false,
                  interrupted: false,
                  routedVia: payload.routed_via || msg.routedVia,
                  model: payload.model || msg.model,
                };
              }
              if (payload.status === "cancelled") {
                return {
                  ...msg,
                  streaming: false,
                  interrupted: true,
                  sender: msg.text ? "assistant" : "notice",
                  text: msg.text || "Generation stopped.",
                };
              }
              if (payload.status === "error") {
                return {
                  ...msg,
                  streaming: false,
                  interrupted: true,
                  sender: msg.text ? "assistant" : "notice",
                  text: msg.text
                    ? `${msg.text}\n\n[Error: ${payload.error || "Provider error"}]`
                    : payload.error || "Provider request failed.",
                };
              }
              return msg;
            });

            if (isTerminal && conversationRef.current.id) {
              saveConversationMessages(
                conversationRef.current.id,
                conversationRef.current.title,
                toStoredMessages(next),
              )
                .then(() => {
                  emit("conversations-updated", { sender: "live", at: Date.now() }).catch(() => {});
                })
                .catch(() => {});
            }

            return next;
          });

          if (payload.status === "completed") {
            const pId = payload.provider || providerConfigRef.current.provider;
            setProviderTestStatuses((prev) => ({ ...prev, [pId]: "connected" }));
            emit("provider-status-updated", {
              sender: "live",
              provider: pId,
              test_status: "connected",
              at: Date.now(),
            }).catch(() => {});
          }

          if (isTerminal && activeRequestIdRef.current === reqId) {
            activeRequestIdRef.current = null;
            setStreaming(false);
          }
        });
        if (active) unlisteners.push(stopStream);
        else stopStream();

        const stopConv = await listen("conversations-updated", async (event) => {
          // Ignore self-emitted echoes and never overwrite an active stream in this window.
          if (event.payload?.sender === "live" || activeRequestIdRef.current) return;
          try {
            const snap = await loadConversations();
            if (!active || !snap?.conversations?.length) return;
            const found =
              snap.conversations.find((c) => c.id === snap.active_conversation_id) ||
              snap.conversations[0];
            const hydrated = fromStoredConversation(found);
            setConversationId(hydrated.id);
            setConversationTitle(hydrated.title);
            setMessages(hydrated.messages);
          } catch {
            // Ignore transient reload failure
          }
        });
        if (active) unlisteners.push(stopConv);
        else stopConv();

        const stopCredUpdate = await listen("credential-status-updated", () => {
          refreshCredentialStatus();
        });
        if (active) unlisteners.push(stopCredUpdate);
        else stopCredUpdate();

        const stopProviderStatus = await listen("provider-status-updated", (event) => {
          const payload = event.payload;
          if (!active || !payload || payload.sender === "live") return;
          if (typeof payload.has_key === "boolean" && payload.provider) {
            credSeqRef.current += 1;
            setCredentialMap((prev) => ({ ...prev, [payload.provider]: payload.has_key }));
          }
          if (payload.test_status && payload.provider) {
            setProviderTestStatuses((prev) => ({
              ...prev,
              [payload.provider]: payload.test_status,
            }));
          }
          if (payload.provider) {
            const meta = getProviderMeta(payload.provider);
            setProviderConfig((prev) => ({
              provider: payload.provider,
              base_url:
                payload.base_url !== undefined
                  ? payload.base_url
                  : prev.provider === payload.provider
                    ? prev.base_url
                    : meta.defaultBaseUrl,
              model:
                payload.model !== undefined
                  ? payload.model
                  : prev.provider === payload.provider
                    ? prev.model
                    : meta.defaultModel,
              requires_api_key: meta.requiresApiKey,
            }));
            // Re-read persisted settings when provider switched so endpoint/model stay exact.
            if (payload.base_url === undefined || payload.model === undefined) {
              loadAppSettings()
                .then((res) => {
                  if (active && res?.settings) {
                    setProviderConfig(readProviderConfigFromStoredSettings(res.settings));
                  }
                })
                .catch(() => {});
            }
          }
        });
        if (active) unlisteners.push(stopProviderStatus);
        else stopProviderStatus();

        const stopProfile = await listen("profile-updated", (event) => {
          const payload = event.payload;
          if (!active || !payload) return;
          setProfileSummary({
            enabled: Boolean(payload.enabled),
            active_sections: Array.isArray(payload.active_sections)
              ? payload.active_sections
              : [],
          });
        });
        if (active) unlisteners.push(stopProfile);
        else stopProfile();

        const stopTheme = await listen("theme-updated", (event) => {
          const nextTheme = event.payload?.theme;
          if (active && (nextTheme === "light" || nextTheme === "dark")) {
            document.documentElement.dataset.theme = nextTheme;
            setTheme(nextTheme);
          }
        });
        if (active) unlisteners.push(stopTheme);
        else stopTheme();

        const stopTransparency = await listen("live-transparency-updated", (event) => {
          const nextVal = event.payload?.transparency;
          if (active && nextVal !== undefined) {
            setLiveTransparencyState(normalizeLiveTransparency(nextVal));
          }
        });
        if (active) unlisteners.push(stopTransparency);
        else stopTransparency();
      } catch {
        // Outside Tauri runtime
      }
    };

    hydrate();
    setupListeners();

    return () => {
      active = false;
      unlisteners.forEach((fn) => fn());
    };
  }, [refreshCredentialStatus, withAssistant]);

  const toggleSession = useCallback(async () => {
    setSessionBusy(true);
    setActionError(null);
    setTxLifecycle((prev) => ({ ...prev, error: null }));
    try {
      const nextOverlay = await toggleSessionCapture();
      if (nextOverlay) setOverlayState(nextOverlay);
      const st = await getAudioCaptureStatus();
      if (st) setCaptureStatus(st);
    } catch (err) {
      const msg = err?.message || String(err);
      setActionError(msg);
      setTxLifecycle((prev) => ({ ...prev, error: msg }));
    } finally {
      setSessionBusy(false);
    }
  }, []);

  const toggleMic = useCallback(async () => {
    setMicBusy(true);
    setActionError(null);
    try {
      const nextOverlay = await toggleMicCapture();
      if (nextOverlay) setOverlayState(nextOverlay);
      const st = await getAudioCaptureStatus();
      if (st) setCaptureStatus(st);
    } catch (err) {
      setActionError(err?.message || String(err));
    } finally {
      setMicBusy(false);
    }
  }, []);

  const toggleSystemAudio = useCallback(async () => {
    setSystemBusy(true);
    setActionError(null);
    try {
      const nextOverlay = await toggleSystemAudioCapture();
      if (nextOverlay) setOverlayState(nextOverlay);
      const st = await getAudioCaptureStatus();
      if (st) setCaptureStatus(st);
    } catch (err) {
      setActionError(err?.message || String(err));
    } finally {
      setSystemBusy(false);
    }
  }, []);

  const sendQuestion = useCallback(
    async (rawText, { label } = {}) => {
      const trimmed = String(rawText || "").trim();
      if (!trimmed) {
        return { ok: false, error: "Enter text before asking AI." };
      }
      if (activeRequestIdRef.current) {
        return {
          ok: false,
          busy: true,
          error: "An AI response is already in progress. Please wait or stop it first.",
        };
      }

      const timestamp = formatClock();
      const userMsg = {
        id: `msg-${Date.now()}-u`,
        sender: "user",
        text: label || trimmed,
        timestamp,
        created_at_ms: Date.now(),
      };

      const activeMeta = getProviderMeta(providerConfig.provider);
      if (!activeMeta.implemented) {
        const errorText = `Provider "${providerConfig.provider}" is not implemented yet. Select an implemented provider in AI Providers.`;
        const noticeMsg = {
          id: `msg-${Date.now()}-n`,
          sender: "notice",
          text: errorText,
          timestamp,
          created_at_ms: Date.now(),
        };
        setMessages((prev) => [...prev, userMsg, noticeMsg]);
        return { ok: false, error: errorText };
      }

      const activeHasKey = Boolean(credentialMap[activeMeta.id]);
      if (activeMeta.requiresApiKey && !activeHasKey) {
        const errorText = `No ${activeMeta.name} API key stored yet. Open the dashboard → AI Providers, save your key in Windows Credential Manager, and try again.`;
        const noticeMsg = {
          id: `msg-${Date.now()}-n`,
          sender: "notice",
          text: errorText,
          timestamp,
          created_at_ms: Date.now(),
        };
        setMessages((prev) => [...prev, userMsg, noticeMsg]);
        return { ok: false, error: errorText };
      }

      if (!String(providerConfig.model || "").trim()) {
        const errorText = `No model selected for ${activeMeta.name}. Open the dashboard → AI Providers to select or enter a model ID.`;
        const noticeMsg = {
          id: `msg-${Date.now()}-n`,
          sender: "notice",
          text: errorText,
          timestamp,
          created_at_ms: Date.now(),
        };
        setMessages((prev) => [...prev, userMsg, noticeMsg]);
        return { ok: false, error: errorText };
      }

      const prior = conversationRef.current.messages
        .filter((m) => (m.sender === "user" || m.sender === "assistant") && m.text)
        .map((m) => ({
          role: m.sender === "user" ? "user" : "assistant",
          content: m.text,
        }));

      const requestId = `live-llm-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      const assistantMsg = {
        id: `msg-${Date.now()}-a`,
        requestId,
        sender: "assistant",
        text: "",
        streaming: true,
        timestamp,
        created_at_ms: Date.now(),
      };

      const activeId = conversationRef.current.id;
      const activeTitle = conversationRef.current.title || "Current session";
      const persistedUserList = [...conversationRef.current.messages, userMsg];

      activeRequestIdRef.current = requestId;
      setStreaming(true);
      setMessages((prev) => [...prev, userMsg, assistantMsg]);

      if (activeId) {
        saveConversationMessages(activeId, activeTitle, toStoredMessages(persistedUserList))
          .then(() => {
            emit("conversations-updated", { sender: "live", at: Date.now() }).catch(() => {});
          })
          .catch(() => {});
      }

      try {
        await startLlmStream(
          {
            provider: activeMeta.id,
            base_url: providerConfig.base_url || activeMeta.defaultBaseUrl,
            model: providerConfig.model || activeMeta.defaultModel,
            // Rust resolves stored key directly from Windows Credential Manager (never for Ollama).
            api_key: null,
            timeout_secs: 30,
          },
          {
            request_id: requestId,
            messages: [...prior, { role: "user", content: trimmed }],
            use_profile_context: true,
            context_mode: "live_insights",
          },
        );
        return { ok: true, requestId };
      } catch (err) {
        const msg = err?.message || String(err);
        activeRequestIdRef.current = null;
        setStreaming(false);
        setMessages((prev) =>
          prev.map((m) =>
            m.requestId === requestId
              ? { ...m, sender: "notice", streaming: false, interrupted: true, text: msg }
              : m,
          ),
        );
        return { ok: false, error: msg };
      }
    },
    [credentialMap, providerConfig],
  );

  const stopGeneration = useCallback(async () => {
    const reqId = activeRequestIdRef.current;
    if (!reqId) return;
    try {
      await cancelLlmRequest(reqId);
    } catch {
      // Ignore cancel race if request just finished
    }
  }, []);

  const persistLiveTransparency = useCallback((value) => {
    const clamped = normalizeLiveTransparency(value);
    if (transparencySaveTimerRef.current) {
      clearTimeout(transparencySaveTimerRef.current);
      transparencySaveTimerRef.current = null;
    }
    setLiveTransparency(clamped).catch(() => {});
  }, []);

  const setLiveTransparencyValue = useCallback((value, { immediate = false } = {}) => {
    const clamped = normalizeLiveTransparency(value);
    setLiveTransparencyState(clamped);
    if (transparencySaveTimerRef.current) {
      clearTimeout(transparencySaveTimerRef.current);
      transparencySaveTimerRef.current = null;
    }
    if (immediate) {
      setLiveTransparency(clamped).catch(() => {});
    } else {
      transparencySaveTimerRef.current = setTimeout(() => {
        transparencySaveTimerRef.current = null;
        setLiveTransparency(clamped).catch(() => {});
      }, 150);
    }
  }, []);

  useEffect(() => {
    return () => {
      if (transparencySaveTimerRef.current) {
        clearTimeout(transparencySaveTimerRef.current);
      }
    };
  }, []);

  const sessionActive = Boolean(captureStatus.mic_active || captureStatus.system_audio_active);
  const providerStatus = useMemo(() => {
    const meta = getProviderMeta(providerConfig.provider);
    return deriveProviderStatus({
      provider: providerConfig.provider,
      implemented: meta.implemented,
      requiresApiKey: meta.requiresApiKey,
      hasStoredKey: Boolean(credentialMap[providerConfig.provider]),
      hasInlineKey: false,
      testStatus: providerTestStatuses[providerConfig.provider] || "untested",
      model: providerConfig.model,
    });
  }, [credentialMap, providerConfig.model, providerConfig.provider, providerTestStatuses]);
  const providerReady = providerStatus.canSend;

  return {
    micActive: Boolean(captureStatus.mic_active),
    systemAudioActive: Boolean(captureStatus.system_audio_active),
    sessionActive,
    sessionBusy,
    micBusy,
    systemBusy,
    sessionStartedAtMs: overlayState.session_started_at_ms || 0,
    privacyApplied: Boolean(overlayState.privacy_applied),
    actionError: actionError || captureStatus.error,
    toggleSession,
    toggleMic,
    toggleSystemAudio,
    transcripts,
    latestSegment: transcripts.length > 0 ? transcripts[transcripts.length - 1] : null,
    transcriptionState,
    transcriptionInitStage,
    transcriptionError,
    sessionState: txLifecycle.sessionState,
    engineState: txLifecycle.engineState,
    activeEngine: txLifecycle.activeEngine,
    loadedModelId: txLifecycle.loadedModelId,
    activeLanguage: txLifecycle.activeLanguage,
    messages,
    streaming,
    providerConfig,
    providerStatus,
    providerReady,
    profileSummary,
    theme,
    liveTransparency,
    setLiveTransparencyValue,
    persistLiveTransparency,
    sendQuestion,
    stopGeneration,
  };
}
