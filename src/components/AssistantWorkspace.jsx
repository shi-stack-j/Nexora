import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowUp,
  AudioLines,
  Bot,
  Cpu,
  FileText,
  Languages,
  ListChecks,
  MessageSquare,
  Square,
  Trash2,
  User,
} from "lucide-react";
import { useApp } from "../context/AppContext";
import { getProviderMeta } from "../utils/providerConfig";
import { MarkdownRenderer } from "./MarkdownRenderer";
import { BRAND_NAME, BRAND_TAGLINE, BrandMark } from "./BrandLogo";
import { Button, Callout, Modal } from "./ui";

const SUGGESTIONS = [
  {
    icon: FileText,
    title: "Summarize meeting notes",
    desc: "Draft a prompt to condense live transcript segments into key takeaways.",
    prompt: "Summarize the key points, decisions, and open questions from this meeting.",
  },
  {
    icon: ListChecks,
    title: "Extract action items",
    desc: "Prepare a follow-up checklist grouped by owner and deadline.",
    prompt: "List all action items mentioned, including who owns each task and any deadlines.",
  },
  {
    icon: Languages,
    title: "Translate Hinglish notes",
    desc: "Convert mixed Hindi-English transcripts into clean English prose.",
    prompt: "Translate these Hinglish notes into concise, professional English.",
  },
  {
    icon: AudioLines,
    title: "Review audio setup",
    desc: "Draft a quick checklist to verify microphone and loopback capture.",
    prompt: "Help me write a concise pre-meeting checklist for microphone and system audio capture.",
  },
];

