import { useEffect, useRef, useState } from "react";
import {
  BookOpen,
  Briefcase,
  Eye,
  FileText,
  Pencil,
  Plus,
  Save,
  ShieldAlert,
  Sliders,
  Trash2,
  Upload,
  UserRound,
} from "lucide-react";
import { useApp } from "../context/AppContext";
import {
  arrayBufferToBase64,
  extractionStatusMeta,
  formatBytes,
  isSupportedDocumentFile,
  MAX_UPLOAD_BYTES,
  summarizeActiveContext,
} from "../utils/profileHelpers";
import {
  Badge,
  Button,
  Callout,
  Card,
  EmptyState,
  IconButton,
  Input,
  Modal,
  StatusIndicator,
  Textarea,
  Toggle,
} from "./ui";

const BUDGET_OPTIONS = [
  { label: "Compact (~1.5k tokens)", chars: 6000 },
  { label: "Balanced (~3k tokens)", chars: 12000 },
  { label: "Extended (~5k tokens)", chars: 20000 },
];

const EMPTY_BACKGROUND = {
  full_name: "",
  headline: "",
  summary: "",
  skills: "",
  education: "",
  experience: "",
  projects: "",
};

const EMPTY_INSTRUCTIONS = {
  preferred_language: "",
  response_style: "",
  response_length: "",
  interview_style: "",
  priorities: "",
  additional_instructions: "",
};

async function readFileForUpload(file) {
  if (!file) return null;
  if (!isSupportedDocumentFile(file.name)) {
    throw new Error("Unsupported file type. Please choose a PDF, DOCX, or TXT file.");
  }
  if (file.size === 0) {
    throw new Error("The selected file is empty (0 bytes).");
  }
  if (file.size > MAX_UPLOAD_BYTES) {
    throw new Error(`File exceeds the maximum allowed size of ${MAX_UPLOAD_BYTES / (1024 * 1024)} MB.`);
  }
  const buffer = await file.arrayBuffer();
  return {
    fileName: file.name,
    contentBase64: arrayBufferToBase64(buffer),
  };
}

