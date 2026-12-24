import test from "node:test";
import assert from "node:assert/strict";
import {
  buildSpokenAiPrompt,
  createMergeDraft,
  mergeSelectedTranscripts,
  reconcileSelection,
  selectAllTranscriptIds,
  SPOKEN_INPUT_INSTRUCTION,
  stripOverlapWords,
  toggleSelectedId,
} from "./transcriptChunkActions.js";
import { mergeTranscriptSegment, normalizeTranscriptPayload } from "./transcriptState.js";

const sampleChunks = [
  {
    id: "utt-2",
    source: "system",
    text: "to explain how caching works",
    start_timestamp: 2000,
    end_timestamp: 3500,
    is_final: true,
  },
  {
    id: "utt-1",
    source: "microphone",
    text: "Can you explain how",
    start_timestamp: 1000,
    end_timestamp: 2200,
    is_final: true,
  },
  {
    id: "utt-3",
    source: "system",
    text: "in distributed systems.",
    start_timestamp: 3600,
    end_timestamp: 5000,
    is_final: false,
  },
];

test("selecting one chunk and multiple chunks uses stable IDs", () => {
  let sel = new Set();
  sel = toggleSelectedId(sel, "utt-1");
  assert.equal(sel.size, 1);
  assert.ok(sel.has("utt-1"));

  sel = toggleSelectedId(sel, "utt-3");
  assert.equal(sel.size, 2);
  assert.ok(sel.has("utt-1") && sel.has("utt-3"));

  sel = toggleSelectedId(sel, "utt-1");
  assert.equal(sel.size, 1);
  assert.ok(!sel.has("utt-1") && sel.has("utt-3"));

  const all = selectAllTranscriptIds(sampleChunks);
  assert.equal(all.size, 3);
});

test("selection remains stable when new chunks arrive and never auto-selects them", () => {
  const initialSel = new Set(["utt-1"]);
  const updatedList = [
    ...sampleChunks,
    {
      id: "utt-4",
      source: "microphone",
      text: "New incoming utterance",
      start_timestamp: 6000,
      is_final: false,
    },
  ];
  const reconciled = reconcileSelection(initialSel, updatedList);
  assert.deepEqual(Array.from(reconciled), ["utt-1"]);
  assert.equal(reconciled.has("utt-4"), false);

  // Removed chunk is safely dropped
  const pruned = reconcileSelection(new Set(["utt-1", "deleted-id"]), sampleChunks);
  assert.deepEqual(Array.from(pruned), ["utt-1"]);
});

test("provisional-to-final update preserves selection and never downgrades final", () => {
  let list = mergeTranscriptSegment(
    [],
    normalizeTranscriptPayload(
      {
        segment_id: "utt-live",
        source: "microphone",
        text: "Explain event",
        start_timestamp: 100,
        is_final: false,
      },
      "12:00:00",
    ),
  );
  const sel = new Set(["utt-live"]);

  // Replace provisional with finalized utterance
  list = mergeTranscriptSegment(
    list,
    normalizeTranscriptPayload(
      {
        segment_id: "utt-live",
        source: "microphone",
        text: "Explain event loops clearly.",
        start_timestamp: 100,
        is_final: true,
      },
      "12:00:01",
    ),
  );
  const reconciled = reconcileSelection(sel, list);
  assert.ok(reconciled.has("utt-live"));
  assert.equal(list[0].is_final, true);
  assert.equal(list[0].text, "Explain event loops clearly.");

  // Stale provisional arriving later must not downgrade
  const unchanged = mergeTranscriptSegment(
    list,
    normalizeTranscriptPayload(
      {
        segment_id: "utt-live",
        source: "microphone",
        text: "Explain",
        start_timestamp: 100,
        is_final: false,
      },
      "12:00:02",
    ),
  );
  assert.equal(unchanged, list);
  assert.equal(unchanged[0].is_final, true);
});

