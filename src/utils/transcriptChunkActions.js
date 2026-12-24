/**
 * Pure, framework-free helpers for interactive transcript chunk selection,
 * chronological merging with overlap deduplication, and spoken-input AI prompt
 * assembly. Never mutates original transcript entries or TranscriptStore.
 */

export const SPOKEN_INPUT_INSTRUCTION =
  "Answer or respond to the following spoken input. Interpret it naturally, account for minor speech transcription errors where appropriate, and ask for clarification if its meaning is genuinely unclear. Do not invent missing context.";

function normalizeWord(word) {
  return String(word || "")
    .toLowerCase()
    .replace(/^[^a-z0-9\u0900-\u097f]+|[^a-z0-9\u0900-\u097f]+$/gi, "");
}

/**
 * Checks if the tail of `prevText` overlaps with the head of `nextText`
 * (up to 8 words, case/punctuation-insensitive) and returns `nextText`
 * without the duplicated leading words.
 */
export function stripOverlapWords(prevText, nextText) {
  const prevRaw = String(prevText || "").trim();
  const nextRaw = String(nextText || "").trim();
  if (!prevRaw || !nextRaw) return nextRaw;

  const prevWords = prevRaw.split(/\s+/);
  const nextWords = nextRaw.split(/\s+/);
  const maxCheck = Math.min(8, prevWords.length, nextWords.length);

  for (let len = maxCheck; len >= 1; len--) {
    let matches = true;
    for (let i = 0; i < len; i++) {
      const a = normalizeWord(prevWords[prevWords.length - len + i]);
      const b = normalizeWord(nextWords[i]);
      if (!a || !b || a !== b) {
        matches = false;
        break;
      }
    }
    if (matches) {
      // Single-word overlaps are common natural repeats (e.g. "I ... I") unless >= 2 words
      // or the word is long enough (>= 4 chars) to be an accidental chunk overlap.
      if (len === 1 && normalizeWord(nextWords[0]).length < 4) {
        continue;
      }
      return nextWords.slice(len).join(" ").trim();
    }
  }
  return nextRaw;
}

export function isUsableChunk(entry) {
  return Boolean(entry && entry.id && typeof entry.text === "string" && entry.text.trim().length > 0);
}

export function toggleSelectedId(selectedIds, id) {
  const next = new Set(selectedIds);
  if (!id) return next;
  if (next.has(id)) next.delete(id);
  else next.add(id);
  return next;
}

export function selectAllTranscriptIds(transcripts) {
  const next = new Set();
  for (const entry of transcripts || []) {
    if (isUsableChunk(entry)) next.add(entry.id);
  }
  return next;
}

/**
 * Drops IDs that no longer exist in `transcripts` while keeping existing
 * selections intact and NEVER auto-selecting newly arriving chunks.
 */
export function reconcileSelection(selectedIds, transcripts) {
  if (!selectedIds || selectedIds.size === 0) return selectedIds;
  const available = new Set();
  for (const entry of transcripts || []) {
    if (isUsableChunk(entry)) available.add(entry.id);
  }
  let changed = false;
  const next = new Set();
  for (const id of selectedIds) {
    if (available.has(id)) next.add(id);
    else changed = true;
  }
  return changed ? next : selectedIds;
}

/**
 * Collects selected chunks, sorts them chronologically, removes accidental
 * boundary overlap, and returns a clean combined draft without mutating inputs.
 */
export function mergeSelectedTranscripts(transcripts, selectedIds) {
  if (!Array.isArray(transcripts) || !selectedIds || selectedIds.size === 0) {
    return { text: "", sourceCount: 0, sourceIds: [], sources: [] };
  }

  const chosen = transcripts
    .map((entry, idx) => ({ entry, idx }))
    .filter(({ entry }) => selectedIds.has(entry?.id) && isUsableChunk(entry))
    .sort((a, b) => {
      const startDiff = (a.entry.start_timestamp ?? 0) - (b.entry.start_timestamp ?? 0);
      if (startDiff !== 0) return startDiff;
      const endDiff = (a.entry.end_timestamp ?? 0) - (b.entry.end_timestamp ?? 0);
      if (endDiff !== 0) return endDiff;
      return a.idx - b.idx;
    });

  if (chosen.length === 0) {
    return { text: "", sourceCount: 0, sourceIds: [], sources: [] };
  }

  let combined = "";
  const sourceIds = [];
  const sourceSet = new Set();

  for (const { entry } of chosen) {
    sourceIds.push(entry.id);
    sourceSet.add(entry.source === "system" ? "system" : "microphone");
    const raw = entry.text.trim().replace(/\s+/g, " ");
    if (!combined) {
      combined = raw;
      continue;
    }
    const deduped = stripOverlapWords(combined, raw);
    if (!deduped) continue;
    combined = `${combined} ${deduped}`.replace(/\s+([,.;:!?])/g, "$1");
  }

  return {
    text: combined.trim(),
    sourceCount: chosen.length,
    sourceIds,
    sources: Array.from(sourceSet),
  };
}

export function createMergeDraft(transcripts, selectedIds) {
  const merged = mergeSelectedTranscripts(transcripts, selectedIds);
  return {
    ...merged,
    createdAt: Date.now(),
  };
}

/**
 * Formats user-visible spoken input with the general-purpose assistant
 * instruction. Never includes transcript IDs or internal metadata.
 */
export function buildSpokenAiPrompt(rawText) {
  const trimmed = String(rawText || "").trim();
  if (!trimmed) return null;
  return `${SPOKEN_INPUT_INSTRUCTION}\n\n${trimmed}`;
}
