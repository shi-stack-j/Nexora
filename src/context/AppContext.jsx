import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { emit, listen } from "@tauri-apps/api/event";
import {
  cancelLlmRequest,
  cancelModelDownload,
  cancelStreamingModelDownload,
  clearConversationMessages,
  createConversation,
  deleteConversation,
  deleteProviderApiKey,
  downloadStreamingModel,
  downloadWhisperModel,
  focusMainWindow,
  getAppStatus,
  getAudioCaptureStatus,
  getLlmProviders,
  getModelStatus,
  getOverlaySessionState,
  getPipelineDiagnostics,
  getProviderHealth,
  getStreamingModelStatus,
  getTranscript,
  getTranscriptionMetrics,
  getWindowStatus,
  hideLivePanel,
  hideWidgetWindow,
  initModelManager,
  initStreamingAsr,
  listAudioDevices,
  listModelCatalog,
  listProviderCredentialStatuses,
  listStreamingModels,
  listWhisperModels,
  loadAppSettings,
  loadConversations,
  openLivePanel,
  openWidgetWindow,
  addKnowledgeEntry,
  resetProviderHealth,
  deleteJobDescription,
  deleteKnowledgeEntry,
  deleteResume,
  loadProfile,
  previewProfileContext,
  saveCustomInstructions,
  saveJobDescriptionMeta,
  saveJobDescriptionText,
  savePersonalBackground,
  saveResumeText,
  setAsrEngine,
  setProfileEnabled,
  updateKnowledgeEntry,
  uploadJobDescription,
  uploadKnowledgeDocument,
  uploadResume,
  renameConversation,
  saveAppSettings,
  saveConversationMessages,
  sendLlmCompletion,
  setActiveConversation,
  setAlwaysOnTop,
  setCloseToTray,
  setProviderApiKey,
  setScreenPrivacy,
  setSessionTimer,
  setTranscriptionLanguage,
  setTranscriptionPrompt,
  startCompleteSession,
  startLlmStream,
  startMicrophone,
  startSystemAudio,
  startTranscription,
  startTranscriptionPipeline,
  stopCompleteSession,
  stopMicrophone,
  stopSystemAudio,
  stopTranscription,
  stopTranscriptionPipeline,
  testLlmConnection,
  toggleLivePanel,
  toggleSessionCapture,
  toggleWidgetWindow,
  updateGlobalShortcuts,
} from "../services/tauri";
import { deriveProviderStatus } from "../utils/providerStatus";
import {
  buildProviderConfigFromAiSettings,
  getProviderMeta,
} from "../utils/providerConfig";
import {
  DEFAULT_LIVE_TRANSPARENCY,
  normalizeLiveTransparency,
} from "../utils/liveTransparency";
import {
  mergeTranscriptBatch,
  mergeTranscriptSegment,
  normalizeTranscriptPayload,
} from "../utils/transcriptState";

const AppContext = createContext(null);