export function AssistantWorkspace() {
  const {
    messages,
    sendMessage,
    clearMessages,
    setActiveNav,
    aiSettings,
    profile,
    providerStatus,
    assistantStreaming,
    cancelAssistantRequest,
  } = useApp();
  const activeProfileCount = profile?.enabled ? (profile.active_sections?.length || 0) : 0;
  const providerMeta = getProviderMeta(aiSettings.provider);
  const activeModel = aiSettings[providerMeta.modelField] || providerMeta.defaultModel || "";
  const [inputValue, setInputValue] = useState("");
  const [confirmClearOpen, setConfirmClearOpen] = useState(false);
  const threadRef = useRef(null);
  const stickToBottomRef = useRef(true);
  const messagesEndRef = useRef(null);
  const textareaRef = useRef(null);

  const handleThreadScroll = () => {
    const el = threadRef.current;
    if (!el) return;
    stickToBottomRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 96;
  };

  useEffect(() => {
    if (!stickToBottomRef.current) return;
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages]);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
  }, [inputValue]);

  const submitMessage = () => {
    const trimmed = inputValue.trim();
    if (!trimmed) return;
    sendMessage(trimmed);
    setInputValue("");
    if (textareaRef.current) {
      textareaRef.current.style.height = "auto";
    }
  };

  const handleSubmit = (e) => {
    e.preventDefault();
    submitMessage();
  };

  const handleKeyDown = (e) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submitMessage();
    }
  };

  const applySuggestion = (prompt) => {
    setInputValue(prompt);
    textareaRef.current?.focus();
  };

  return (
    <div className="assistant">
      <div className="assistant__thread" ref={threadRef} onScroll={handleThreadScroll}>
        <div className="assistant__thread-inner">
          {(!providerStatus.configured || providerStatus.state === "error") && (
            <Callout
              tone={providerStatus.state === "error" ? "danger" : "warning"}
              title={
                providerStatus.state === "error"
                  ? "Provider connection failed"
                  : providerStatus.state === "unimplemented"
                    ? `Provider "${aiSettings.provider}" not implemented yet`
                    : providerStatus.label === "Model required"
                      ? `${providerMeta.name} model required`
                      : `${providerMeta.name} key required`
              }
              action={
                <Button
                  variant="outline"
                  size="sm"
                  icon={Cpu}
                  onClick={() => setActiveNav("providers")}
                >
                  Providers
                </Button>
              }
            >
              {providerStatus.tooltip}
            </Callout>
          )}

          {messages.length === 0 ? (
            <div className="assistant__welcome">
              <div className="assistant__welcome-mark" aria-hidden="true">
                <BrandMark size={26} />
              </div>
              <h2 className="assistant__welcome-title">{BRAND_NAME}</h2>
              <p className="assistant__welcome-sub">
                {BRAND_TAGLINE} Ask anything, synthesize live meetings, or ground answers in your workspace context with your chosen AI provider.
              </p>

              <div className="assistant__suggestions">
                {SUGGESTIONS.map((item) => {
                  const Icon = item.icon;
                  return (
                    <button
                      key={item.title}
                      type="button"
                      className="suggestion-card"
                      onClick={() => applySuggestion(item.prompt)}
                    >
                      <span className="suggestion-card__icon" aria-hidden="true">
                        <Icon size={14} strokeWidth={1.85} />
                      </span>
                      <span>
                        <div className="suggestion-card__title">{item.title}</div>
                        <div className="suggestion-card__desc">{item.desc}</div>
                      </span>
                    </button>
                  );
                })}
              </div>
            </div>
          ) : (
            messages.map((msg) => {
              const isUser = msg.sender === "user";
              const isNotice = msg.sender === "notice";

              return (
                <article
                  key={msg.id}
                  className={`msg ${isUser ? "msg--user" : ""}`}
                >
                  {!isUser && (
                    <div
                      className={`msg__avatar ${isNotice ? "msg__avatar--system" : "msg__avatar--assistant"}`}
                      aria-hidden="true"
                    >
                      {isNotice ? (
                        <AlertTriangle size={14} strokeWidth={1.9} />
                      ) : (
                        <Bot size={14} strokeWidth={1.9} />
                      )}
                    </div>
                  )}

                  <div className="msg__body">
                    <div className="msg__meta">
                      <span className="msg__sender">
                        {isUser ? "You" : isNotice ? "System notice" : "Assistant"}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className="mono">{msg.timestamp}</span>
                    </div>
                    <div
                      className={`msg__bubble ${
                        isUser
                          ? "msg__bubble--user"
                          : isNotice
                            ? "msg__bubble--notice"
                            : "msg__bubble--assistant"
                      }`}
                    >
                      {isUser || isNotice ? (
                        msg.text
                      ) : msg.text ? (
                        <MarkdownRenderer
                          content={msg.text}
                          streaming={Boolean(msg.streaming)}
                        />
                      ) : msg.streaming ? (
                        <span style={{ color: "var(--text-muted)" }}>Thinking…</span>
                      ) : null}
                    </div>
                  </div>

                  {isUser && (
                    <div className="msg__avatar msg__avatar--user" aria-hidden="true">
                      <User size={14} strokeWidth={1.9} />
                    </div>
                  )}
                </article>
              );
            })
          )}
          <div ref={messagesEndRef} />
        </div>
      </div>

      {/* Composer */}
      <div className="composer-area">
        <form className="composer" autoComplete="off" onSubmit={handleSubmit}>
          <label htmlFor="assistant-composer" className="sr-only">
            Message input
          </label>
          <textarea
            id="assistant-composer"
            ref={textareaRef}
            rows={1}
            value={inputValue}
            onChange={(e) => setInputValue(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="Write a prompt for your current session…"
            className="composer__input"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            writingsuggestions="false"
          />

          <div className="composer__bar">
            <div className="composer__hints">
              <span className="composer__hint">
                <kbd className="kbd">Enter</kbd>
                <span>to send</span>
              </span>
              <span className="composer__hint">
                <kbd className="kbd">Shift</kbd>
                <span>+</span>
                <kbd className="kbd">Enter</kbd>
                <span>new line</span>
              </span>
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
              {messages.length > 0 && (
                <Button
                  variant="ghost"
                  size="sm"
                  icon={Trash2}
                  onClick={() => setConfirmClearOpen(true)}
                >
                  Clear
                </Button>
              )}
              {assistantStreaming ? (
                <Button
                  variant="danger"
                  size="sm"
                  icon={Square}
                  onClick={cancelAssistantRequest}
                >
                  Stop
                </Button>
              ) : (
                <Button
                  type="submit"
                  variant="primary"
                  size="sm"
                  disabled={!inputValue.trim()}
                  icon={ArrowUp}
                >
                  Send
                </Button>
              )}
            </div>
          </div>
        </form>
        <p className="composer__disclaimer">
          <MessageSquare size={11} style={{ verticalAlign: "-1px", marginRight: 5 }} aria-hidden="true" />
          Conversations saved locally.{" "}
          {providerStatus.connected
            ? `Connected via ${providerMeta.name} (${activeModel}).`
            : providerStatus.state === "configured"
              ? `Configured via ${providerMeta.name} (${activeModel} · untested).`
              : "No simulated AI responses."}
          {activeProfileCount > 0
            ? ` · Using ${activeProfileCount} profile context section${activeProfileCount === 1 ? "" : "s"}.`
            : ""}
        </p>
      </div>

      <Modal
        open={confirmClearOpen}
        onClose={() => setConfirmClearOpen(false)}
        title="Clear session messages?"
        description="This removes all messages from the current saved conversation."
        footer={
          <>
            <Button variant="ghost" size="sm" onClick={() => setConfirmClearOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="danger"
              size="sm"
              icon={Trash2}
              onClick={() => {
                clearMessages();
                setConfirmClearOpen(false);
              }}
            >
              Clear session
            </Button>
          </>
        }
      >
        Cleared messages are permanently removed from this saved conversation.
      </Modal>
    </div>
  );
}
