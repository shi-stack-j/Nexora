import test from "node:test";
import assert from "node:assert/strict";
import { deriveProviderStatus } from "./providerStatus.js";
import {
  mergeTranscriptBatch,
  mergeTranscriptSegment,
  normalizeTranscriptPayload,
} from "./transcriptState.js";

test("provider status after saving credentials is configured (not connected) and canSend", () => {
  const status = deriveProviderStatus({
    provider: "freellmapi",
    implemented: true,
    hasStoredKey: true,
    hasInlineKey: false,
    testStatus: "untested",
    model: "auto",
  });
  assert.equal(status.state, "configured");
  assert.equal(status.configured, true);
  assert.equal(status.connected, false);
  assert.equal(status.canSend, true);
  assert.equal(status.label, "Key stored · Ready");
  assert.equal(status.headerLabel, "Ready · auto");
  assert.equal(status.badgeVariant, "info");
});

test("provider status after successful connection test is connected across screens", () => {
  const status = deriveProviderStatus({
    provider: "freellmapi",
    implemented: true,
    hasStoredKey: true,
    hasInlineKey: false,
    testStatus: "connected",
    model: "gemini-2.5-flash",
  });
  assert.equal(status.state, "connected");
  assert.equal(status.configured, true);
  assert.equal(status.connected, true);
  assert.equal(status.canSend, true);
  assert.equal(status.headerLabel, "Connected · gemini-2.5-flash");
  assert.equal(status.badgeVariant, "success");
  assert.equal(status.tone, "success");
});

test("provider status after failed connection test reports error", () => {
  const status = deriveProviderStatus({
    provider: "freellmapi",
    implemented: true,
    hasStoredKey: true,
    hasInlineKey: false,
    testStatus: "error",
    model: "auto",
  });
  assert.equal(status.state, "error");
  assert.equal(status.configured, true);
  assert.equal(status.connected, false);
  assert.equal(status.canSend, true);
  assert.equal(status.badgeVariant, "danger");
  assert.equal(status.tone, "danger");
});

test("provider status on startup distinguishes stored key vs missing key", () => {
  const withKey = deriveProviderStatus({
    provider: "freellmapi",
    hasStoredKey: true,
    testStatus: "untested",
    model: "auto",
  });
  const withoutKey = deriveProviderStatus({
    provider: "freellmapi",
    hasStoredKey: false,
    testStatus: "untested",
    model: "auto",
  });
  assert.equal(withKey.state, "configured");
  assert.equal(withoutKey.state, "unconfigured");
  assert.equal(withoutKey.canSend, false);
  assert.equal(withoutKey.configured, false);
});

test("provider status after deleting credentials reverts to unconfigured", () => {
  const beforeDelete = deriveProviderStatus({
    provider: "freellmapi",
    hasStoredKey: true,
    testStatus: "connected",
    model: "auto",
  });
  const afterDelete = deriveProviderStatus({
    provider: "freellmapi",
    hasStoredKey: false,
    hasInlineKey: false,
    testStatus: "untested",
    model: "auto",
  });
  assert.equal(beforeDelete.state, "connected");
  assert.equal(afterDelete.state, "unconfigured");
  assert.equal(afterDelete.canSend, false);
  assert.equal(afterDelete.connected, false);
});

test("unimplemented provider reports unimplemented and blocks sending", () => {
  const ollama = deriveProviderStatus({
    provider: "ollama",
    implemented: false,
    hasStoredKey: false,
    testStatus: "untested",
  });
  assert.equal(ollama.state, "unimplemented");
  assert.equal(ollama.canSend, false);
  assert.equal(ollama.configured, false);
});

test("normalizeTranscriptPayload accepts both event segment_id and backfill id", () => {
  const fromEvent = normalizeTranscriptPayload(
    {
      segment_id: "utt-1",
      source: "microphone",
      text: "Hello world",
      start_timestamp: 1000,
      end_timestamp: 2200,
      language: "en",
      is_final: false,
    },
    "12:00:01",
  );
  const fromBackfill = normalizeTranscriptPayload(
    {
      id: "utt-1",
      source: "system",
      text: "Hi there",
      start_timestamp: 2500,
      end_timestamp: 3600,
      language: "en",
      is_final: true,
    },
    "12:00:02",
  );
  assert.equal(fromEvent.id, "utt-1");
  assert.equal(fromEvent.source, "microphone");
  assert.equal(fromEvent.is_final, false);
  assert.equal(fromBackfill.id, "utt-1");
  assert.equal(fromBackfill.source, "system");
  assert.equal(fromBackfill.is_final, true);
  assert.equal(normalizeTranscriptPayload({ segment_id: "x", text: "   " }), null);
});