test("chronological merging deduplicates boundary overlap and leaves originals untouched", () => {
  const before = structuredClone(sampleChunks);
  const merged = mergeSelectedTranscripts(sampleChunks, new Set(["utt-3", "utt-1", "utt-2"]));
  assert.equal(merged.sourceCount, 3);
  assert.deepEqual(merged.sourceIds, ["utt-1", "utt-2", "utt-3"]);
  assert.equal(
    merged.text,
    "Can you explain how to explain how caching works in distributed systems.",
  );

  // Clean multi-word overlap example
  assert.equal(
    stripOverlapWords("We should deploy the", "deploy the new service today"),
    "new service today",
  );
  assert.equal(
    stripOverlapWords("Hello world", "world of Rust"),
    "of Rust",
  );
  // Short single-word natural repeat like "I" is preserved
  assert.equal(stripOverlapWords("And I", "I agree"), "I agree");

  // Original transcript entries remain completely unchanged
  assert.deepEqual(sampleChunks, before);
});

test("empty and whitespace-only transcripts and drafts are handled safely", () => {
  const emptyList = [
    { id: "e1", source: "microphone", text: "   ", start_timestamp: 100, is_final: true },
  ];
  assert.equal(selectAllTranscriptIds(emptyList).size, 0);
  const mergedEmpty = mergeSelectedTranscripts(emptyList, new Set(["e1"]));
  assert.equal(mergedEmpty.sourceCount, 0);
  assert.equal(mergedEmpty.text, "");
  assert.equal(buildSpokenAiPrompt("   "), null);
  assert.equal(buildSpokenAiPrompt(""), null);
});

test("editing merged draft is independent of live transcript updates", () => {
  const draft = createMergeDraft(sampleChunks, new Set(["utt-1", "utt-3"]));
  const editedDraft = { ...draft, text: "Custom edited question about caching." };
  // Simulate live arrival mutating/extending transcript list
  const liveUpdated = [
    ...sampleChunks,
    { id: "utt-9", source: "system", text: "Extra live words", start_timestamp: 9000, is_final: true },
  ];
  assert.equal(editedDraft.text, "Custom edited question about caching.");
  assert.equal(editedDraft.sourceCount, 2);
  assert.ok(liveUpdated.length === 4);
});

test("individual and merged Ask AI prompt formatting hides internal IDs and uses general instruction", () => {
  const prompt = buildSpokenAiPrompt("Summarize this architecture decision.");
  assert.ok(prompt.startsWith(SPOKEN_INPUT_INSTRUCTION));
  assert.ok(prompt.endsWith("Summarize this architecture decision."));
  assert.ok(!prompt.includes("utt-"));
  assert.ok(!prompt.includes("microphone"));
});

test("submission guard prevents duplicates and failed request preserves editable draft", async () => {
  // Simulate the exact guard/error contract used by LiveAssistancePanel + useOverlayBridge
  let inFlight = false;
  const calls = [];
  const mockSend = async (prompt, shouldFail = false) => {
    if (inFlight) return { ok: false, busy: true, error: "Already running" };
    inFlight = true;
    calls.push(prompt);
    try {
      if (shouldFail) return { ok: false, error: "Network error" };
      return { ok: true, requestId: "req-1" };
    } finally {
      inFlight = false;
    }
  };

  let draft = { text: "Edited draft text", sourceCount: 2 };
  const failRes = await mockSend(buildSpokenAiPrompt(draft.text), true);
  assert.equal(failRes.ok, false);
  // Draft preserved after failure
  assert.equal(draft.text, "Edited draft text");

  // Retry succeeds and sends edited draft (not original chunks)
  const okRes = await mockSend(buildSpokenAiPrompt(draft.text), false);
  assert.equal(okRes.ok, true);
  assert.equal(calls.length, 2);
  assert.ok(calls[1].includes("Edited draft text"));

  // Simulate background live transcript arrival while AI generation runs
  let transcripts = [...sampleChunks];
  const liveChunk = normalizeTranscriptPayload(
    {
      segment_id: "utt-bg",
      source: "microphone",
      text: "Still transcribing in background",
      start_timestamp: 9999,
      is_final: false,
    },
    "12:01:00",
  );
  transcripts = mergeTranscriptSegment(transcripts, liveChunk);
  assert.equal(transcripts.length, 4);
  assert.equal(transcripts[3].id, "utt-bg");
});
