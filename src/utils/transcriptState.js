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
    confirmed_text:
      typeof payload.confirmed_text === "string" ? payload.confirmed_text : undefined,
    provisional_text:
      typeof payload.provisional_text === "string" ? payload.provisional_text : undefined,
    engine: typeof payload.engine === "string" ? payload.engine : undefined,
    update_interval_ms:
      typeof payload.update_interval_ms === "number" ? payload.update_interval_ms : undefined,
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

  // Fast path 1: reverse scan finds active provisional/final updates at the tail in O(1).
  for (let idx = prevList.length - 1; idx >= 0; idx -= 1) {
    if (prevList[idx].id === entry.id) {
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
  }

  // Fast path 2: chronological append avoids sorting the full history on every live update.
  if (prevList.length === 0) {
    return [entry];
  }
  const entryTs = entry.start_timestamp ?? 0;
  const lastTs = prevList[prevList.length - 1].start_timestamp ?? 0;
  if (entryTs >= lastTs) {
    return [...prevList, entry];
  }

  // Out-of-order insert (e.g., backfill or dual-source clock skew): restore chronological order.
  return [...prevList, entry].sort(
    (a, b) => (a.start_timestamp ?? 0) - (b.start_timestamp ?? 0),
  );
}

/**
 * Separates confirmed (finalized) segments from live provisional segments without
 * mutating or duplicating entries. Useful for rendering low-churn transcript views.
 */
export function splitConfirmedAndProvisional(list) {
  if (!Array.isArray(list) || list.length === 0) {
    return { confirmed: [], provisional: [] };
  }
  const confirmed = [];
  const provisional = [];
  for (const item of list) {
    if (item?.is_final) {
      confirmed.push(item);
    } else if (item) {
      provisional.push(item);
    }
  }
  return { confirmed, provisional };
}

export function mergeTranscriptBatch(prevList, entries) {
  if (!Array.isArray(entries) || entries.length === 0) return prevList;
  let next = prevList;
  for (const entry of entries) {
    next = mergeTranscriptSegment(next, entry);
  }
  return next;
}
