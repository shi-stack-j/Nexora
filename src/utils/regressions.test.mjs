import test from "node:test";
import assert from "node:assert/strict";
import { deriveProviderStatus } from "./providerStatus.js";
import {
  mergeTranscriptBatch,
  mergeTranscriptSegment,
  normalizeTranscriptPayload,
  splitConfirmedAndProvisional,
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

test("mergeTranscriptSegment handles monotonic append, in-place tail update, out-of-order insert, and splitConfirmedAndProvisional", () => {
  let list = [];
  // Build 500 finalized segments in chronological order.
  for (let i = 0; i < 500; i += 1) {
    list = mergeTranscriptSegment(list, {
      id: `utt-mic-${i}`,
      source: "microphone",
      text: `Final sentence ${i}`,
      start_timestamp: i * 1000,
      end_timestamp: i * 1000 + 800,
      language: "en",
      is_final: true,
    });
  }
  assert.equal(list.length, 500);

  // Append live provisional and update it repeatedly in place at the tail.
  list = mergeTranscriptSegment(list, {
    id: "utt-mic-500",
    source: "microphone",
    text: "Working on",
    start_timestamp: 500000,
    end_timestamp: 500500,
    language: "en",
    is_final: false,
  });
  list = mergeTranscriptSegment(list, {
    id: "utt-mic-500",
    source: "microphone",
    text: "Working on latency",
    start_timestamp: 500000,
    end_timestamp: 501000,
    language: "en",
    is_final: false,
  });
  assert.equal(list.length, 501);
  assert.equal(list[500].text, "Working on latency");
  assert.equal(list[500].is_final, false);

  // Split view cleanly separates 500 confirmed and 1 provisional without mutation.
  const split = splitConfirmedAndProvisional(list);
  assert.equal(split.confirmed.length, 500);
  assert.equal(split.provisional.length, 1);
  assert.equal(split.provisional[0].id, "utt-mic-500");

  // Out-of-order system backfill still inserts in chronological position.
  list = mergeTranscriptSegment(list, {
    id: "utt-sys-backfill",
    source: "system",
    text: "Earlier system prompt",
    start_timestamp: 2500,
    end_timestamp: 2900,
    language: "en",
    is_final: true,
  });
  assert.equal(list.length, 502);
  assert.equal(list[3].id, "utt-sys-backfill");
  assert.equal(list[501].id, "utt-mic-500");
});

test("streaming confirmed_text and provisional_text merge in place and promote cleanly on final", () => {
  const p1 = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-1",
      source: "microphone",
      text: "Hello",
      confirmed_text: "",
      provisional_text: "Hello",
      engine: "sherpa_onnx_streaming",
      update_interval_ms: 120,
      start_timestamp: 100,
      end_timestamp: 420,
      language: "en",
      is_final: false,
    },
    "14:00:01",
  );
  const p2 = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-1",
      source: "microphone",
      text: "Hello can you explain",
      confirmed_text: "Hello",
      provisional_text: "can you explain",
      engine: "sherpa_onnx_streaming",
      update_interval_ms: 150,
      start_timestamp: 100,
      end_timestamp: 920,
      language: "en",
      is_final: false,
    },
    "14:00:02",
  );
  const fin = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-1",
      source: "microphone",
      text: "Hello can you explain what Java is?",
      confirmed_text: "Hello can you explain what Java is?",
      provisional_text: "",
      engine: "sherpa_onnx_streaming",
      start_timestamp: 100,
      end_timestamp: 1620,
      language: "en",
      is_final: true,
    },
    "14:00:03",
  );

  let list = mergeTranscriptSegment([], p1);
  assert.equal(list[0].confirmed_text, "");
  assert.equal(list[0].provisional_text, "Hello");
  assert.equal(list[0].engine, "sherpa_onnx_streaming");
  assert.equal(list[0].update_interval_ms, 120);

  list = mergeTranscriptSegment(list, p2);
  assert.equal(list.length, 1);
  assert.equal(list[0].confirmed_text, "Hello");
  assert.equal(list[0].provisional_text, "can you explain");

  list = mergeTranscriptSegment(list, fin);
  assert.equal(list.length, 1);
  assert.equal(list[0].is_final, true);
  assert.equal(list[0].provisional_text, "");
  assert.equal(list[0].text, "Hello can you explain what Java is?");

  // Stale partial after finalization is ignored.
  assert.equal(mergeTranscriptSegment(list, p2), list);
});

test("Hinglish Roman provisional chunk reconciles cleanly into final without duplication", () => {
  const partial = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-7",
      source: "microphone",
      text: "Yaar mujhe explain karo ki Spring Boot",
      start_timestamp: 500,
      end_timestamp: 2400,
      language: "hinglish",
      is_final: false,
    },
    "13:05:00",
  );
  const finalSeg = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-7",
      source: "microphone",
      text: "Yaar mujhe explain karo ki Spring Boot mein dependency injection kaise work karta hai?",
      start_timestamp: 500,
      end_timestamp: 4800,
      language: "hinglish",
      is_final: true,
    },
    "13:05:03",
  );
  const state1 = mergeTranscriptSegment([], partial);
  const state2 = mergeTranscriptSegment(state1, finalSeg);
  assert.equal(state2.length, 1);
  assert.equal(state2[0].language, "hinglish");
  assert.equal(state2[0].is_final, true);
  assert.equal(
    state2[0].text,
    "Yaar mujhe explain karo ki Spring Boot mein dependency injection kaise work karta hai?",
  );

  // Late stale provisional event must never overwrite a finalized Hinglish segment.
  const state3 = mergeTranscriptSegment(state2, partial);
  assert.equal(state3.length, 1);
  assert.equal(state3[0].is_final, true);
  assert.equal(state3[0].text, finalSeg.text);
});

test("Stop -> Start session-scoped IDs append independent entries chronologically without downgrading finals", () => {
  const s1Final = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-s1-1",
      source: "microphone",
      text: "Hello",
      start_timestamp: 0,
      end_timestamp: 1200,
      language: "en",
      is_final: true,
    },
    "14:15:00",
  );
  const s2Partial = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-s2-1",
      source: "microphone",
      text: "Hel",
      start_timestamp: 1200,
      end_timestamp: 1800,
      language: "en",
      is_final: false,
    },
    "14:15:10",
  );
  const s2Final = normalizeTranscriptPayload(
    {
      segment_id: "utt-microphone-s2-1",
      source: "microphone",
      text: "Hello",
      start_timestamp: 1200,
      end_timestamp: 2400,
      language: "en",
      is_final: true,
    },
    "14:15:12",
  );

  let list = mergeTranscriptSegment([], s1Final);
  list = mergeTranscriptSegment(list, s2Partial);
  assert.equal(list.length, 2);
  assert.equal(list[0].id, "utt-microphone-s1-1");
  assert.equal(list[0].is_final, true);
  assert.equal(list[1].id, "utt-microphone-s2-1");
  assert.equal(list[1].is_final, false);
  assert.equal(list[1].text, "Hel");

  list = mergeTranscriptSegment(list, s2Final);
  assert.equal(list.length, 2);
  assert.equal(list[0].text, "Hello");
  assert.equal(list[1].is_final, true);
  assert.equal(list[1].text, "Hello");
  assert.ok(list[1].start_timestamp >= list[0].end_timestamp);

  // Stale partial for session 2 cannot downgrade its finalized entry.
  assert.equal(mergeTranscriptSegment(list, s2Partial), list);
});