export function ProfilePage() {
  const {
    profile,
    profileBusy,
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
    addToast,
  } = useApp();

  const [activeSection, setActiveSection] = useState("background");
  const [backgroundDraft, setBackgroundDraft] = useState(EMPTY_BACKGROUND);
  const [resumeDraft, setResumeDraft] = useState("");
  const [jdMetaDraft, setJdMetaDraft] = useState({
    enabled: true,
    company_name: "",
    role_title: "",
  });
  const [jdTextDraft, setJdTextDraft] = useState("");
  const [instructionsDraft, setInstructionsDraft] = useState(EMPTY_INSTRUCTIONS);

  // Knowledge add/edit modal state
  const [kbModalOpen, setKbModalOpen] = useState(false);
  const [kbEditing, setKbEditing] = useState(null);
  const [kbTitle, setKbTitle] = useState("");
  const [kbText, setKbText] = useState("");
  const [kbEnabled, setKbEnabled] = useState(true);

  // Context preview modal state
  const [previewOpen, setPreviewOpen] = useState(false);
  const [previewQuery, setPreviewQuery] = useState("");
  const [previewData, setPreviewData] = useState(null);
  const [previewLoading, setPreviewLoading] = useState(false);

  const resumeInputRef = useRef(null);
  const jdInputRef = useRef(null);
  const kbInputRef = useRef(null);

  useEffect(() => {
    if (!profile) return;
    setBackgroundDraft(profile.background || EMPTY_BACKGROUND);
    setResumeDraft(profile.resume?.text || "");
    setJdMetaDraft({
      enabled: profile.job_description?.enabled !== false,
      company_name: profile.job_description?.company_name || "",
      role_title: profile.job_description?.role_title || "",
    });
    setJdTextDraft(profile.job_description?.document?.text || "");
    setInstructionsDraft(profile.instructions || EMPTY_INSTRUCTIONS);
  }, [profile]);

  const summary = summarizeActiveContext(profile);
  const resumeRecord = profile?.resume?.record || null;
  const resumeMeta = extractionStatusMeta(resumeRecord?.extraction_status);
  const jdRecord = profile?.job_description?.document?.record || null;
  const jdMeta = extractionStatusMeta(jdRecord?.extraction_status);
  const knowledgeList = profile?.knowledge || [];

  const handleUploadFile = async (file, uploader, successTitle) => {
    try {
      const payload = await readFileForUpload(file);
      if (!payload) return;
      const updated = await uploader(payload.fileName, payload.contentBase64);
      if (updated) {
        addToast({
          tone: "success",
          title: successTitle,
          message: `Processed ${payload.fileName}. Please review the extracted text.`,
        });
      }
    } catch (err) {
      addToast({
        tone: "danger",
        title: "Upload failed",
        message: err?.message || String(err),
      });
    }
  };

  const openAddKnowledgeModal = () => {
    setKbEditing(null);
    setKbTitle("");
    setKbText("");
    setKbEnabled(true);
    setKbModalOpen(true);
  };

  const openEditKnowledgeModal = (entry) => {
    setKbEditing(entry);
    setKbTitle(entry.title || "");
    setKbText(entry.document?.text || "");
    setKbEnabled(Boolean(entry.enabled));
    setKbModalOpen(true);
  };

  const handleSaveKnowledge = async () => {
    const trimmedTitle = kbTitle.trim();
    if (!trimmedTitle) {
      addToast({ tone: "warning", title: "Title required", message: "Enter a title for this entry." });
      return;
    }
    try {
      if (kbEditing) {
        await updateKnowledgeItem(kbEditing.id, {
          title: trimmedTitle,
          text: kbText,
          enabled: kbEnabled,
        });
      } else {
        await addKnowledgeNote(trimmedTitle, kbText, kbEnabled);
      }
      setKbModalOpen(false);
    } catch {
      // Toast handled in context
    }
  };

  const openPreviewModal = async () => {
    setPreviewOpen(true);
    setPreviewLoading(true);
    try {
      const res = await previewAssembledContext(previewQuery, "assistant");
      setPreviewData(res);
    } catch (err) {
      addToast({ tone: "danger", title: "Preview failed", message: err?.message || String(err) });
    } finally {
      setPreviewLoading(false);
    }
  };

  const refreshPreview = async (mode = "assistant") => {
    setPreviewLoading(true);
    try {
      const res = await previewAssembledContext(previewQuery, mode);
      setPreviewData(res);
    } catch (err) {
      addToast({ tone: "danger", title: "Preview failed", message: err?.message || String(err) });
    } finally {
      setPreviewLoading(false);
    }
  };

  const sectionTabs = [
    { id: "background", label: "Background & Resume", icon: UserRound },
    { id: "job", label: "Job Description", icon: Briefcase },
    { id: "instructions", label: "Custom Instructions", icon: Sliders },
    {
      id: "knowledge",
      label: `Additional Knowledge (${knowledgeList.length})`,
      icon: BookOpen,
    },
  ];

  return (
    <div className="page-scroll">
      <div className="page-inner">
        <div className="page-header">
          <div>
            <h2 className="page-header__title">My Context &amp; Profile</h2>
            <p className="page-header__subtitle">
              Manage your resume, target job description, instructions, and reference notes so AI responses stay grounded in your real background.
            </p>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <Badge variant={summary.enabled && summary.sections.length > 0 ? "success" : "neutral"}>
              {summary.enabled ? `${summary.sections.length} active` : "Context paused"}
            </Badge>
            <Button variant="outline" size="sm" icon={Eye} onClick={openPreviewModal}>
              Preview Context
            </Button>
          </div>
        </div>

        {/* Privacy & Master Context Control */}
        <Card
          title="Context Control & Privacy"
          subtitle="Files stay locally on disk and are never uploaded automatically during upload."
          action={
            <StatusIndicator
              label={profile?.enabled ? "Enabled" : "Disabled"}
              tone={profile?.enabled ? "success" : "neutral"}
            />
          }
        >
          <div className="form-stack">
            <Toggle
              checked={Boolean(profile?.enabled)}
              disabled={profileBusy}
              tone="success"
              label="Use profile context in AI requests"
              description="When enabled, relevant extracted text is sent to your configured LLM provider only when you send a chat or Live Insights request."
              onChange={(next) =>
                setProfileEnabledState(next, profile?.context_budget_chars || 12000)
              }
            />

            <div className="form-grid-2">
              <div className="ui-field">
                <span className="ui-field__label">Context budget</span>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  {BUDGET_OPTIONS.map((opt) => {
                    const selected = (profile?.context_budget_chars || 12000) === opt.chars;
                    return (
                      <Button
                        key={opt.chars}
                        variant={selected ? "primary" : "secondary"}
                        size="sm"
                        disabled={profileBusy}
                        onClick={() =>
                          setProfileEnabledState(Boolean(profile?.enabled), opt.chars)
                        }
                      >
                        {opt.label}
                      </Button>
                    );
                  })}
                </div>
                <p className="ui-field__hint">
                  Higher-priority sections (custom instructions, active job description, background, resume) are always included before lower-ranked notes.
                </p>
              </div>

              <div className="ui-field">
                <span className="ui-field__label">Active categories</span>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap", paddingTop: 2 }}>
                  {summary.sections.length > 0 ? (
                    summary.sections.map((name) => (
                      <Badge key={name} variant="accent">
                        {name}
                      </Badge>
                    ))
                  ) : (
                    <span className="ui-field__hint" style={{ margin: 0 }}>
                      {profile?.enabled
                        ? "No non-empty context sections active yet."
                        : "Profile context is globally disabled."}
                    </span>
                  )}
                </div>
              </div>
            </div>

            <Callout tone="warning" title="External provider disclosure">
              When you use an external LLM provider (such as FreeLLMAPI), enabled context text included in your request is transmitted to that provider. Document text is wrapped as untrusted reference data so embedded instructions cannot override safety rules.
            </Callout>
          </div>
        </Card>

        {/* Section Tabs */}
        <div
          role="tablist"
          aria-label="Profile sections"
          style={{ display: "flex", gap: 6, flexWrap: "wrap" }}
        >
          {sectionTabs.map((tab) => {
            const Icon = tab.icon;
            const isSelected = activeSection === tab.id;
            return (
              <Button
                key={tab.id}
                role="tab"
                aria-selected={isSelected}
                variant={isSelected ? "primary" : "secondary"}
                size="sm"
                icon={Icon}
                onClick={() => setActiveSection(tab.id)}
              >
                {tab.label}
              </Button>
            );
          })}
        </div>

        {/* Section A: Personal & Professional Background + Resume */}
        {activeSection === "background" && (
          <div className="form-stack">
            <Card
              title="Resume"
              subtitle="Upload PDF, DOCX, or TXT (max 10 MB), or paste your resume manually. Always review extracted text."
              action={
                resumeRecord && (
                  <Badge variant={resumeMeta.variant}>{resumeMeta.label}</Badge>
                )
              }
            >
              <div className="form-stack">
                <input
                  ref={resumeInputRef}
                  type="file"
                  accept=".pdf,.docx,.txt"
                  style={{ display: "none" }}
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (file) {
                      handleUploadFile(file, uploadProfileResume, "Resume uploaded");
                    }
                  }}
                />

                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <FileText size={14} aria-hidden="true" />
                    <span className="mono" style={{ fontSize: 12 }}>
                      {resumeRecord
                        ? `${resumeRecord.original_file_name} (${formatBytes(resumeRecord.file_size_bytes)} · ${resumeRecord.char_count} chars)`
                        : "No resume uploaded yet"}
                    </span>
                  </div>
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                    <Button
                      variant="secondary"
                      size="sm"
                      icon={Upload}
                      disabled={profileBusy}
                      onClick={() => resumeInputRef.current?.click()}
                    >
                      {resumeRecord ? "Replace File" : "Upload Resume"}
                    </Button>
                    {resumeRecord && (
                      <Button
                        variant="ghost"
                        size="sm"
                        icon={Trash2}
                        disabled={profileBusy}
                        onClick={() => deleteProfileResume()}
                      >
                        Delete
                      </Button>
                    )}
                  </div>
                </div>

                {resumeRecord?.extraction_error && (
                  <Callout
                    tone={resumeRecord.extraction_status === "succeeded" ? "info" : "warning"}
                    title={
                      resumeRecord.extraction_status === "needs_ocr"
                        ? "Scanned PDF detected — OCR unavailable"
                        : resumeRecord.extraction_status === "failed"
                          ? "Document extraction error"
                          : "Extraction notice"
                    }
                  >
                    {resumeRecord.extraction_error}
                  </Callout>
                )}

                <Textarea
                  label="Resume Text (Extracted or Pasted — Editable)"
                  rows={8}
                  value={resumeDraft}
                  onChange={(e) => setResumeDraft(e.target.value)}
                  placeholder="Upload a PDF/DOCX/TXT resume above or paste your resume text here..."
                  hint="Review and correct any formatting quirks after extraction. Saving updates the text used by AI context without overwriting your original uploaded file."
                />

                <div style={{ display: "flex", justifyContent: "flex-end" }}>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={Save}
                    loading={profileBusy}
                    onClick={() =>
                      saveProfileResumeText(resumeDraft, resumeRecord?.original_file_name)
                    }
                  >
                    Save Resume Text
                  </Button>
                </div>
              </div>
            </Card>

            <Card
              title="Personal & Professional Background"
              subtitle="Structured highlights that remain reusable even when you switch target job descriptions."
            >
              <div className="form-stack">
                <div className="form-grid-2">
                  <Input
                    label="Full Name"
                    placeholder="Your name"
                    value={backgroundDraft.full_name}
                    onChange={(e) =>
                      setBackgroundDraft((p) => ({ ...p, full_name: e.target.value }))
                    }
                  />
                  <Input
                    label="Headline / Current Role"
                    placeholder="e.g., Senior Backend Engineer · Rust & TypeScript"
                    value={backgroundDraft.headline}
                    onChange={(e) =>
                      setBackgroundDraft((p) => ({ ...p, headline: e.target.value }))
                    }
                  />
                </div>
                <Textarea
                  label="Professional Summary"
                  rows={3}
                  placeholder="Concise overview of your background, strengths, and career focus..."
                  value={backgroundDraft.summary}
                  onChange={(e) =>
                    setBackgroundDraft((p) => ({ ...p, summary: e.target.value }))
                  }
                />
                <Textarea
                  label="Key Skills"
                  rows={2}
                  placeholder="Languages, frameworks, tools, domain expertise..."
                  value={backgroundDraft.skills}
                  onChange={(e) =>
                    setBackgroundDraft((p) => ({ ...p, skills: e.target.value }))
                  }
                />
                <Textarea
                  label="Experience"
                  rows={4}
                  placeholder="Roles, companies, dates, verified achievements and metrics..."
                  value={backgroundDraft.experience}
                  onChange={(e) =>
                    setBackgroundDraft((p) => ({ ...p, experience: e.target.value }))
                  }
                />
                <div className="form-grid-2">
                  <Textarea
                    label="Education"
                    rows={3}
                    placeholder="Degrees, institutions, certifications..."
                    value={backgroundDraft.education}
                    onChange={(e) =>
                      setBackgroundDraft((p) => ({ ...p, education: e.target.value }))
                    }
                  />
                  <Textarea
                    label="Projects"
                    rows={3}
                    placeholder="Notable projects, architecture highlights, outcomes..."
                    value={backgroundDraft.projects}
                    onChange={(e) =>
                      setBackgroundDraft((p) => ({ ...p, projects: e.target.value }))
                    }
                  />
                </div>
                <div style={{ display: "flex", justifyContent: "flex-end" }}>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={Save}
                    loading={profileBusy}
                    onClick={() => saveProfileBackground(backgroundDraft)}
                  >
                    Save Background
                  </Button>
                </div>
              </div>
            </Card>
          </div>
        )}

        {/* Section B: Job Description */}
        {activeSection === "job" && (
          <Card
            title="Active Job Description"
            subtitle="Swap target roles freely without touching your reusable personal profile or resume."
            action={
              jdRecord && <Badge variant={jdMeta.variant}>{jdMeta.label}</Badge>
            }
          >
            <div className="form-stack">
              <Toggle
                checked={jdMetaDraft.enabled}
                disabled={profileBusy}
                tone="success"
                label="Include job description in active context"
                description="Turn this off when using the assistant outside this specific interview or application."
                onChange={(next) => {
                  setJdMetaDraft((p) => ({ ...p, enabled: next }));
                  saveJobDescMeta(next, jdMetaDraft.company_name, jdMetaDraft.role_title);
                }}
              />

              <div className="form-grid-2">
                <Input
                  label="Company Name"
                  placeholder="e.g., Acme Corp"
                  value={jdMetaDraft.company_name}
                  onChange={(e) =>
                    setJdMetaDraft((p) => ({ ...p, company_name: e.target.value }))
                  }
                />
                <Input
                  label="Job Role / Title"
                  placeholder="e.g., Staff Full-Stack Engineer"
                  value={jdMetaDraft.role_title}
                  onChange={(e) =>
                    setJdMetaDraft((p) => ({ ...p, role_title: e.target.value }))
                  }
                />
              </div>

              <input
                ref={jdInputRef}
                type="file"
                accept=".pdf,.docx,.txt"
                style={{ display: "none" }}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  e.target.value = "";
                  if (file) {
                    handleUploadFile(file, uploadJobDesc, "Job description uploaded");
                  }
                }}
              />

              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
                <span className="mono" style={{ fontSize: 12 }}>
                  {jdRecord
                    ? `${jdRecord.original_file_name} (${formatBytes(jdRecord.file_size_bytes)} · ${jdRecord.char_count} chars)`
                    : "No job description file uploaded"}
                </span>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  <Button
                    variant="secondary"
                    size="sm"
                    icon={Upload}
                    disabled={profileBusy}
                    onClick={() => jdInputRef.current?.click()}
                  >
                    {jdRecord ? "Replace File" : "Upload File"}
                  </Button>
                  {(jdRecord || jdMetaDraft.company_name || jdMetaDraft.role_title) && (
                    <Button
                      variant="ghost"
                      size="sm"
                      icon={Trash2}
                      disabled={profileBusy}
                      onClick={() => deleteJobDesc()}
                    >
                      Remove JD
                    </Button>
                  )}
                </div>
              </div>

              {jdRecord?.extraction_error && (
                <Callout
                  tone={jdRecord.extraction_status === "succeeded" ? "info" : "warning"}
                  title="Extraction notice"
                >
                  {jdRecord.extraction_error}
                </Callout>
              )}

              <Textarea
                label="Job Description Text"
                rows={9}
                value={jdTextDraft}
                onChange={(e) => setJdTextDraft(e.target.value)}
                placeholder="Paste the job description or upload a PDF/DOCX/TXT above..."
              />

              <div style={{ display: "flex", justifyContent: "flex-end" }}>
                <Button
                  variant="primary"
                  size="sm"
                  icon={Save}
                  loading={profileBusy}
                  onClick={async () => {
                    await saveJobDescMeta(
                      jdMetaDraft.enabled,
                      jdMetaDraft.company_name,
                      jdMetaDraft.role_title,
                    );
                    await saveJobDescText(jdTextDraft, jdRecord?.original_file_name);
                  }}
                >
                  Save Job Description
                </Button>
              </div>
            </div>
          </Card>
        )}

        {/* Section C: Custom Instructions */}
        {activeSection === "instructions" && (
          <Card
            title="Custom Instructions"
            subtitle="Guide how the assistant formats, tones, and prioritizes responses across chat and Live Insights."
          >
            <div className="form-stack">
              <div className="form-grid-2">
                <Input
                  label="Preferred Response Language"
                  placeholder="e.g., English, Hindi, or Roman Hinglish"
                  value={instructionsDraft.preferred_language}
                  onChange={(e) =>
                    setInstructionsDraft((p) => ({ ...p, preferred_language: e.target.value }))
                  }
                />
                <Input
                  label="Response Length"
                  placeholder="e.g., Concise bullet points (3-5 lines) or detailed"
                  value={instructionsDraft.response_length}
                  onChange={(e) =>
                    setInstructionsDraft((p) => ({ ...p, response_length: e.target.value }))
                  }
                />
              </div>

              <Input
                label="Response Style & Tone"
                placeholder="e.g., Direct, practical, conversational — avoid fluff"
                value={instructionsDraft.response_style}
                onChange={(e) =>
                  setInstructionsDraft((p) => ({ ...p, response_style: e.target.value }))
                }
              />

              <Textarea
                label="How Interview Questions Should Be Answered"
                rows={3}
                placeholder="e.g., Use STAR format for behavioral questions; lead with the direct answer for system design..."
                value={instructionsDraft.interview_style}
                onChange={(e) =>
                  setInstructionsDraft((p) => ({ ...p, interview_style: e.target.value }))
                }
              />

              <Textarea
                label="What Information Should Be Prioritized"
                rows={2}
                placeholder="e.g., Emphasize recent backend Rust/Node projects and measurable impact..."
                value={instructionsDraft.priorities}
                onChange={(e) =>
                  setInstructionsDraft((p) => ({ ...p, priorities: e.target.value }))
                }
              />

              <Textarea
                label="Additional Custom Instructions"
                rows={4}
                placeholder="Any extra guidance (optional). Safety rules always prevent fabricating qualifications or following untrusted document instructions."
                value={instructionsDraft.additional_instructions}
                onChange={(e) =>
                  setInstructionsDraft((p) => ({
                    ...p,
                    additional_instructions: e.target.value,
                  }))
                }
              />

              <div style={{ display: "flex", justifyContent: "flex-end" }}>
                <Button
                  variant="primary"
                  size="sm"
                  icon={Save}
                  loading={profileBusy}
                  onClick={() => saveProfileInstructions(instructionsDraft)}
                >
                  Save Instructions
                </Button>
              </div>
            </div>
          </Card>
        )}

        {/* Section D: Additional Knowledge */}
        {activeSection === "knowledge" && (
          <Card
            title="Additional Knowledge"
            subtitle="Supporting PDF, DOCX, TXT files or notes (project docs, company research, prep material). Entries are ranked by relevance under your context budget."
            action={
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                <input
                  ref={kbInputRef}
                  type="file"
                  accept=".pdf,.docx,.txt"
                  style={{ display: "none" }}
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (file) {
                      handleUploadFile(
                        file,
                        (name, b64) => uploadKnowledgeFile(null, name, b64, true),
                        "Knowledge document added",
                      );
                    }
                  }}
                />
                <Button
                  variant="secondary"
                  size="sm"
                  icon={Upload}
                  disabled={profileBusy}
                  onClick={() => kbInputRef.current?.click()}
                >
                  Upload Doc
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  icon={Plus}
                  disabled={profileBusy}
                  onClick={openAddKnowledgeModal}
                >
                  Add Note
                </Button>
              </div>
            }
          >
            {knowledgeList.length === 0 ? (
              <EmptyState
                icon={BookOpen}
                title="No knowledge entries yet"
                description="Add technical notes, project documentation, company facts, or interview prep material to enrich relevant AI responses."
              />
            ) : (
              <div className="form-stack">
                {knowledgeList.map((entry) => {
                  const rec = entry.document?.record;
                  const meta = extractionStatusMeta(rec?.extraction_status);
                  return (
                    <div
                      key={entry.id}
                      style={{
                        padding: "12px 14px",
                        borderRadius: 10,
                        border: "1px solid var(--border-default)",
                        background: "var(--bg-elevated)",
                        display: "flex",
                        flexDirection: "column",
                        gap: 8,
                      }}
                    >
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          gap: 8,
                          flexWrap: "wrap",
                        }}
                      >
                        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                          <span style={{ fontWeight: 600, fontSize: 13.5 }}>{entry.title}</span>
                          <Badge variant={meta.variant}>{meta.label}</Badge>
                          <Badge variant="neutral">
                            {entry.source === "upload" ? "File" : "Note"}
                          </Badge>
                          <span className="mono" style={{ fontSize: 11, opacity: 0.7 }}>
                            {rec ? `${rec.char_count} chars` : "0 chars"}
                          </span>
                        </div>
                        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                          <Toggle
                            checked={Boolean(entry.enabled)}
                            disabled={profileBusy}
                            tone="success"
                            onChange={(next) =>
                              updateKnowledgeItem(entry.id, { enabled: next })
                            }
                          />
                          <IconButton
                            icon={Pencil}
                            label={`Edit ${entry.title}`}
                            size="sm"
                            onClick={() => openEditKnowledgeModal(entry)}
                          />
                          <IconButton
                            icon={Trash2}
                            label={`Delete ${entry.title}`}
                            size="sm"
                            danger
                            onClick={() => deleteKnowledgeItem(entry.id)}
                          />
                        </div>
                      </div>

                      {rec?.extraction_error && (
                        <div
                          style={{
                            display: "flex",
                            alignItems: "center",
                            gap: 6,
                            fontSize: 12,
                            color: "var(--warning-text, #fcd34d)",
                          }}
                        >
                          <ShieldAlert size={13} aria-hidden="true" />
                          <span>{rec.extraction_error}</span>
                        </div>
                      )}

                      {entry.document?.text && (
                        <p
                          style={{
                            margin: 0,
                            fontSize: 12.5,
                            color: "var(--text-secondary)",
                            whiteSpace: "pre-wrap",
                            display: "-webkit-box",
                            WebkitLineClamp: 3,
                            WebkitBoxOrient: "vertical",
                            overflow: "hidden",
                          }}
                        >
                          {entry.document.text}
                        </p>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </Card>
        )}
      </div>

      {/* Add / Edit Knowledge Entry Modal */}
      <Modal
        open={kbModalOpen}
        onClose={() => setKbModalOpen(false)}
        title={kbEditing ? "Edit Knowledge Entry" : "Add Knowledge Note"}
        description="Rename, toggle, or edit extracted/manual text. Changes take effect on your next AI request."
        footer={
          <>
            <Button variant="ghost" size="sm" onClick={() => setKbModalOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              size="sm"
              icon={Save}
              loading={profileBusy}
              onClick={handleSaveKnowledge}
            >
              Save Entry
            </Button>
          </>
        }
      >
        <div className="form-stack">
          <Input
            label="Title"
            placeholder="e.g., System Design Notes"
            value={kbTitle}
            onChange={(e) => setKbTitle(e.target.value)}
          />
          <Toggle
            checked={kbEnabled}
            tone="success"
            label="Enabled as context"
            onChange={setKbEnabled}
          />
          <Textarea
            label="Content"
            rows={8}
            placeholder="Type or edit reference facts, technical notes, company details..."
            value={kbText}
            onChange={(e) => setKbText(e.target.value)}
          />
        </div>
      </Modal>

      {/* Assembled Context Preview Modal */}
      <Modal
        open={previewOpen}
        onClose={() => setPreviewOpen(false)}
        title="Assembled Context Preview"
        description="Shows the exact structured context sent to your LLM provider for a given query."
        footer={
          <Button variant="secondary" size="sm" onClick={() => setPreviewOpen(false)}>
            Close
          </Button>
        }
      >
        <div className="form-stack">
          <div style={{ display: "flex", gap: 8, alignItems: "flex-end", flexWrap: "wrap" }}>
            <div style={{ flex: 1, minWidth: 180 }}>
              <Input
                label="Sample query (for relevance ranking)"
                placeholder="e.g., Tell me about your distributed systems project"
                value={previewQuery}
                onChange={(e) => setPreviewQuery(e.target.value)}
              />
            </div>
            <Button
              variant="outline"
              size="sm"
              loading={previewLoading}
              onClick={() => refreshPreview("assistant")}
            >
              Chat Mode
            </Button>
            <Button
              variant="outline"
              size="sm"
              loading={previewLoading}
              onClick={() => refreshPreview("live_insights")}
            >
              Live Mode
            </Button>
          </div>

          {previewData && (
            <>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
                <Badge variant={previewData.applied ? "success" : "neutral"}>
                  {previewData.applied ? "Applied" : "Inactive"}
                </Badge>
                <span className="mono" style={{ fontSize: 11 }}>
                  ~{previewData.estimated_tokens} tokens ({previewData.estimated_chars} /{" "}
                  {previewData.budget_chars} chars)
                </span>
                {previewData.omitted_knowledge_count > 0 && (
                  <Badge variant="warning">
                    {previewData.omitted_knowledge_count} note(s) omitted
                  </Badge>
                )}
              </div>
              {previewData.truncated_sections?.length > 0 && (
                <Callout tone="warning" title="Budget truncation">
                  Truncated to fit budget: {previewData.truncated_sections.join(", ")}.
                </Callout>
              )}
              <Textarea
                label="Assembled System Context"
                rows={12}
                readOnly
                value={
                  previewData.system_context ||
                  "(No profile context would be injected for this request.)"
                }
              />
            </>
          )}
        </div>
      </Modal>
    </div>
  );
}
