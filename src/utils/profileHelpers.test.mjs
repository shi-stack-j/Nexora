import test from "node:test";
import assert from "node:assert/strict";
import {
  arrayBufferToBase64,
  extractionStatusMeta,
  formatBytes,
  isSupportedDocumentFile,
  summarizeActiveContext,
} from "./profileHelpers.js";

test("isSupportedDocumentFile allows pdf, docx, txt and rejects others", () => {
  assert.equal(isSupportedDocumentFile("resume.pdf"), true);
  assert.equal(isSupportedDocumentFile("CV.DOCX"), true);
  assert.equal(isSupportedDocumentFile("notes.txt"), true);
  assert.equal(isSupportedDocumentFile("script.exe"), false);
  assert.equal(isSupportedDocumentFile("image.png"), false);
  assert.equal(isSupportedDocumentFile(""), false);
});

test("extractionStatusMeta reports honest status badges", () => {
  assert.equal(extractionStatusMeta("succeeded").variant, "success");
  assert.equal(extractionStatusMeta("needs_ocr").label, "Needs OCR");
  assert.equal(extractionStatusMeta("empty").variant, "warning");
  assert.equal(extractionStatusMeta("failed").variant, "danger");
});

test("summarizeActiveContext reflects disabled and active categories accurately", () => {
  assert.equal(summarizeActiveContext(null).label, "Context off");
  assert.equal(
    summarizeActiveContext({ enabled: false, active_sections: ["Resume"] }).label,
    "Context paused",
  );
  assert.equal(
    summarizeActiveContext({ enabled: true, active_sections: [] }).label,
    "No context added",
  );
  const active = summarizeActiveContext({
    enabled: true,
    active_sections: ["Custom Instructions", "Job Description", "Resume"],
  });
  assert.equal(active.enabled, true);
  assert.equal(active.sections.length, 3);
  assert.match(active.label, /Resume/);
});

test("formatBytes and arrayBufferToBase64 encode accurately", () => {
  assert.equal(formatBytes(0), "0 B");
  assert.equal(formatBytes(512), "512 B");
  assert.equal(formatBytes(2048), "2.0 KB");
  const bytes = new Uint8Array([72, 105, 33]); // "Hi!"
  assert.equal(arrayBufferToBase64(bytes.buffer), "SGkh");
});