test("provisional utterance is replaced in place by finalized utterance and never downgraded", () => {
  const provisional = normalizeTranscriptPayload(
    {
      segment_id: "utt-42",
      source: "system",
      text: "What is your",
      start_timestamp: 5000,
      is_final: false,
    },
    "10:00:05",
  );
  const finalSeg = normalizeTranscriptPayload(
    {
      segment_id: "utt-42",
      source: "system",
      text: "What is your name?",
      start_timestamp: 5000,
      is_final: true,
    },
    "10:00:06",
  );
  const staleProvisional = normalizeTranscriptPayload(
    {
      segment_id: "utt-42",
      source: "system",
      text: "What is",
      start_timestamp: 5000,
      is_final: false,
    },
    "10:00:07",
  );

  let list = mergeTranscriptSegment([], provisional);
  assert.equal(list.length, 1);
  assert.equal(list[0].is_final, false);
  assert.equal(list[0].text, "What is your");

  list = mergeTranscriptSegment(list, finalSeg);
  assert.equal(list.length, 1);
  assert.equal(list[0].is_final, true);
  assert.equal(list[0].text, "What is your name?");

  // Stale provisional arriving after final must be ignored.
  const unchanged = mergeTranscriptSegment(list, staleProvisional);
  assert.equal(unchanged, list);
  assert.equal(unchanged[0].text, "What is your name?");
  assert.equal(unchanged[0].is_final, true);
});

test("mergeTranscriptBatch backfill preserves newer live events and keeps chronological order", () => {
  const liveEvent = normalizeTranscriptPayload(
    {
      segment_id: "utt-2",
      source: "microphone",
      text: "Sure, let me explain.",
      start_timestamp: 4000,
      is_final: true,
    },
    "10:00:04",
  );
  const backfill = [
    normalizeTranscriptPayload(
      {
        id: "utt-1",
        source: "system",
        text: "Can you walk through the design?",
        start_timestamp: 1000,
        is_final: true,
      },
      "10:00:01",
    ),
    normalizeTranscriptPayload(
      {
        id: "utt-2",
        source: "microphone",
        text: "Sure, let me",
        start_timestamp: 4000,
        is_final: false,
      },
      "10:00:03",
    ),
  ];

  const merged = mergeTranscriptBatch([liveEvent], backfill);
  assert.equal(merged.length, 2);
  assert.equal(merged[0].id, "utt-1");
  assert.equal(merged[0].source, "system");
  assert.equal(merged[1].id, "utt-2");
  assert.equal(merged[1].source, "microphone");
  // Finalized live segment must NOT be overwritten by older provisional backfill.
  assert.equal(merged[1].is_final, true);
  assert.equal(merged[1].text, "Sure, let me explain.");
});

test("main, live, and floating transcript views converge to identical shared state", () => {
  const events = [
    { segment_id: "a", source: "system", text: "Hello", start_timestamp: 100, is_final: true },
    { segment_id: "b", source: "microphone", text: "Hi", start_timestamp: 300, is_final: false },
    { segment_id: "b", source: "microphone", text: "Hi there!", start_timestamp: 300, is_final: true },
  ];

  const applyAll = (list, items) =>
    items.reduce(
      (acc, raw) => mergeTranscriptSegment(acc, normalizeTranscriptPayload(raw, "12:00:00")),
      list,
    );

  const liveView = applyAll([], events);
  const backfillView = mergeTranscriptBatch(
    [],
    [
      normalizeTranscriptPayload(
        { id: "a", source: "system", text: "Hello", start_timestamp: 100, is_final: true },
        "12:00:00",
      ),
      normalizeTranscriptPayload(
        { id: "b", source: "microphone", text: "Hi there!", start_timestamp: 300, is_final: true },
        "12:00:00",
      ),
    ],
  );

  assert.deepEqual(liveView, backfillView);
});