function formatTime(date = new Date()) {
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function createEmptySession(title = "New session") {
  const id = `session-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
  return {
    id,
    title,
    createdAt: formatTime(),
    messages: [],
  };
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
    title: conv.title || "New session",
    createdAt: conv.created_at || formatTime(new Date(conv.created_at_ms || Date.now())),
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

export function AppProvider({ children }) {
  const [activeNav, setActiveNav] = useState("assistant");
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);

  // Toast notifications
  const [toasts, setToasts] = useState([]);
  const toastTimers = useRef(new Map());

  const dismissToast = useCallback((id) => {
    const timer = toastTimers.current.get(id);
    if (timer) {
      clearTimeout(timer);
      toastTimers.current.delete(id);
    }
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const addToast = useCallback(
    ({ tone = "info", title, message, duration = 3800 }) => {
      const id = `toast-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      setToasts((prev) => [...prev.slice(-3), { id, tone, title, message }]);
      if (duration > 0) {
        const timer = setTimeout(() => dismissToast(id), duration);
        toastTimers.current.set(id, timer);
      }
      return id;
    },
    [dismissToast],
  );

  useEffect(() => {
    const timers = toastTimers.current;
    return () => {
      timers.forEach((timer) => clearTimeout(timer));
      timers.clear();
    };
  }, []);

  // Backend app status (real get_app_status command)
  const [appStatus, setAppStatus] = useState(null);
  const [appStatusError, setAppStatusError] = useState(null);
  const [appStatusLoading, setAppStatusLoading] = useState(true);

  const refreshAppStatus = useCallback(async () => {
    setAppStatusLoading(true);
    setAppStatusError(null);
    try {
      const status = await getAppStatus();
      setAppStatus(status);
    } catch (err) {
      setAppStatus(null);
      setAppStatusError(err?.message || String(err));
    } finally {
      setAppStatusLoading(false);
    }
  }, []);

  useEffect(() => {
    refreshAppStatus();
  }, [refreshAppStatus]);

  // Audio devices & capture state
  const [audioDevices, setAudioDevices] = useState([]);
  const [devicesLoading, setDevicesLoading] = useState(false);
  const [selectedMic, setSelectedMic] = useState(null);
  const [selectedSystemDevice, setSelectedSystemDevice] = useState(null);

  const [captureStatus, setCaptureStatus] = useState({
    mic_active: false,
    system_audio_active: false,
    error: null,
    sample_rate: 16000,
    channels: 1,
  });

  const refreshCaptureStatus = useCallback(async () => {
    try {
      const status = await getAudioCaptureStatus();
      if (status) {
        setCaptureStatus((prev) => ({
          ...prev,
          ...status,
        }));
      }
    } catch {
      // Ignore silent background polling failure when running outside Tauri runtime
    }
  }, []);

  const refreshAudioDevices = useCallback(async (notify = false) => {
    setDevicesLoading(true);
    try {
      const devices = await listAudioDevices();
      const safeDevices = Array.isArray(devices) ? devices : [];
      setAudioDevices(safeDevices);

      setSelectedMic((current) => {
        if (current && safeDevices.some((d) => d.name === current.name && d.device_type === "input")) {
          return current;
        }
        if (preferredMicRef.current) {
          const preferred = safeDevices.find(
            (d) => d.device_type === "input" && d.name === preferredMicRef.current,
          );
          if (preferred) return preferred;
        }
        return (
          safeDevices.find((d) => d.device_type === "input" && d.is_default) ||
          safeDevices.find((d) => d.device_type === "input") ||
          null
        );
      });

      setSelectedSystemDevice((current) => {
        if (current && safeDevices.some((d) => d.name === current.name && d.device_type === "output")) {
          return current;
        }
        if (preferredSystemRef.current) {
          const preferred = safeDevices.find(
            (d) => d.device_type === "output" && d.name === preferredSystemRef.current,
          );
          if (preferred) return preferred;
        }
        return (
          safeDevices.find((d) => d.device_type === "output" && d.is_default) ||
          safeDevices.find((d) => d.device_type === "output") ||
          null
        );
      });

      setCaptureStatus((prev) => ({ ...prev, error: null }));
      await refreshCaptureStatus();
      if (notify) {
        addToast({
          tone: "success",
          title: "Devices refreshed",
          message: `Detected ${safeDevices.length} audio device${safeDevices.length === 1 ? "" : "s"}.`,
        });
      }
    } catch (err) {
      const msg = err?.message || String(err);
      setCaptureStatus((prev) => ({ ...prev, error: msg }));
      if (notify) {
        addToast({ tone: "danger", title: "Device scan failed", message: msg });
      }
    } finally {
      setDevicesLoading(false);
    }
  }, [addToast, refreshCaptureStatus]);

  useEffect(() => {
    refreshAudioDevices(false);
    const interval = setInterval(refreshCaptureStatus, 2500);
    return () => clearInterval(interval);
  }, [refreshAudioDevices, refreshCaptureStatus]);

  // Sessions & messages (hydrated from and persisted to local conversations.json)
  const initialSessionRef = useRef(null);
  if (!initialSessionRef.current) {
    initialSessionRef.current = createEmptySession("Current session");
  }
  const [sessions, setSessions] = useState([initialSessionRef.current]);
  const [activeSessionId, setActiveSessionId] = useState(initialSessionRef.current.id);
  const sessionsRef = useRef(sessions);
  useEffect(() => {
    sessionsRef.current = sessions;
  }, [sessions]);

  // Persistence & Windows Credential Manager tracking refs/state
  const preferredMicRef = useRef(null);
  const preferredSystemRef = useRef(null);
  const settingsHydratedRef = useRef(false);
  const settingsSaveTimerRef = useRef(null);
  const credSeqRef = useRef(0);
  const [credentialStatuses, setCredentialStatuses] = useState({});
  const [credentialBusy, setCredentialBusy] = useState(false);
  const [profile, setProfile] = useState(null);
  const [profileBusy, setProfileBusy] = useState(false);

  const broadcastProviderStatus = useCallback((payload) => {
    emit("provider-status-updated", {
      sender: "main",
      at: Date.now(),
      ...payload,
    }).catch(() => {});
  }, []);

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeSessionId) || sessions[0],
    [sessions, activeSessionId],
  );

  const messages = activeSession ? activeSession.messages : [];

  const createNewSession = useCallback(async () => {
    try {
      const created = await createConversation("New session");
      const next = fromStoredConversation(created);
      setSessions((prev) => [next, ...prev.filter((s) => s.id !== next.id)]);
      setActiveSessionId(next.id);
      setActiveNav("assistant");
      setMobileMenuOpen(false);
      emit("conversations-updated", { at: Date.now() }).catch(() => {});
      return next.id;
    } catch {
      const next = createEmptySession("New session");
      setSessions((prev) => [next, ...prev]);
      setActiveSessionId(next.id);
      setActiveNav("assistant");
      setMobileMenuOpen(false);
      return next.id;
    }
  }, []);

  const selectSession = useCallback((sessionId) => {
    setActiveSessionId(sessionId);
    setActiveNav("assistant");
    setMobileMenuOpen(false);
    setActiveConversation(sessionId).catch(() => {});
  }, []);

  const renameSession = useCallback(
    async (sessionId, newTitle) => {
      const trimmed = newTitle.trim();
      if (!trimmed) return;
      setSessions((prev) =>
        prev.map((s) => (s.id === sessionId ? { ...s, title: trimmed } : s)),
      );
      try {
        await renameConversation(sessionId, trimmed);
        emit("conversations-updated", { at: Date.now() }).catch(() => {});
      } catch (err) {
        addToast({
          tone: "danger",
          title: "Rename failed",
          message: err?.message || String(err),
        });
      }
    },
    [addToast],
  );

  const deleteSession = useCallback(
    async (sessionId) => {
      try {
        const snapshot = await deleteConversation(sessionId);
        if (snapshot && Array.isArray(snapshot.conversations)) {
          const restored = snapshot.conversations.map(fromStoredConversation);
          setSessions(restored);
          setActiveSessionId(snapshot.active_conversation_id);
          emit("conversations-updated", { at: Date.now() }).catch(() => {});
          return;
        }
      } catch {
        // Fallback to local state removal if running outside Tauri
      }
      setSessions((prev) => {
        const remaining = prev.filter((s) => s.id !== sessionId);
        if (remaining.length === 0) {
          const fallback = createEmptySession("Current session");
          setActiveSessionId(fallback.id);
          return [fallback];
        }
        if (sessionId === activeSessionId) {
          setActiveSessionId(remaining[0].id);
        }
        return remaining;
      });
    },
    [activeSessionId],
  );

  // Non-secret provider settings persist in settings.json; API keys stay in Windows Credential Manager (never persisted in JSON).
  const [aiSettings, setAiSettings] = useState({
    provider: "freellmapi",
    freellmapiKey: "",
    freellmapiEndpoint: "http://localhost:3001/v1",
    freellmapiModel: "auto",
    openaiKey: "",
    openaiEndpoint: "https://api.openai.com/v1",
    openaiModel: "",
    groqKey: "",
    groqEndpoint: "https://api.groq.com/openai/v1",
    groqModel: "",
    openrouterKey: "",
    openrouterEndpoint: "https://openrouter.ai/api/v1",
    openrouterModel: "",
    ollamaEndpoint: "http://127.0.0.1:11434",
    ollamaModel: "",
    geminiKey: "",
    geminiEndpoint: "https://generativelanguage.googleapis.com/v1beta",
    geminiModel: "",
    anthropicKey: "",
    anthropicEndpoint: "https://api.anthropic.com",
    anthropicModel: "",
    deepseekKey: "",
    deepseekEndpoint: "https://api.deepseek.com",
    deepseekModel: "",
    mistralKey: "",
    mistralEndpoint: "https://api.mistral.ai/v1",
    mistralModel: "",
    xaiKey: "",
    xaiEndpoint: "https://api.x.ai/v1",
    xaiModel: "",
    togetherKey: "",
    togetherEndpoint: "https://api.together.xyz/v1",
    togetherModel: "",
    cerebrasKey: "",
    cerebrasEndpoint: "https://api.cerebras.ai/v1",
    cerebrasModel: "",
    fireworksKey: "",
    fireworksEndpoint: "https://api.fireworks.ai/inference/v1",
    fireworksModel: "",
    perplexityKey: "",
    perplexityEndpoint: "https://api.perplexity.ai",
    perplexityModel: "sonar",
    customEndpoint: "",
    customModel: "",
    customKey: "",
    status: "untested",
  });
  const [providerTestStatuses, setProviderTestStatuses] = useState({});
  const [discoveredModels, setDiscoveredModels] = useState({});
  const [llmProviders, setLlmProviders] = useState([]);
  const [providerTesting, setProviderTesting] = useState(false);
  const [providerTestResult, setProviderTestResult] = useState(null);
  const [providerHealth, setProviderHealth] = useState({});
  const [assistantStreaming, setAssistantStreaming] = useState(false);
  const [activeLlmRequestId, setActiveLlmRequestId] = useState(null);
  const activeLlmRequestRef = useRef(null);
  const llmRequestSessionRef = useRef(new Map());
  const aiProviderRef = useRef(aiSettings.provider);
  useEffect(() => {
    aiProviderRef.current = aiSettings.provider;
  }, [aiSettings.provider]);

  const setProviderTestStatus = useCallback((providerId, status) => {
    if (!providerId) return;
    setProviderTestStatuses((prev) => ({ ...prev, [providerId]: status }));
    if (aiProviderRef.current === providerId) {
      setAiSettings((prev) => (prev.status === status ? prev : { ...prev, status }));
    }
  }, []);

  // Sends messages through the real Rust LLM backend when FreeLLMAPI is configured.
  const sendMessage = useCallback(
    async (text) => {
      const trimmed = text.trim();
      if (!trimmed) return;

      const timestamp = formatTime();
      const createdAtMs = Date.now();
      const userMsg = {
        id: `msg-${createdAtMs}-u`,
        sender: "user",
        text: trimmed,
        timestamp,
        created_at_ms: createdAtMs,
      };

      const sessionObj = sessions.find((s) => s.id === activeSessionId);
      const priorMessages = (sessionObj?.messages || [])
        .filter((m) => (m.sender === "user" || m.sender === "assistant") && m.text)
        .map((m) => ({
          role: m.sender === "user" ? "user" : "assistant",
          content: m.text,
        }));

      const isFirst = !sessionObj || sessionObj.messages.length === 0;
      const derivedTitle = isFirst
        ? trimmed.length > 32
          ? `${trimmed.slice(0, 32)}…`
          : trimmed
        : sessionObj.title;

      const pushMessages = (extraMsgs, persistList) => {
        setSessions((prev) =>
          prev.map((session) => {
            if (session.id !== activeSessionId) return session;
            return {
              ...session,
              title: derivedTitle,
              messages: [...session.messages, userMsg, ...extraMsgs],
            };
          }),
        );
        if (persistList) {
          saveConversationMessages(activeSessionId, derivedTitle, toStoredMessages(persistList)).catch(
            () => {},
          );
        }
      };

      const activeMeta = getProviderMeta(aiSettings.provider);
      if (!activeMeta.implemented) {
        const noticeMsg = {
          id: `msg-${Date.now()}-n`,
          sender: "notice",
          text: `Provider "${aiSettings.provider}" is not implemented yet. Select an active provider in AI Providers to send live requests.`,
          timestamp,
          created_at_ms: Date.now(),
        };
        pushMessages([noticeMsg], [...(sessionObj?.messages || []), userMsg, noticeMsg]);
        return;
      }

      const inlineKey = activeMeta.keyField ? String(aiSettings[activeMeta.keyField] || "").trim() : "";
      const hasStoredKey = Boolean(credentialStatuses?.[activeMeta.id]?.has_key);
      if (activeMeta.requiresApiKey && !inlineKey && !hasStoredKey) {
        const noticeMsg = {
          id: `msg-${Date.now()}-n`,
          sender: "notice",
          text: `Enter and save your ${activeMeta.name} API key in AI Providers before sending a message.`,
          timestamp,
          created_at_ms: Date.now(),
        };
        pushMessages([noticeMsg], [...(sessionObj?.messages || []), userMsg, noticeMsg]);
        return;
      }

      const reqConfig = buildProviderConfigFromAiSettings(aiSettings);
      if (!reqConfig.model) {
        const noticeMsg = {
          id: `msg-${Date.now()}-n`,
          sender: "notice",
          text: `Select or enter a ${activeMeta.name} model ID in AI Providers before sending a message.`,
          timestamp,
          created_at_ms: Date.now(),
        };
        pushMessages([noticeMsg], [...(sessionObj?.messages || []), userMsg, noticeMsg]);
        return;
      }

      const requestId = `llm-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      const assistantMsg = {
        id: `msg-${Date.now()}-a`,
        requestId,
        sender: "assistant",
        text: "",
        streaming: true,
        timestamp,
        created_at_ms: Date.now(),
      };

      llmRequestSessionRef.current.set(requestId, activeSessionId);
      activeLlmRequestRef.current = requestId;
      setActiveLlmRequestId(requestId);
      setAssistantStreaming(true);
      // Persist user message immediately so an abrupt crash mid-stream never loses user input or corrupts history.
      pushMessages([assistantMsg], [...(sessionObj?.messages || []), userMsg]);

      try {
        await startLlmStream(
          reqConfig,
          {
            request_id: requestId,
            messages: [...priorMessages, { role: "user", content: trimmed }],
            use_profile_context: true,
            context_mode: "assistant",
          },
        );
      } catch (err) {
        const msg = err?.message || String(err);
        llmRequestSessionRef.current.delete(requestId);
        if (activeLlmRequestRef.current === requestId) {
          activeLlmRequestRef.current = null;
          setActiveLlmRequestId(null);
          setAssistantStreaming(false);
        }
        const updatedMsgs = (sessionsRef.current.find((s) => s.id === activeSessionId)?.messages || []).map(
          (m) =>
            m.requestId === requestId
              ? { ...m, sender: "notice", streaming: false, interrupted: true, text: msg }
              : m,
        );
        setSessions((prev) =>
          prev.map((session) =>
            session.id !== activeSessionId ? session : { ...session, messages: updatedMsgs },
          ),
        );
        saveConversationMessages(activeSessionId, derivedTitle, toStoredMessages(updatedMsgs)).catch(
          () => {},
        );
        addToast({ tone: "danger", title: "Assistant error", message: msg });
      }
    },
    [activeSessionId, addToast, aiSettings, credentialStatuses, sessions],
  );

  const clearMessages = useCallback(() => {
    setSessions((prev) =>
      prev.map((session) =>
        session.id === activeSessionId
          ? { ...session, title: "New session", messages: [] }
          : session,
      ),
    );
    clearConversationMessages(activeSessionId).catch(() => {});
    addToast({
      tone: "info",
      title: "Session cleared",
      message: "Messages removed from this saved conversation.",
    });
  }, [activeSessionId, addToast]);

  // Live transcription & Whisper model management state (real Tauri IPC/events)
  const [transcripts, setTranscripts] = useState({ mic: [], system: [] });
  const [activeLanguage, setActiveLanguageState] = useState("Hinglish");
  const [initialPrompt, setInitialPromptState] = useState("");
  const [selectedModel, setSelectedModel] = useState("base");
  const [modelCatalog, setModelCatalog] = useState([]);
  const [downloadStates, setDownloadStates] = useState({});
  const [asrEngine, setAsrEngineState] = useState("whisper"); // "whisper" | "sherpa_onnx_streaming"
  const [streamingModelId, setStreamingModelId] = useState("zipformer-en-2023-06-26");
  const [streamingCatalog, setStreamingCatalog] = useState([]);
  const [streamingStatus, setStreamingStatus] = useState(null);
  const [streamingDownloadStates, setStreamingDownloadStates] = useState({});
  const [streamingInitStage, setStreamingInitStage] = useState(null);
  const streamingInitInFlightRef = useRef(false);
  const [transcriptionActive, setTranscriptionActive] = useState(false);
  const [transcriptionBusy, setTranscriptionBusy] = useState(false);
  const [transcriptionStatus, setTranscriptionStatus] = useState("idle"); // idle | initializing | ready | error
  const [transcriptionError, setTranscriptionError] = useState(null);
  const [modelStatus, setModelStatus] = useState(null);
  const [pipelineDiagnostics, setPipelineDiagnostics] = useState(null);
  const diagInFlightRef = useRef(false);
  const initInFlightRef = useRef(false);
  const stopInFlightRef = useRef(false);
  const downloadInFlightRef = useRef(new Set());
  const [transcriptionMetrics, setTranscriptionMetrics] = useState({
    queue_depth: 0,
    max_queue_depth: 0,
    dropped_chunks: 0,
    inference_count: 0,
  });

  const refreshModelCatalog = useCallback(async () => {
    try {
      const catalog = await listModelCatalog();
      if (Array.isArray(catalog)) {
        setModelCatalog(catalog);
      }
      return catalog;
    } catch {
      return [];
    }
  }, []);

  const refreshModelStatus = useCallback(
    async (modelName = selectedModel) => {
      try {
        const status = await getModelStatus(modelName);
        if (status) {
          setModelStatus(status);
        }
        return status;
      } catch {
        return null;
      }
    },
    [selectedModel],
  );

  useEffect(() => {
    refreshModelCatalog();
  }, [refreshModelCatalog]);

  useEffect(() => {
    refreshModelStatus(selectedModel);
  }, [selectedModel, refreshModelStatus]);

  const refreshStreamingCatalog = useCallback(async () => {
    try {
      const catalog = await listStreamingModels();
      if (Array.isArray(catalog)) setStreamingCatalog(catalog);
      return catalog;
    } catch {
      return [];
    }
  }, []);

  const refreshStreamingStatus = useCallback(
    async (modelId = streamingModelId) => {
      try {
        const st = await getStreamingModelStatus(modelId);
        if (st) {
          setStreamingStatus(st);
          if (st.active_engine === "sherpa_onnx_streaming" || st.active_engine === "whisper") {
            setAsrEngineState(st.active_engine);
          }
        }
        return st;
      } catch {
        return null;
      }
    },
    [streamingModelId],
  );

  useEffect(() => {
    refreshStreamingCatalog();
  }, [refreshStreamingCatalog]);

  useEffect(() => {
    refreshStreamingStatus(streamingModelId);
  }, [streamingModelId, refreshStreamingStatus]);

  useEffect(() => {
    let unlistenDl;
    let unlistenInit;
    let active = true;
    const setup = async () => {
      try {
        const stop = await listen("streaming-download-progress", (event) => {
          const p = event.payload;
          if (!active || !p?.model_name) return;
          setStreamingDownloadStates((prev) => ({ ...prev, [p.model_name]: p }));
        });
        const stopInit = await listen("streaming-init-status", (event) => {
          const p = event.payload;
          if (!active || !p?.stage) return;
          setStreamingInitStage(p.stage);
          if (p.stage === "failed" && p.error) {
            setTranscriptionError(p.error);
          }
        });
        if (active) {
          unlistenDl = stop;
          unlistenInit = stopInit;
        } else {
          stop();
          stopInit();
        }
      } catch {
        // Outside Tauri runtime
      }
    };
    setup();
    return () => {
      active = false;
      if (unlistenDl) unlistenDl();
      if (unlistenInit) unlistenInit();
    };
  }, []);

  const switchAsrEngine = useCallback(
    async (nextEngine) => {
      try {
        const resolved = await setAsrEngine(nextEngine);
        const finalEngine = resolved || nextEngine;
        setAsrEngineState(finalEngine);
        if (finalEngine === "sherpa_onnx_streaming") {
          const isHindiModel = streamingModelId === "indic-lekhan-hi";
          setActiveLanguageState(isHindiModel ? "Hindi" : "English");
          setTranscriptionLanguage(isHindiModel ? "hi" : "en").catch(() => {});
        }
        await refreshStreamingStatus(streamingModelId);
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "warning", title: "Cannot switch engine", message: msg });
      }
    },
    [addToast, refreshStreamingStatus, streamingModelId],
  );

  const downloadStreaming = useCallback(
    async (modelId = streamingModelId) => {
      try {
        setStreamingDownloadStates((prev) => ({
          ...prev,
          [modelId]: {
            model_name: modelId,
            downloaded_bytes: 0,
            total_bytes: null,
            percentage: null,
            status: "downloading",
            error: null,
          },
        }));
        await downloadStreamingModel(modelId);
        await refreshStreamingCatalog();
        await refreshStreamingStatus(modelId);
        addToast({
          tone: "success",
          title: "Streaming model downloaded",
          message: `Ready to initialize "${modelId}".`,
        });
      } catch (err) {
        const msg = err?.message || String(err);
        await refreshStreamingCatalog();
        await refreshStreamingStatus(modelId);
        if (!msg.toLowerCase().includes("cancelled")) {
          addToast({ tone: "danger", title: "Streaming download failed", message: msg });
        }
      }
    },
    [addToast, refreshStreamingCatalog, refreshStreamingStatus, streamingModelId],
  );

  const cancelStreamingDownload = useCallback(async (modelId = streamingModelId) => {
    try {
      await cancelStreamingModelDownload(modelId);
    } catch {
      // Ignore cancel race
    }
  }, [streamingModelId]);

  const initializeStreaming = useCallback(
    async (modelId = streamingModelId) => {
      if (streamingInitInFlightRef.current || initInFlightRef.current) {
        return;
      }
      streamingInitInFlightRef.current = true;
      setTranscriptionBusy(true);
      setTranscriptionStatus("initializing");
      setStreamingInitStage("requested");
      setTranscriptionError(null);

      let timeoutHandle;
      const timeoutPromise = new Promise((_, reject) => {
        timeoutHandle = setTimeout(() => {
          reject(
            new Error(
              "Streaming ASR initialization timed out after 50s. Check model files, runtime DLLs, and available RAM, then retry.",
            ),
          );
        }, 50000);
      });

      try {
        await Promise.race([initStreamingAsr(modelId), timeoutPromise]);
        const status = await refreshStreamingStatus(modelId);
        if (!status?.engine_ready || status?.loaded_model_id !== modelId) {
          throw new Error(
            `Streaming ASR engine did not report ready state for "${modelId}" after initialization.`,
          );
        }
        const isHindiModel = modelId === "indic-lekhan-hi";
        setAsrEngineState("sherpa_onnx_streaming");
        setStreamingModelId(modelId);
        setActiveLanguageState(isHindiModel ? "Hindi" : "English");
        await setTranscriptionLanguage(isHindiModel ? "hi" : "en").catch(() => {});
        await refreshModelStatus(selectedModel);
        setStreamingInitStage("ready");
        setTranscriptionStatus("ready");
        addToast({
          tone: "success",
          title: isHindiModel ? "Streaming Hindi ASR ready" : "Streaming English ASR ready",
          message: `Loaded "${modelId}" (Whisper unloaded to save RAM).`,
        });
      } catch (err) {
        const msg = err?.message || String(err);
        setStreamingInitStage("failed");
        setTranscriptionStatus("error");
        setTranscriptionError(msg);
        await refreshStreamingStatus(modelId).catch(() => {});
        addToast({ tone: "danger", title: "Streaming init failed", message: msg });
        throw err;
      } finally {
        if (timeoutHandle) clearTimeout(timeoutHandle);
        streamingInitInFlightRef.current = false;
        setTranscriptionBusy(false);
      }
    },
    [addToast, refreshModelStatus, refreshStreamingStatus, selectedModel, streamingModelId],
  );

  useEffect(() => {
    let unlistenProgress;
    let active = true;

    const setupProgressListener = async () => {
      try {
        const unlisten = await listen("whisper-download-progress", (event) => {
          const payload = event.payload;
          if (!payload || !payload.model_name) return;
          setDownloadStates((prev) => ({
            ...prev,
            [payload.model_name]: payload,
          }));
        });
        if (active) {
          unlistenProgress = unlisten;
        } else {
          unlisten();
        }
      } catch {
        // Running outside Tauri runtime
      }
    };

    setupProgressListener();
    return () => {
      active = false;
      if (unlistenProgress) unlistenProgress();
    };
  }, []);

  const downloadModel = useCallback(
    async (modelName = selectedModel) => {
      if (downloadInFlightRef.current.has(modelName)) {
        return;
      }
      downloadInFlightRef.current.add(modelName);
      setTranscriptionError(null);
      setDownloadStates((prev) => ({
        ...prev,
        [modelName]: {
          model_name: modelName,
          downloaded_bytes: 0,
          total_bytes: null,
          percentage: null,
          status: "downloading",
          error: null,
        },
      }));

      try {
        await downloadWhisperModel(modelName);
        await refreshModelCatalog();
        await refreshModelStatus(modelName);
        addToast({
          tone: "success",
          title: "Model downloaded",
          message: `Whisper "${modelName}" is saved locally. Click Initialize Whisper to load it.`,
        });
      } catch (err) {
        const msg = err?.message || String(err);
        const wasCancelled = msg.toLowerCase().includes("cancelled");
        setDownloadStates((prev) => ({
          ...prev,
          [modelName]: {
            ...(prev[modelName] || { model_name: modelName, downloaded_bytes: 0, total_bytes: null, percentage: null }),
            status: wasCancelled ? "cancelled" : "failed",
            error: msg,
          },
        }));
        await refreshModelCatalog();
        await refreshModelStatus(modelName);
        addToast({
          tone: wasCancelled ? "info" : "danger",
          title: wasCancelled ? "Download cancelled" : "Download failed",
          message: wasCancelled ? `Removed incomplete "${modelName}" download.` : msg,
        });
      } finally {
        downloadInFlightRef.current.delete(modelName);
      }
    },
    [addToast, refreshModelCatalog, refreshModelStatus, selectedModel],
  );

  const cancelDownload = useCallback(
    async (modelName = selectedModel) => {
      try {
        await cancelModelDownload(modelName);
      } catch (err) {
        addToast({
          tone: "danger",
          title: "Cancel failed",
          message: err?.message || String(err),
        });
      }
    },
    [addToast, selectedModel],
  );

  useEffect(() => {
    let unlistenSegment;
    let unlistenError;
    let active = true;

    const setupListener = async () => {
      try {
        const unlisten = await listen("transcription-segment", (event) => {
          const seg = event.payload;
          if (!seg || !seg.source || !seg.text) return;
          const formatted = normalizeTranscriptPayload(
            seg,
            new Date().toLocaleTimeString([], {
              hour: "2-digit",
              minute: "2-digit",
              second: "2-digit",
            }),
          );
          if (!formatted) return;
          const targetKey = formatted.source === "microphone" ? "mic" : "system";

          setTranscripts((prev) => {
            const existing = prev[targetKey] || [];
            const updated = mergeTranscriptSegment(existing, formatted);
            if (updated === existing) return prev;
            return { ...prev, [targetKey]: updated };
          });
        });

        const unlistenErr = await listen("transcription-error", (event) => {
          const payload = event.payload;
          const msg = payload?.error || "Unknown transcription error";
          setTranscriptionError(msg);
          addToast({ tone: "danger", title: "Transcription error", message: msg });
        });

        const unlistenStatus = await listen("transcription-status", (event) => {
          const st = event.payload?.state;
          const nextEngine = event.payload?.active_engine;
          if (nextEngine === "sherpa_onnx_streaming" || nextEngine === "whisper") {
            setAsrEngineState(nextEngine);
          }
          if (st === "initializing") {
            setTranscriptionStatus("initializing");
            setTranscriptionError(null);
          } else if (st === "ready") {
            setTranscriptionStatus("ready");
            setTranscriptionError(null);
          } else if (st === "running") {
            setTranscriptionActive(true);
            setTranscriptionStatus("ready");
            setTranscriptionError(null);
          } else if (st === "error") {
            setTranscriptionActive(false);
            setTranscriptionStatus("error");
          } else if (st === "stopped") {
            setTranscriptionActive(false);
          }
        });

        const unlistenFinal = await listen("transcription-finalized", () => {
          setTranscriptionActive(false);
        });

        if (active) {
          unlistenSegment = unlisten;
          unlistenError = () => {
            unlistenErr();
            unlistenStatus();
            unlistenFinal();
          };
        } else {
          unlisten();
          unlistenErr();
          unlistenStatus();
          unlistenFinal();
        }
      } catch {
        // Running outside Tauri WebView runtime; event bridge unavailable
      }
    };

    setupListener();
    return () => {
      active = false;
      if (unlistenSegment) unlistenSegment();
      if (unlistenError) unlistenError();
    };
  }, [addToast]);

  const refreshPipelineDiagnostics = useCallback(async () => {
    if (diagInFlightRef.current) return null;
    diagInFlightRef.current = true;
    try {
      const diag = await getPipelineDiagnostics();
      if (diag) {
        setPipelineDiagnostics(diag);
        if (diag.last_inference_error) {
          setTranscriptionError(diag.last_inference_error);
        }
      }
      return diag;
    } catch {
      return null;
    } finally {
      diagInFlightRef.current = false;
    }
  }, []);

  useEffect(() => {
    const anyActive =
      captureStatus.mic_active || captureStatus.system_audio_active || transcriptionActive;
    if (!anyActive) return;

    refreshPipelineDiagnostics();
    const interval = setInterval(refreshPipelineDiagnostics, 2000);
    return () => clearInterval(interval);
  }, [
    captureStatus.mic_active,
    captureStatus.system_audio_active,
    transcriptionActive,
    refreshPipelineDiagnostics,
  ]);

  const clearTranscripts = useCallback(
    (source = "all") => {
      setTranscripts((prev) => {
        if (source === "mic") return { ...prev, mic: [] };
        if (source === "system") return { ...prev, system: [] };
        return { mic: [], system: [] };
      });
      addToast({
        tone: "info",
        title: "Transcripts cleared",
        message:
          source === "all"
            ? "Cleared local microphone and system audio segments."
            : `Cleared ${source === "mic" ? "microphone" : "system audio"} segments.`,
      });
    },
    [addToast],
  );

  // Audio capture commands
  const startMicCapture = useCallback(async () => {
    try {
      const deviceName = selectedMic ? selectedMic.name : undefined;
      const result = await startMicrophone(deviceName);
      setCaptureStatus((prev) => ({ ...prev, mic_active: true, error: null }));
      addToast({
        tone: "success",
        title: "Microphone active",
        message: selectedMic ? selectedMic.name : "Default microphone started.",
      });
      return result;
    } catch (err) {
      const msg = err?.message || String(err);
      setCaptureStatus((prev) => ({ ...prev, error: msg }));
      addToast({ tone: "danger", title: "Microphone error", message: msg });
      throw err;
    }
  }, [addToast, selectedMic]);

  const stopMicCapture = useCallback(async () => {
    try {
      await stopMicrophone();
      setCaptureStatus((prev) => ({ ...prev, mic_active: false }));
      addToast({ tone: "info", title: "Microphone stopped" });
    } catch (err) {
      const msg = err?.message || String(err);
      setCaptureStatus((prev) => ({ ...prev, error: msg }));
      addToast({ tone: "danger", title: "Stop failed", message: msg });
      throw err;
    }
  }, [addToast]);

  const startSystemAudioCapture = useCallback(async () => {
    try {
      const deviceName = selectedSystemDevice ? selectedSystemDevice.name : undefined;
      const result = await startSystemAudio(deviceName);
      setCaptureStatus((prev) => ({ ...prev, system_audio_active: true, error: null }));
      addToast({
        tone: "success",
        title: "System audio active",
        message: selectedSystemDevice ? selectedSystemDevice.name : "Loopback capture started.",
      });
      return result;
    } catch (err) {
      const msg = err?.message || String(err);
      setCaptureStatus((prev) => ({ ...prev, error: msg }));
      addToast({ tone: "danger", title: "System audio error", message: msg });
      throw err;
    }
  }, [addToast, selectedSystemDevice]);

  const stopSystemAudioCapture = useCallback(async () => {
    try {
      await stopSystemAudio();
      setCaptureStatus((prev) => ({ ...prev, system_audio_active: false }));
      addToast({ tone: "info", title: "System audio stopped" });
    } catch (err) {
      const msg = err?.message || String(err);
      setCaptureStatus((prev) => ({ ...prev, error: msg }));
      addToast({ tone: "danger", title: "Stop failed", message: msg });
      throw err;
    }
  }, [addToast]);

  // Combined session status and toggle (shared across main, widget, and live windows)
  const sessionActive = captureStatus.mic_active || captureStatus.system_audio_active;
  const [sessionStartedAtMs, setSessionStartedAtMs] = useState(0);
  const [overlayState, setOverlayState] = useState({
    widget_visible: false,
    live_visible: false,
    session_started_at_ms: 0,
    close_to_tray: false,
    tray_available: false,
    privacy_applied: false,
  });

  const prevSessionActiveRef = useRef(sessionActive);
  useEffect(() => {
    if (prevSessionActiveRef.current === sessionActive) return;
    prevSessionActiveRef.current = sessionActive;
    setSessionTimer(sessionActive)
      .then((ts) => {
        if (typeof ts === "number") setSessionStartedAtMs(ts);
      })
      .catch(() => {
        if (sessionActive) {
          setSessionStartedAtMs((prev) => (prev > 0 ? prev : Date.now()));
        } else {
          setSessionStartedAtMs(0);
        }
      });
  }, [sessionActive]);

  useEffect(() => {
    let unlisten;
    let active = true;

    getOverlaySessionState()
      .then((st) => {
        if (active && st) {
          setOverlayState(st);
          if (typeof st.session_started_at_ms === "number") {
            setSessionStartedAtMs(st.session_started_at_ms);
          }
        }
      })
      .catch(() => {});

    const setup = async () => {
      try {
        const stop = await listen("overlay-session-state", (event) => {
          const st = event.payload;
          if (!st) return;
          setOverlayState(st);
          if (typeof st.session_started_at_ms === "number") {
            setSessionStartedAtMs(st.session_started_at_ms);
          }
        });
        if (active) unlisten = stop;
        else stop();
      } catch {
        // Outside Tauri runtime
      }
    };

    setup();
    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, []);

  // Hydrate existing backend transcript segments without overwriting newer live events.
  useEffect(() => {
    let active = true;
    getTranscript()
      .then((segs) => {
        if (!active || !Array.isArray(segs) || segs.length === 0) return;
        const clock = new Date().toLocaleTimeString([], {
          hour: "2-digit",
          minute: "2-digit",
          second: "2-digit",
        });
        const mic = [];
        const system = [];
        for (const seg of segs) {
          const formatted = normalizeTranscriptPayload(seg, clock);
          if (!formatted) continue;
          if (formatted.source === "microphone") mic.push(formatted);
          else system.push(formatted);
        }
        setTranscripts((prev) => ({
          mic: mergeTranscriptBatch(prev.mic || [], mic),
          system: mergeTranscriptBatch(prev.system || [], system),
        }));
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  // Keep saved conversation list/active selection synchronized across main & live windows.
  useEffect(() => {
    let unlisten;
    let active = true;

    const setup = async () => {
      try {
        const stop = await listen("conversations-updated", async () => {
          // Never overwrite an in-flight stream in the main dashboard.
          if (activeLlmRequestRef.current) return;
          try {
            const snap = await loadConversations();
            if (active && snap?.conversations?.length > 0) {
              const restored = snap.conversations.map(fromStoredConversation);
              setSessions(restored);
              setActiveSessionId(snap.active_conversation_id || restored[0].id);
            }
          } catch {
            // Ignore transient reload error
          }
        });
        if (active) unlisten = stop;
        else stop();
      } catch {
        // Outside Tauri runtime
      }
    };

    setup();
    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, []);

  const notifyConversationsUpdated = useCallback(() => {
    emit("conversations-updated", { at: Date.now() }).catch(() => {});
  }, []);

  const toggleSession = useCallback(async () => {
    setTranscriptionBusy(true);
    try {
      const nextOverlay = await toggleSessionCapture();
      if (nextOverlay) setOverlayState(nextOverlay);
      await refreshCaptureStatus();
      await Promise.allSettled([
        refreshModelStatus(selectedModel),
        refreshStreamingStatus(streamingModelId),
      ]);
    } catch (err) {
      const msg = err?.message || String(err);
      setTranscriptionError(msg);
      setTranscriptionStatus("error");
      addToast({
        tone: "danger",
        title: "Session toggle failed",
        message: msg,
      });
    } finally {
      setTranscriptionBusy(false);
    }
  }, [
    addToast,
    refreshCaptureStatus,
    refreshModelStatus,
    refreshStreamingStatus,
    selectedModel,
    streamingModelId,
  ]);

  const initializeWhisper = useCallback(
    async (modelName = selectedModel) => {
      if (initInFlightRef.current) {
        return;
      }
      initInFlightRef.current = true;
      setTranscriptionBusy(true);
      setTranscriptionStatus("initializing");
      setTranscriptionError(null);
      try {
        await initModelManager();
        await startTranscription(modelName, activeLanguage.toLowerCase());
        const status = await refreshModelStatus(modelName);
        if (!status?.engine_ready) {
          throw new Error("Whisper engine did not report ready state.");
        }
        setTranscriptionStatus("ready");
        addToast({
          tone: "success",
          title: "Whisper initialized",
          message: `Model "${modelName}" loaded and ready for transcription.`,
        });
      } catch (err) {
        const msg = err?.message || String(err);
        setTranscriptionStatus("error");
        setTranscriptionError(msg);
        await refreshModelStatus(modelName);
        addToast({
          tone: "danger",
          title: msg.includes("Model Not Found") ? "Model Not Found" : "Initialization failed",
          message: msg,
        });
        throw err;
      } finally {
        initInFlightRef.current = false;
        setTranscriptionBusy(false);
      }
    },
    [activeLanguage, addToast, asrEngine, refreshModelStatus, refreshStreamingStatus, selectedModel, streamingModelId],
  );

  const setActiveLanguage = useCallback(async (lang) => {
    const lower = lang.toLowerCase();
    // Active session safety: never silently mutate streaming language/model
    // selection underneath a running single-language streaming worker.
    if (transcriptionActive && asrEngine === "sherpa_onnx_streaming") {
      const targetStreamLang =
        lower === "hindi" || lower === "hi"
          ? "hi"
          : lower === "english" || lower === "en"
            ? "en"
            : "whisper";
      const currentStreamLang = streamingModelId === "indic-lekhan-hi" ? "hi" : "en";
      if (targetStreamLang !== currentStreamLang) {
        addToast({
          tone: "warning",
          title: "Stop transcription to switch language",
          message: `Active streaming session is using ${currentStreamLang === "hi" ? "Hindi" : "English"}. Stop transcription before switching to ${lang}.`,
        });
        return;
      }
    }
    setActiveLanguageState(lang);
    if (lower === "hinglish") {
      setSelectedModel("hinglish-swift-q5_1");
      if (!transcriptionActive && asrEngine !== "whisper") {
        setAsrEngineState("whisper");
        setAsrEngine("whisper").catch(() => {});
      }
      refreshModelStatus("hinglish-swift-q5_1").catch(() => {});
    } else if (asrEngine === "sherpa_onnx_streaming") {
      if (lower === "hindi" || lower === "hi") {
        setStreamingModelId("indic-lekhan-hi");
      } else if (lower === "english" || lower === "en") {
        setStreamingModelId((prev) =>
          prev === "indic-lekhan-hi" ? "zipformer-en-2023-06-26" : prev,
        );
      }
    }
    try {
      await setTranscriptionLanguage(lower);
    } catch {
      // Ignore outside Tauri runtime; value will be passed when pipeline starts
    }
  }, [addToast, asrEngine, refreshModelStatus, streamingModelId, transcriptionActive]);

  const setInitialPrompt = useCallback(async (prompt) => {
    setInitialPromptState(prompt);
    try {
      await setTranscriptionPrompt(prompt);
    } catch {
      // Ignore outside Tauri runtime
    }
  }, []);

  const startTranscriptionSession = useCallback(
    async (modelName = selectedModel) => {
      if (initInFlightRef.current) {
        return;
      }
      initInFlightRef.current = true;
      setTranscriptionBusy(true);
      setTranscriptionError(null);
      try {
        const lowerLang = activeLanguage.toLowerCase();
        const isHindi = lowerLang === "hindi" || lowerLang === "hi";
        const isHinglish = lowerLang === "hinglish";
        const useStreaming = asrEngine === "sherpa_onnx_streaming" && !isHinglish;
        const targetEngine = useStreaming ? "sherpa_onnx_streaming" : "whisper";
        const targetModel = useStreaming
          ? isHindi
            ? "indic-lekhan-hi"
            : streamingModelId === "indic-lekhan-hi"
              ? "zipformer-en-2023-06-26"
              : streamingModelId
          : isHinglish
            ? modelName === "base" || modelName === "small" || modelName === "medium"
              ? "hinglish-swift-q5_1"
              : modelName
            : modelName;
        const targetLang = useStreaming ? (isHindi ? "hi" : "en") : lowerLang;

        await startCompleteSession({
          engine: targetEngine,
          model_id: targetModel,
          language: targetLang,
          start_audio: false,
        });
        setTranscriptionActive(true);
        setTranscriptionStatus("ready");
        if (!useStreaming && targetModel !== selectedModel) {
          setSelectedModel(targetModel);
        }
        await Promise.allSettled([
          refreshModelStatus(targetModel),
          refreshStreamingStatus(useStreaming ? targetModel : streamingModelId),
        ]);
        addToast({
          tone: "success",
          title: useStreaming
            ? isHindi
              ? "Streaming Hindi transcription started"
              : "Streaming transcription started"
            : isHinglish
              ? "Hinglish transcription started"
              : "Transcription started",
          message: useStreaming
            ? `Listening live with "${targetModel}" (${isHindi ? "Hindi" : "English"}).`
            : `Listening with model "${targetModel}" (${activeLanguage}).`,
        });
      } catch (err) {
        const msg = err?.message || String(err);
        setTranscriptionActive(false);
        setTranscriptionStatus("error");
        setTranscriptionError(msg);
        addToast({
          tone: "danger",
          title: msg.includes("Model Not Found") ? "Model Not Found" : "Transcription unavailable",
          message: msg,
        });
        throw err;
      } finally {
        initInFlightRef.current = false;
        setTranscriptionBusy(false);
      }
    },
    [activeLanguage, addToast, asrEngine, refreshModelStatus, refreshStreamingStatus, selectedModel, streamingModelId],
  );

  const stopTranscriptionSession = useCallback(async () => {
    if (stopInFlightRef.current) {
      return;
    }
    stopInFlightRef.current = true;
    setTranscriptionBusy(true);
    try {
      await stopCompleteSession(false);
      setTranscriptionActive(false);
      setTranscriptionStatus("idle");
      setTranscriptionError(null);
      await Promise.allSettled([
        refreshModelStatus(selectedModel),
        refreshStreamingStatus(streamingModelId),
      ]);
      addToast({ tone: "info", title: "Transcription stopped" });
    } catch (err) {
      const msg = err?.message || String(err);
      setTranscriptionError(msg);
      setTranscriptionStatus("error");
      addToast({ tone: "danger", title: "Failed to stop transcription", message: msg });
      throw err;
    } finally {
      stopInFlightRef.current = false;
      setTranscriptionBusy(false);
    }
  }, [addToast, refreshModelStatus, refreshStreamingStatus, selectedModel, streamingModelId]);

  const refreshProviderHealth = useCallback(async (providerId = null) => {
    try {
      const list = await getProviderHealth(providerId);
      if (!Array.isArray(list)) return;
      setProviderHealth((prev) => {
        const next = { ...prev };
        for (const item of list) {
          if (item?.provider) next[item.provider] = item;
        }
        return next;
      });
    } catch {
      // Ignore outside Tauri runtime
    }
  }, []);

  const resetProviderHealthAction = useCallback(
    async (providerId = null) => {
      try {
        const list = await resetProviderHealth(providerId);
        if (Array.isArray(list)) {
          const next = {};
          for (const item of list) {
            if (item?.provider) next[item.provider] = item;
          }
          setProviderHealth(next);
        }
        addToast({
          tone: "info",
          title: "Provider health reset",
          message: providerId
            ? `Cleared diagnostics for ${getProviderMeta(providerId).name}.`
            : "Cleared diagnostics for all providers.",
        });
      } catch (err) {
        addToast({
          tone: "danger",
          title: "Failed to reset health",
          message: err?.message || String(err),
        });
      }
    },
    [addToast],
  );

  const updateAiSettings = useCallback(
    (newSettings) => {
      const switchingProvider =
        newSettings.provider && newSettings.provider !== aiProviderRef.current;
      // Safely cancel any active in-flight stream when switching providers so
      // chunks from the previous provider can never mix with the new one.
      if (switchingProvider && activeLlmRequestRef.current) {
        const activeReq = activeLlmRequestRef.current;
        cancelLlmRequest(activeReq).catch(() => {});
      }
      setAiSettings((prev) => ({ ...prev, ...newSettings }));
      if (switchingProvider) {
        const meta = getProviderMeta(newSettings.provider);
        broadcastProviderStatus({
          provider: newSettings.provider,
          base_url: newSettings[meta.endpointField] || undefined,
          model: newSettings[meta.modelField] || undefined,
          test_status: providerTestStatuses[newSettings.provider] || "untested",
        });
        refreshProviderHealth(newSettings.provider);
      }
    },
    [broadcastProviderStatus, providerTestStatuses, refreshProviderHealth],
  );

  const buildProviderConfig = useCallback(
    (settings = aiSettings) => buildProviderConfigFromAiSettings(settings),
    [aiSettings],
  );

  useEffect(() => {
    let active = true;
    getLlmProviders()
      .then((list) => {
        if (active && Array.isArray(list)) {
          setLlmProviders(list);
        }
      })
      .catch(() => {
        // Running outside Tauri runtime
      });
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    let unlisten;
    let active = true;

    const setup = async () => {
      try {
        const stop = await listen("llm-stream-event", (event) => {
          const payload = event.payload;
          if (!payload || !payload.request_id) return;
          const reqId = payload.request_id;
          const targetSessionId = llmRequestSessionRef.current.get(reqId);

          if (targetSessionId) {
            const isTerminal =
              payload.status === "completed" ||
              payload.status === "cancelled" ||
              payload.status === "error";

            setSessions((prev) => {
              const next = prev.map((session) => {
                if (session.id !== targetSessionId) return session;
                return {
                  ...session,
                  messages: session.messages.map((msg) => {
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
                        text: msg.text || "Request cancelled.",
                        sender: msg.text ? "assistant" : "notice",
                      };
                    }
                    if (payload.status === "error") {
                      return {
                        ...msg,
                        streaming: false,
                        interrupted: true,
                        sender: msg.text ? "assistant" : "notice",
                        text: msg.text
                          ? `${msg.text}\n\n[Error: ${payload.error || "Unknown provider error"}]`
                          : payload.error || "Provider request failed.",
                      };
                    }
                    return msg;
                  }),
                };
              });

              // Persist completed/cancelled/error state atomically (never on every delta token).
              if (isTerminal) {
                const updatedSession = next.find((s) => s.id === targetSessionId);
                if (updatedSession) {
                  saveConversationMessages(
                    updatedSession.id,
                    updatedSession.title,
                    toStoredMessages(updatedSession.messages),
                  )
                    .then(() => {
                      emit("conversations-updated", { at: Date.now() }).catch(() => {});
                    })
                    .catch(() => {});
                }
              }

              return next;
            });
          }

          if (
            payload.status === "completed" ||
            payload.status === "cancelled" ||
            payload.status === "error"
          ) {
            llmRequestSessionRef.current.delete(reqId);
            if (activeLlmRequestRef.current === reqId) {
              activeLlmRequestRef.current = null;
              setActiveLlmRequestId(null);
              setAssistantStreaming(false);
            }
            if (payload.status === "completed") {
              setProviderTestStatus(payload.provider || aiProviderRef.current, "connected");
              broadcastProviderStatus({
                provider: payload.provider || aiProviderRef.current,
                test_status: "connected",
              });
            }
            if (payload.status === "error" && payload.error) {
              addToast({ tone: "danger", title: "Assistant error", message: payload.error });
            }
          }
        });

        if (active) unlisten = stop;
        else stop();
      } catch {
        // Running outside Tauri runtime
      }
    };

    setup();
    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, [addToast, broadcastProviderStatus, setProviderTestStatus]);

  // Keep provider connection status synced when overlays run live requests or tests.
  useEffect(() => {
    let unlisten;
    let active = true;

    const setup = async () => {
      try {
        const stop = await listen("provider-status-updated", (event) => {
          const payload = event.payload;
          if (!active || !payload || payload.sender === "main") return;
          if (typeof payload.has_key === "boolean" && payload.provider) {
            setCredentialStatuses((prev) => ({
              ...prev,
              [payload.provider]: {
                ...(prev[payload.provider] || {}),
                provider: payload.provider,
                has_key: payload.has_key,
              },
            }));
          }
          if (payload.test_status && payload.provider) {
            setProviderTestStatus(payload.provider, payload.test_status);
          }
        });
        if (active) unlisten = stop;
        else stop();
      } catch {
        // Outside Tauri runtime
      }
    };

    setup();
    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, []);

  const testProviderConnection = useCallback(async () => {
    setProviderTesting(true);
    setProviderTestResult(null);
    const activeId = aiSettings.provider;
    try {
      const config = buildProviderConfig();
      const res = await testLlmConnection(config);
      const nextStatus = res?.ok ? "connected" : "error";
      setProviderTestResult(res);
      setProviderTestStatus(activeId, nextStatus);
      if (res?.ok && Array.isArray(res.available_models)) {
        setDiscoveredModels((prev) => ({ ...prev, [activeId]: res.available_models }));
      }
      broadcastProviderStatus({
        provider: activeId,
        base_url: config.base_url,
        model: config.model,
        test_status: nextStatus,
      });
      addToast({
        tone: res?.ok ? "success" : "danger",
        title: res?.ok ? "Connection successful" : "Connection failed",
        message: res?.message || "Provider responded successfully.",
      });
      return res;
    } catch (err) {
      const msg = err?.message || String(err);
      const failure = { ok: false, provider: activeId, message: msg, available_models: [] };
      setProviderTestResult(failure);
      setProviderTestStatus(activeId, "error");
      broadcastProviderStatus({
        provider: activeId,
        test_status: "error",
      });
      addToast({ tone: "danger", title: "Connection failed", message: msg });
      return failure;
    } finally {
      setProviderTesting(false);
      refreshProviderHealth(activeId);
    }
  }, [
    addToast,
    aiSettings.provider,
    broadcastProviderStatus,
    buildProviderConfig,
    refreshProviderHealth,
    setProviderTestStatus,
  ]);

  const cancelAssistantRequest = useCallback(async () => {
    const reqId = activeLlmRequestRef.current;
    if (!reqId) return;
    try {
      await cancelLlmRequest(reqId);
    } catch (err) {
      addToast({
        tone: "danger",
        title: "Cancel failed",
        message: err?.message || String(err),
      });
    }
  }, [addToast]);

  const saveProviderApiKey = useCallback(
    async (provider, apiKey) => {
      const trimmed = (apiKey || "").trim();
      if (!trimmed) return null;
      setCredentialBusy(true);
      try {
        const status = await setProviderApiKey(provider, trimmed);
        const meta = getProviderMeta(provider);
        setCredentialStatuses((prev) => ({ ...prev, [provider]: status }));
        // Clear volatile password input immediately after storing securely in Windows Credential Manager.
        setAiSettings((prev) => ({
          ...prev,
          ...(meta.keyField ? { [meta.keyField]: "" } : {}),
        }));
        setProviderTestStatus(provider, "untested");
        addToast({
          tone: "success",
          title: "API key saved securely",
          message: `Stored in Windows Credential Manager for ${meta.name}.`,
        });
        broadcastProviderStatus({
          provider,
          has_key: true,
          test_status: "untested",
        });
        emit("credential-status-updated", { at: Date.now() }).catch(() => {});
        return status;
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "danger", title: "Failed to save API key", message: msg });
        throw err;
      } finally {
        setCredentialBusy(false);
      }
    },
    [addToast, broadcastProviderStatus, setProviderTestStatus],
  );

  const deleteProviderApiKeyAction = useCallback(
    async (provider) => {
      setCredentialBusy(true);
      try {
        const status = await deleteProviderApiKey(provider);
        const meta = getProviderMeta(provider);
        setCredentialStatuses((prev) => ({ ...prev, [provider]: status }));
        setAiSettings((prev) => ({
          ...prev,
          ...(meta.keyField ? { [meta.keyField]: "" } : {}),
        }));
        setProviderTestStatus(provider, "untested");
        addToast({
          tone: "info",
          title: "API key removed",
          message: `Deleted from Windows Credential Manager for ${meta.name}.`,
        });
        broadcastProviderStatus({
          provider,
          has_key: false,
          test_status: "untested",
        });
        emit("credential-status-updated", { at: Date.now() }).catch(() => {});
        return status;
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "danger", title: "Failed to delete API key", message: msg });
        throw err;
      } finally {
        setCredentialBusy(false);
      }
    },
    [addToast, broadcastProviderStatus, setProviderTestStatus],
  );

  // General & appearance preferences (persisted locally as non-secret JSON)
  const [generalSettings, setGeneralSettings] = useState({
    theme: "dark",
    density: "comfortable",
    liveTransparency: DEFAULT_LIVE_TRANSPARENCY,
    privacyMode: true,
    autoStart: false,
  });

  // Native Windows privacy, window behavior, and global shortcut state
  const [windowSettings, setWindowSettings] = useState({
    excludeFromCapture: false,
    alwaysOnTop: false,
    closeToTray: false,
    shortcuts: {
      toggle_window: "Ctrl+Shift+Space",
      open_assistant: "Ctrl+Shift+A",
      open_transcription: "Ctrl+Shift+T",
    },
  });
  const [windowStatus, setWindowStatus] = useState({
    privacy: {
      supported: true,
      requested: false,
      applied: false,
      affinity_code: null,
      message: "Screen-capture exclusion is disabled.",
    },
    always_on_top: false,
    close_to_tray: false,
    tray_available: false,
    shortcuts: [],
  });
  const [windowBusy, setWindowBusy] = useState(false);

  const updateGeneralSettings = useCallback((newSettings) => {
    setGeneralSettings((prev) => ({ ...prev, ...newSettings }));
  }, []);

  const refreshWindowStatus = useCallback(async () => {
    try {
      const status = await getWindowStatus();
      if (status) setWindowStatus(status);
      return status;
    } catch {
      return null;
    }
  }, []);

  const toggleScreenPrivacy = useCallback(
    async (enabled) => {
      setWindowBusy(true);
      try {
        const privacy = await setScreenPrivacy(enabled);
        setWindowSettings((prev) => ({ ...prev, excludeFromCapture: enabled }));
        setWindowStatus((prev) => ({ ...prev, privacy }));
        addToast({
          tone: enabled === privacy.applied ? "success" : "warning",
          title: privacy.applied
            ? "Screen-capture exclusion active"
            : enabled
              ? "Screen-capture exclusion not active"
              : "Screen-capture exclusion disabled",
          message: privacy.message,
        });
        return privacy;
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "danger", title: "Privacy setting failed", message: msg });
        throw err;
      } finally {
        setWindowBusy(false);
      }
    },
    [addToast],
  );

  const toggleAlwaysOnTop = useCallback(
    async (enabled) => {
      setWindowBusy(true);
      try {
        const applied = await setAlwaysOnTop(enabled);
        setWindowSettings((prev) => ({ ...prev, alwaysOnTop: applied }));
        setWindowStatus((prev) => ({ ...prev, always_on_top: applied }));
        addToast({
          tone: "success",
          title: applied ? "Always on top enabled" : "Always on top disabled",
        });
        return applied;
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "danger", title: "Window setting failed", message: msg });
        throw err;
      } finally {
        setWindowBusy(false);
      }
    },
    [addToast],
  );

  const toggleCloseToTray = useCallback(
    async (enabled) => {
      setWindowBusy(true);
      try {
        const applied = await setCloseToTray(enabled);
        setWindowSettings((prev) => ({ ...prev, closeToTray: applied }));
        setWindowStatus((prev) => ({ ...prev, close_to_tray: applied }));
        addToast({
          tone: "info",
          title: applied ? "Close to tray enabled" : "Close to tray disabled",
          message: applied
            ? "Closing the window hides it to the system tray. Use Quit in the tray menu to exit."
            : "Closing the window exits the application.",
        });
        return applied;
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "danger", title: "Tray setting failed", message: msg });
        throw err;
      } finally {
        setWindowBusy(false);
      }
    },
    [addToast],
  );

  const saveGlobalShortcuts = useCallback(
    async (bindings) => {
      setWindowBusy(true);
      try {
        const statuses = await updateGlobalShortcuts(bindings);
        const nextShortcuts = { ...bindings };
        for (const item of statuses || []) {
          if (item?.action && item?.shortcut) {
            nextShortcuts[item.action] = item.shortcut;
          }
        }
        setWindowSettings((prev) => ({ ...prev, shortcuts: nextShortcuts }));
        setWindowStatus((prev) => ({ ...prev, shortcuts: statuses || [] }));
        const failures = (statuses || []).filter((s) => !s.registered);
        if (failures.length > 0) {
          addToast({
            tone: "warning",
            title: "Some shortcuts could not register",
            message: failures.map((f) => f.error || f.shortcut).join(" "),
          });
        } else {
          addToast({
            tone: "success",
            title: "Shortcuts updated",
            message: "Global keyboard shortcuts registered.",
          });
        }
        return statuses;
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "danger", title: "Shortcut validation failed", message: msg });
        throw err;
      } finally {
        setWindowBusy(false);
      }
    },
    [addToast],
  );

  // Listen for navigation events triggered from the Windows system tray or global hotkeys.
  useEffect(() => {
    let unlisten;
    let active = true;

    const setup = async () => {
      try {
        const stop = await listen("app-navigate", (event) => {
          const target = event.payload?.target;
          if (
            target === "assistant" ||
            target === "transcription" ||
            target === "audio" ||
            target === "providers" ||
            target === "settings"
          ) {
            setActiveNav(target);
            setMobileMenuOpen(false);
          }
        });
        if (active) unlisten = stop;
        else stop();
      } catch {
        // Running outside Tauri runtime
      }
    };

    setup();
    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, []);

  const runProfileMutation = useCallback(
    async (fn, successTitle, errorTitle = "Profile update failed") => {
      setProfileBusy(true);
      try {
        const updated = await fn();
        if (updated) setProfile(updated);
        if (successTitle) {
          addToast({ tone: "success", title: successTitle });
        }
        return updated;
      } catch (err) {
        const msg = err?.message || String(err);
        addToast({ tone: "danger", title: errorTitle, message: msg });
        throw err;
      } finally {
        setProfileBusy(false);
      }
    },
    [addToast],
  );

  const refreshProfile = useCallback(async () => {
    try {
      const view = await loadProfile();
      if (view) setProfile(view);
      return view;
    } catch {
      return null;
    }
  }, []);

  const setProfileEnabledState = useCallback(
    (enabled, contextBudgetChars) =>
      runProfileMutation(
        () => setProfileEnabled(enabled, contextBudgetChars),
        enabled ? "Profile context enabled" : "Profile context paused",
      ),
    [runProfileMutation],
  );

  const saveProfileBackground = useCallback(
    (background) =>
      runProfileMutation(() => savePersonalBackground(background), "Background saved"),
    [runProfileMutation],
  );

  const uploadProfileResume = useCallback(
    (fileName, contentBase64) =>
      runProfileMutation(() => uploadResume(fileName, contentBase64), null, "Resume upload failed"),
    [runProfileMutation],
  );

  const saveProfileResumeText = useCallback(
    (text, fileName) =>
      runProfileMutation(() => saveResumeText(text, fileName), "Resume text saved"),
    [runProfileMutation],
  );

  const deleteProfileResume = useCallback(
    () => runProfileMutation(() => deleteResume(), "Resume removed"),
    [runProfileMutation],
  );

  const saveJobDescMeta = useCallback(
    (enabled, companyName, roleTitle) =>
      runProfileMutation(() => saveJobDescriptionMeta(enabled, companyName, roleTitle), null),
    [runProfileMutation],
  );

  const uploadJobDesc = useCallback(
    (fileName, contentBase64) =>
      runProfileMutation(
        () => uploadJobDescription(fileName, contentBase64),
        null,
        "Job description upload failed",
      ),
    [runProfileMutation],
  );

  const saveJobDescText = useCallback(
    (text, fileName) =>
      runProfileMutation(
        () => saveJobDescriptionText(text, fileName),
        "Job description saved",
      ),
    [runProfileMutation],
  );

  const deleteJobDesc = useCallback(
    () => runProfileMutation(() => deleteJobDescription(), "Job description removed"),
    [runProfileMutation],
  );

  const saveProfileInstructions = useCallback(
    (instructions) =>
      runProfileMutation(() => saveCustomInstructions(instructions), "Instructions saved"),
    [runProfileMutation],
  );

  const addKnowledgeNote = useCallback(
    (title, text, enabled = true) =>
      runProfileMutation(() => addKnowledgeEntry(title, text, enabled), "Knowledge note added"),
    [runProfileMutation],
  );

  const uploadKnowledgeFile = useCallback(
    (title, fileName, contentBase64, enabled = true) =>
      runProfileMutation(
        () => uploadKnowledgeDocument(title, fileName, contentBase64, enabled),
        null,
        "Document upload failed",
      ),
    [runProfileMutation],
  );

  const updateKnowledgeItem = useCallback(
    (entryId, patch) =>
      runProfileMutation(() => updateKnowledgeEntry(entryId, patch), null),
    [runProfileMutation],
  );

  const deleteKnowledgeItem = useCallback(
    (entryId) =>
      runProfileMutation(() => deleteKnowledgeEntry(entryId), "Knowledge entry deleted"),
    [runProfileMutation],
  );

  const previewAssembledContext = useCallback(
    (queryHint, mode = "assistant") => previewProfileContext(queryHint, mode),
    [],
  );

  // Hydrate persisted non-secret settings, credential availability (never raw keys), and conversations on startup.
  useEffect(() => {
    let active = true;
    let unlistenTier1;

    const isMigrationBusy = (res) =>
      res?.status === "rejected" &&
      String(res.reason || "").includes("MIGRATION_IN_PROGRESS");

    const hydrate = async () => {
      const [settingsRes, credsRes, convsRes, winRes, profileRes] = await Promise.allSettled([
        loadAppSettings(),
        listProviderCredentialStatuses(),
        loadConversations(),
        getWindowStatus(),
        loadProfile(),
      ]);

      if (!active) return;

      if (
        isMigrationBusy(settingsRes) ||
        isMigrationBusy(credsRes) ||
        isMigrationBusy(convsRes) ||
        isMigrationBusy(profileRes)
      ) {
        // Keep `settingsHydratedRef.current = false` so auto-save never overwrites legacy data.
        return;
      }

      if (settingsRes.status === "fulfilled" && settingsRes.value?.settings) {
        const s = settingsRes.value.settings;
        setAiSettings((prev) => ({
          ...prev,
          provider: s.provider || prev.provider,
          freellmapiEndpoint: s.freellmapi_base_url || prev.freellmapiEndpoint,
          freellmapiModel: s.freellmapi_model || prev.freellmapiModel,
          openaiEndpoint: s.openai_base_url || prev.openaiEndpoint,
          openaiModel: s.openai_model || "",
          groqEndpoint: s.groq_base_url || prev.groqEndpoint,
          groqModel: s.groq_model || "",
          openrouterEndpoint: s.openrouter_base_url || prev.openrouterEndpoint,
          openrouterModel: s.openrouter_model || "",
          ollamaEndpoint: s.ollama_base_url || prev.ollamaEndpoint,
          ollamaModel: s.ollama_model || "",
          geminiEndpoint: s.gemini_base_url || prev.geminiEndpoint,
          geminiModel: s.gemini_model || "",
          anthropicEndpoint: s.anthropic_base_url || prev.anthropicEndpoint,
          anthropicModel: s.anthropic_model || "",
          deepseekEndpoint: s.deepseek_base_url || prev.deepseekEndpoint,
          deepseekModel: s.deepseek_model || "",
          mistralEndpoint: s.mistral_base_url || prev.mistralEndpoint,
          mistralModel: s.mistral_model || "",
          xaiEndpoint: s.xai_base_url || prev.xaiEndpoint,
          xaiModel: s.xai_model || "",
          togetherEndpoint: s.together_base_url || prev.togetherEndpoint,
          togetherModel: s.together_model || "",
          cerebrasEndpoint: s.cerebras_base_url || prev.cerebrasEndpoint,
          cerebrasModel: s.cerebras_model || "",
          fireworksEndpoint: s.fireworks_base_url || prev.fireworksEndpoint,
          fireworksModel: s.fireworks_model || "",
          perplexityEndpoint: s.perplexity_base_url || prev.perplexityEndpoint,
          perplexityModel: s.perplexity_model || prev.perplexityModel,
          customEndpoint: s.custom_base_url || "",
          customModel: s.custom_model || "",
        }));
        setGeneralSettings((prev) => ({
          ...prev,
          theme: s.theme || prev.theme,
          density: s.density || prev.density,
          liveTransparency: normalizeLiveTransparency(s.live_transparency),
        }));
        setWindowSettings({
          excludeFromCapture: Boolean(s.exclude_from_capture),
          alwaysOnTop: Boolean(s.always_on_top),
          closeToTray: Boolean(s.close_to_tray),
          shortcuts: {
            toggle_window: s.shortcut_toggle_window || "Ctrl+Shift+Space",
            open_assistant: s.shortcut_open_assistant || "Ctrl+Shift+A",
            open_transcription: s.shortcut_open_transcription || "Ctrl+Shift+T",
          },
        });
        if (s.asr_engine === "sherpa_onnx_streaming") {
          setAsrEngineState("sherpa_onnx_streaming");
          if (s.streaming_model === "indic-lekhan-hi") {
            setStreamingModelId("indic-lekhan-hi");
            setActiveLanguageState("Hindi");
            setTranscriptionLanguage("hi").catch(() => {});
          } else {
            setActiveLanguageState("English");
            setTranscriptionLanguage("en").catch(() => {});
          }
        } else {
          if (s.asr_engine === "whisper") {
            setAsrEngineState("whisper");
          }
          if (s.language) {
            setActiveLanguageState(s.language);
            setTranscriptionLanguage(s.language.toLowerCase()).catch(() => {});
          }
        }
        if (typeof s.initial_prompt === "string") {
          setInitialPromptState(s.initial_prompt);
          if (s.initial_prompt) {
            setTranscriptionPrompt(s.initial_prompt).catch(() => {});
          }
        }
        if (s.streaming_model) {
          setStreamingModelId(s.streaming_model);
        }
        if (s.whisper_model) {
          setSelectedModel(s.whisper_model);
        }
        preferredMicRef.current = s.selected_mic || null;
        preferredSystemRef.current = s.selected_system_device || null;

        if (settingsRes.value.recovered_from_corruption && settingsRes.value.warning) {
          addToast({
            tone: "warning",
            title: "Settings recovered",
            message: settingsRes.value.warning,
          });
        }
      }

      if (winRes.status === "fulfilled" && winRes.value) {
        setWindowStatus(winRes.value);
      }

      if (profileRes.status === "fulfilled" && profileRes.value) {
        setProfile(profileRes.value);
        if (profileRes.value.recovered_from_corruption && profileRes.value.warning) {
          addToast({
            tone: "warning",
            title: "Profile recovered",
            message: profileRes.value.warning,
          });
        }
      }

      if (credsRes.status === "fulfilled" && Array.isArray(credsRes.value)) {
        const seq = ++credSeqRef.current;
        if (seq === credSeqRef.current) {
          const map = {};
          for (const item of credsRes.value) {
            if (item?.provider) map[item.provider] = item;
          }
          setCredentialStatuses(map);
        }
      }

      if (convsRes.status === "fulfilled" && convsRes.value?.conversations?.length > 0) {
        const restored = convsRes.value.conversations.map(fromStoredConversation);
        setSessions(restored);
        setActiveSessionId(convsRes.value.active_conversation_id || restored[0].id);

        if (convsRes.value.recovered_from_corruption && convsRes.value.warning) {
          addToast({
            tone: "warning",
            title: "Conversations recovered",
            message: convsRes.value.warning,
          });
        }
      }

      settingsHydratedRef.current = true;
    };

    // MEDIUM-3: Register `migration-tier1-ready` listener BEFORE invoking `hydrate()`
    // so a completion event arriving between hydration returning MIGRATION_IN_PROGRESS
    // and listener attachment can never be missed.
    const start = async () => {
      try {
        const stop = await listen("migration-tier1-ready", () => {
          if (active) hydrate();
        });
        if (active) unlistenTier1 = stop;
        else stop();
      } catch {
        // Outside Tauri runtime
      }
      if (active) {
        await hydrate();
      }
    };

    start();

    return () => {
      active = false;
      if (unlistenTier1) unlistenTier1();
    };
  }, [addToast]);

  // Debounced save of non-secret settings ONLY (never includes API keys).
  useEffect(() => {
    if (!settingsHydratedRef.current) return;

    if (settingsSaveTimerRef.current) {
      clearTimeout(settingsSaveTimerRef.current);
    }

    settingsSaveTimerRef.current = setTimeout(() => {
      saveAppSettings({
        version: 1,
        provider: aiSettings.provider,
        freellmapi_base_url: aiSettings.freellmapiEndpoint,
        freellmapi_model: aiSettings.freellmapiModel,
        openai_base_url: aiSettings.openaiEndpoint,
        openai_model: aiSettings.openaiModel,
        groq_base_url: aiSettings.groqEndpoint,
        groq_model: aiSettings.groqModel,
        openrouter_base_url: aiSettings.openrouterEndpoint,
        openrouter_model: aiSettings.openrouterModel,
        ollama_base_url: aiSettings.ollamaEndpoint,
        ollama_model: aiSettings.ollamaModel,
        gemini_base_url: aiSettings.geminiEndpoint,
        gemini_model: aiSettings.geminiModel,
        anthropic_base_url: aiSettings.anthropicEndpoint,
        anthropic_model: aiSettings.anthropicModel,
        deepseek_base_url: aiSettings.deepseekEndpoint,
        deepseek_model: aiSettings.deepseekModel,
        mistral_base_url: aiSettings.mistralEndpoint,
        mistral_model: aiSettings.mistralModel,
        xai_base_url: aiSettings.xaiEndpoint,
        xai_model: aiSettings.xaiModel,
        together_base_url: aiSettings.togetherEndpoint,
        together_model: aiSettings.togetherModel,
        cerebras_base_url: aiSettings.cerebrasEndpoint,
        cerebras_model: aiSettings.cerebrasModel,
        fireworks_base_url: aiSettings.fireworksEndpoint,
        fireworks_model: aiSettings.fireworksModel,
        perplexity_base_url: aiSettings.perplexityEndpoint,
        perplexity_model: aiSettings.perplexityModel,
        custom_base_url: aiSettings.customEndpoint,
        custom_model: aiSettings.customModel,
        theme: generalSettings.theme,
        density: generalSettings.density,
        live_transparency: normalizeLiveTransparency(generalSettings.liveTransparency),
        language: activeLanguage,
        initial_prompt: initialPrompt,
        asr_engine: asrEngine,
        streaming_model: streamingModelId,
        whisper_model: selectedModel,
        selected_mic: selectedMic?.name || null,
        selected_system_device: selectedSystemDevice?.name || null,
        exclude_from_capture: windowSettings.excludeFromCapture,
        always_on_top: windowSettings.alwaysOnTop,
        close_to_tray: windowSettings.closeToTray,
        shortcut_toggle_window: windowSettings.shortcuts.toggle_window,
        shortcut_open_assistant: windowSettings.shortcuts.open_assistant,
        shortcut_open_transcription: windowSettings.shortcuts.open_transcription,
      }).catch(() => {});
    }, 300);

    return () => {
      if (settingsSaveTimerRef.current) {
        clearTimeout(settingsSaveTimerRef.current);
      }
    };
  }, [
    activeLanguage,
    asrEngine,
    aiSettings.customEndpoint,
    aiSettings.customModel,
    aiSettings.freellmapiEndpoint,
    aiSettings.freellmapiModel,
    aiSettings.openaiEndpoint,
    aiSettings.openaiModel,
    aiSettings.groqEndpoint,
    aiSettings.groqModel,
    aiSettings.openrouterEndpoint,
    aiSettings.openrouterModel,
    aiSettings.ollamaEndpoint,
    aiSettings.ollamaModel,
    aiSettings.geminiEndpoint,
    aiSettings.geminiModel,
    aiSettings.anthropicEndpoint,
    aiSettings.anthropicModel,
    aiSettings.deepseekEndpoint,
    aiSettings.deepseekModel,
    aiSettings.mistralEndpoint,
    aiSettings.mistralModel,
    aiSettings.xaiEndpoint,
    aiSettings.xaiModel,
    aiSettings.togetherEndpoint,
    aiSettings.togetherModel,
    aiSettings.cerebrasEndpoint,
    aiSettings.cerebrasModel,
    aiSettings.fireworksEndpoint,
    aiSettings.fireworksModel,
    aiSettings.perplexityEndpoint,
    aiSettings.perplexityModel,
    aiSettings.provider,
    generalSettings.density,
    generalSettings.liveTransparency,
    generalSettings.theme,
    initialPrompt,
    selectedMic,
    selectedModel,
    selectedSystemDevice,
    streamingModelId,
    windowSettings.alwaysOnTop,
    windowSettings.closeToTray,
    windowSettings.excludeFromCapture,
    windowSettings.shortcuts.open_assistant,
    windowSettings.shortcuts.open_transcription,
    windowSettings.shortcuts.toggle_window,
  ]);

  // Keep main window generalSettings.liveTransparency synced when adjusted from Live Assistant.
  useEffect(() => {
    let unlisten;
    let active = true;
    listen("live-transparency-updated", (event) => {
      const nextVal = event.payload?.transparency;
      if (!active || nextVal === undefined) return;
      const clamped = normalizeLiveTransparency(nextVal);
      setGeneralSettings((prev) =>
        prev.liveTransparency === clamped ? prev : { ...prev, liveTransparency: clamped },
      );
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

  useEffect(() => {
    document.documentElement.dataset.theme = generalSettings.theme;
    emit("theme-updated", { theme: generalSettings.theme }).catch(() => {});
  }, [generalSettings.theme]);

  useEffect(() => {
    document.documentElement.dataset.density = generalSettings.density;
  }, [generalSettings.density]);

  // Single authoritative provider status shared across TopHeader, AssistantWorkspace, and ProvidersPage.
  const providerStatus = useMemo(() => {
    const meta = getProviderMeta(aiSettings.provider);
    const info = llmProviders.find((p) => p.id === aiSettings.provider);
    const implemented = info ? Boolean(info.implemented) : meta.implemented;
    const hasStoredKey = Boolean(credentialStatuses?.[aiSettings.provider]?.has_key);
    const hasInlineKey = meta.keyField
      ? Boolean(aiSettings[meta.keyField]?.trim())
      : false;
    const model = aiSettings[meta.modelField] || meta.defaultModel || "";
    const testStatus = providerTestStatuses[aiSettings.provider] || "untested";
    return deriveProviderStatus({
      provider: aiSettings.provider,
      implemented,
      requiresApiKey: meta.requiresApiKey,
      hasStoredKey,
      hasInlineKey,
      testStatus,
      model,
    });
  }, [aiSettings, credentialStatuses, llmProviders, providerTestStatuses]);

  const value = {
    activeNav,
    setActiveNav,
    mobileMenuOpen,
    setMobileMenuOpen,
    toasts,
    addToast,
    dismissToast,
    appStatus,
    appStatusError,
    appStatusLoading,
    refreshAppStatus,
    audioDevices,
    setAudioDevices,
    devicesLoading,
    refreshAudioDevices,
    selectedMic,
    setSelectedMic,
    selectedSystemDevice,
    setSelectedSystemDevice,
    captureStatus,
    setCaptureStatus,
    refreshCaptureStatus,
    micActive: captureStatus.mic_active,
    systemAudioActive: captureStatus.system_audio_active,
    sessionActive,
    sessionStartedAtMs,
    overlayState,
    openWidgetWindow: () => openWidgetWindow().catch(() => {}),
    hideWidgetWindow: () => hideWidgetWindow().catch(() => {}),
    toggleWidgetWindow: () => toggleWidgetWindow().catch(() => {}),
    openLivePanel: () => openLivePanel().catch(() => {}),
    hideLivePanel: () => hideLivePanel().catch(() => {}),
    toggleLivePanel: () => toggleLivePanel().catch(() => {}),
    focusMainWindow: () => focusMainWindow().catch(() => {}),
    notifyConversationsUpdated,
    toggleSession,
    startMicCapture,
    stopMicCapture,
    startSystemAudioCapture,
    stopSystemAudioCapture,
    listWhisperModels,
    startTranscription,
    stopTranscription,
    selectedModel,
    setSelectedModel,
    modelCatalog,
    refreshModelCatalog,
    downloadStates,
    downloadModel,
    cancelDownload,
    asrEngine,
    switchAsrEngine,
    streamingModelId,
    setStreamingModelId,
    streamingCatalog,
    streamingStatus,
    streamingDownloadStates,
    streamingInitStage,
    downloadStreaming,
    cancelStreamingDownload,
    initializeStreaming,
    initializeWhisper,
    startTranscriptionSession,
    stopTranscriptionSession,
    transcriptionActive,
    transcriptionBusy,
    transcriptionStatus,
    transcriptionError,
    modelStatus,
    refreshModelStatus,
    pipelineDiagnostics,
    refreshPipelineDiagnostics,
    transcriptionMetrics,
    setTranscriptionMetrics,
    getTranscript,
    getTranscriptionMetrics,
    sessions,
    activeSession,
    activeSessionId,
    createNewSession,
    selectSession,
    renameSession,
    deleteSession,
    messages,
    sendMessage,
    clearMessages,
    transcripts,
    clearTranscripts,
    activeLanguage,
    setActiveLanguage,
    initialPrompt,
    setInitialPrompt,
    aiSettings,
    updateAiSettings,
    profile,
    profileBusy,
    refreshProfile,
    setProfileEnabledState,
    saveProfileBackground,
    uploadProfileResume,
    saveProfileResumeText,
    deleteProfileResume,
    saveJobDescMeta,
    uploadJobDesc,
    saveJobDescText,
    deleteJobDesc,
    saveProfileInstructions,
    addKnowledgeNote,
    uploadKnowledgeFile,
    updateKnowledgeItem,
    deleteKnowledgeItem,
    previewAssembledContext,
    providerStatus,
    llmProviders,
    credentialStatuses,
    credentialBusy,
    saveProviderApiKey,
    deleteProviderApiKey: deleteProviderApiKeyAction,
    providerTesting,
    providerTestResult,
    providerHealth,
    refreshProviderHealth,
    resetProviderHealth: resetProviderHealthAction,
    discoveredModels,
    setProviderTestStatus,
    testProviderConnection,
    assistantStreaming,
    activeLlmRequestId,
    cancelAssistantRequest,
    sendLlmCompletion,
    generalSettings,
    updateGeneralSettings,
    windowSettings,
    windowStatus,
    windowBusy,
    refreshWindowStatus,
    toggleScreenPrivacy,
    toggleAlwaysOnTop,
    toggleCloseToTray,
    saveGlobalShortcuts,
  };

  return <AppContext.Provider value={value}>{children}</AppContext.Provider>;
}

export function useApp() {
  const context = useContext(AppContext);
  if (!context) {
    throw new Error("useApp must be used within an AppProvider");
  }
  return context;
}
