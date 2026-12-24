/**
 * Pure transcript state normalization and merge helpers shared between
 * AppContext (main dashboard) and useOverlayBridge (Live Assistance & Widget).
 * Guarantees:
 * - Chat messages never mix with TranscriptStore segments.
 * - Provisional updates replace previous provisional entries in place.
 * - Finalized utterances are never downgraded back to provisional.
 * - Backfill via get_transcript_command never wipes newer live events.
 */
export function normalizeTranscriptPayload(payload, timestampLabel = "") {
  if (!payload) return null;
  const id = payload.segment_id || payload.id;
  const text = typeof payload.text === "string" ? payload.text : "";
  if (!id || !text.trim()) return null;

  return {
    id,
    source: payload.source === "system" ? "system" : "microphone",
    text,
    start_timestamp:
      typeof payload.start_timestamp === "number" ? payload.start_timestamp : 0,
    end_timestamp:
      typeof payload.end_timestamp === "number" ? payload.end_timestamp : 0,
    timestamp: timestampLabel || payload.timestamp || "",
    language: payload.language || "auto",
    is_final: Boolean(payload.is_final),
  };
}

export function mergeTranscriptSegment(prevList, entry) {
  if (!entry || !entry.id) return prevList;
  const idx = prevList.findIndex((item) => item.id === entry.id);
  if (idx >= 0) {
    // Never downgrade a finalized utterance back to provisional.
    if (prevList[idx].is_final && !entry.is_final) return prevList;
    const copy = [...prevList];
    copy[idx] = {
      ...prevList[idx],
      ...entry,
      timestamp: entry.timestamp || prevList[idx].timestamp,
    };
    return copy;
  }
  return [...prevList, entry].sort(
    (a, b) => (a.start_timestamp ?? 0) - (b.start_timestamp ?? 0),
  );
}

export function mergeTranscriptBatch(prevList, entries) {
  if (!Array.isArray(entries) || entries.length === 0) return prevList;
  let next = prevList;
  for (const entry of entries) {
    next = mergeTranscriptSegment(next, entry);
  }
  return next;
}
