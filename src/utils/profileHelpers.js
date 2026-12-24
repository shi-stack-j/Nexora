export const MAX_UPLOAD_BYTES = 10 * 1024 * 1024;
export const ALLOWED_EXTENSIONS = [".pdf", ".docx", ".txt"];

export function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function isSupportedDocumentFile(fileName) {
  const lower = String(fileName || "").trim().toLowerCase();
  return ALLOWED_EXTENSIONS.some((ext) => lower.endsWith(ext));
}

export function extractionStatusMeta(status) {
  switch (status) {
    case "succeeded":
      return { label: "Extracted", variant: "success", tone: "success" };
    case "needs_ocr":
      return { label: "Needs OCR", variant: "warning", tone: "warning" };
    case "empty":
      return { label: "Empty", variant: "warning", tone: "warning" };
    case "failed":
      return { label: "Extraction failed", variant: "danger", tone: "danger" };
    default:
      return { label: "Not processed", variant: "neutral", tone: "neutral" };
  }
}

export function summarizeActiveContext(profile) {
  if (!profile) {
    return { enabled: false, sections: [], label: "Context off" };
  }
  if (!profile.enabled) {
    return { enabled: false, sections: [], label: "Context paused" };
  }
  const sections = Array.isArray(profile.active_sections)
    ? profile.active_sections
    : [];
  if (sections.length === 0) {
    return { enabled: true, sections: [], label: "No context added" };
  }
  return {
    enabled: true,
    sections,
    label: `Context: ${sections.join(" · ")}`,
  };
}

export function arrayBufferToBase64(buffer) {
  const bytes = new Uint8Array(buffer);
  const chunkSize = 0x8000;
  let binary = "";
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }
  return btoa(binary);
}
