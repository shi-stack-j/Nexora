// Transcript storage and reconciliation utilities.
// Maintains separate microphone and system transcript segments, timestamps,
// and deduplicates overlapping results.

use crate::transcription::TranscriptionSegment;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Conservative silence threshold above which Whisper output is almost always
/// a hallucinated marker rather than real speech.
pub const HIGH_NO_SPEECH_REJECT_THOLD: f32 = 0.85;

/// Filters Whisper non-speech artifacts (`[BLANK_AUDIO]`, `[MUSIC]`, etc.),
/// punctuation-only noise, and very high `no_speech_prob` segments while
/// preserving legitimate short utterances in Hindi, Hinglish, and English.
pub fn is_hallucination_artifact(text: &str, no_speech_prob: f32) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if no_speech_prob >= HIGH_NO_SPEECH_REJECT_THOLD {
        return true;
    }
    let lower = trimmed.to_lowercase();
    if matches!(
        lower.as_str(),
        "[blank_audio]"
            | "[music]"
            | "(music)"
            | "[applause]"
            | "(applause)"
            | "[laughter]"
            | "(laughter)"
            | "[silence]"
            | "(silence)"
            | "[noise]"
            | "(noise)"
            | "[inaudible]"
            | "(inaudible)"
            | "♪"
            | "♪♪"
    ) {
        return true;
    }
    // Reject pure bracketed sound markers like "[Music playing]" or "(silence)".
    if ((trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('(') && trimmed.ends_with(')')))
        && trimmed.chars().count() <= 32
    {
        return true;
    }
    // Reject punctuation/symbol-only hallucinations (e.g. "...", "♪ ♪").
    !trimmed.chars().any(|c| c.is_alphanumeric())
}

fn norm_word(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// Collapses degenerate 3+ consecutive identical word/phrase repetition loops
/// produced by Whisper decoding (e.g., "thank you thank you thank you" ->
/// "thank you"), while preserving natural 2x emphasis like "haan haan".
pub fn collapse_repetition_loop(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 3 {
        return text.trim().to_string();
    }

    let mut out: Vec<&str> = Vec::with_capacity(words.len());
    let mut i = 0;

    while i < words.len() {
        let mut collapsed = false;
        // Check phrase lengths 1..=4 for 3+ consecutive identical repetitions.
        for pat_len in 1..=4 {
            if i + pat_len * 3 > words.len() {
                continue;
            }
            let pat: Vec<String> = words[i..i + pat_len].iter().map(|w| norm_word(w)).collect();
            if pat.iter().any(|p| p.is_empty()) {
                continue;
            }

            let mut reps = 1usize;
            while i + (reps + 1) * pat_len <= words.len() {
                let next_matches =
                    (0..pat_len).all(|k| norm_word(words[i + reps * pat_len + k]) == pat[k]);
                if next_matches {
                    reps += 1;
                } else {
                    break;
                }
            }

            if reps >= 3 {
                out.extend_from_slice(&words[i..i + pat_len]);
                i += reps * pat_len;
                collapsed = true;
                break;
            }
        }
        if !collapsed {
            out.push(words[i]);
            i += 1;
        }
    }

    out.join(" ")
}

/// Removes up to 6 overlapping leading words from `next_text` that already
/// appeared as the trailing suffix of `prev_text` across a chunk boundary.
pub fn strip_overlap_prefix(prev_text: &str, next_text: &str) -> String {
    let prev_words: Vec<String> = prev_text
        .split_whitespace()
        .map(norm_word)
        .filter(|w| !w.is_empty())
        .collect();
    let next_raw: Vec<&str> = next_text.split_whitespace().collect();
    let next_norm: Vec<String> = next_raw.iter().map(|w| norm_word(w)).collect();

    if prev_words.is_empty() || next_raw.is_empty() {
        return next_text.trim().to_string();
    }

    let max_k = prev_words.len().min(next_norm.len()).min(6);
    for k in (1..=max_k).rev() {
        let prev_tail = &prev_words[prev_words.len() - k..];
        let next_head = &next_norm[..k];
        if prev_tail == next_head && next_head.iter().all(|w| !w.is_empty()) {
            return next_raw[k..].join(" ");
        }
    }

    next_text.trim().to_string()
}

pub struct TranscriptStore {
    mic_segments: Arc<RwLock<Vec<TranscriptionSegment>>>,
    system_segments: Arc<RwLock<Vec<TranscriptionSegment>>>,
    next_id: AtomicU64,
}

impl TranscriptStore {
    pub fn new() -> Self {
        Self {
            mic_segments: Arc::new(RwLock::new(Vec::new())),
            system_segments: Arc::new(RwLock::new(Vec::new())),
            next_id: AtomicU64::new(0),
        }
    }

    pub fn add_segment(
        &self,
        source: &str,
        text: String,
        start: u64,
        end: u64,
        language: Option<String>,
        is_final: bool,
    ) -> String {
        let id_num = self.next_id.fetch_add(1, Ordering::SeqCst);
        let id = format!("seg-{}", id_num);
        let seg = TranscriptionSegment {
            id: id.clone(),
            source: source.to_string(),
            text,
            start_timestamp: start,
            end_timestamp: end,
            language,
            is_final,
        };

        let target_lock = match source {
            "microphone" => Some(self.mic_segments.clone()),
            "system" => Some(self.system_segments.clone()),
            _ => None,
        };

        if let Some(lock) = target_lock {
            let mut segments = lock
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            segments.push(seg);
        }

        id
    }

    /// Inserts or replaces a segment in place by stable `id` (used so provisional
    /// utterance updates replace previous provisional hypotheses and are cleanly
    /// promoted to finalized segments without fragmenting transcript history).
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_segment(
        &self,
        id: &str,
        source: &str,
        text: String,
        start: u64,
        end: u64,
        language: Option<String>,
        is_final: bool,
    ) {
        let target_lock = match source {
            "microphone" => Some(self.mic_segments.clone()),
            "system" => Some(self.system_segments.clone()),
            _ => None,
        };

        let Some(lock) = target_lock else {
            return;
        };

        let seg = TranscriptionSegment {
            id: id.to_string(),
            source: source.to_string(),
            text,
            start_timestamp: start,
            end_timestamp: end,
            language,
            is_final,
        };

        let mut segments = lock
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = segments.iter_mut().find(|s| s.id == id) {
            // Never downgrade an already finalized utterance back to provisional.
            if existing.is_final && !is_final {
                return;
            }
            *existing = seg;
        } else {
            segments.push(seg);
        }
    }

    pub fn get_segments(&self, source: &str) -> Vec<TranscriptionSegment> {
        let target_lock = match source {
            "microphone" => Some(self.mic_segments.clone()),
            "system" => Some(self.system_segments.clone()),
            _ => None,
        };

        if let Some(lock) = target_lock {
            let segments = lock.read().unwrap_or_else(|poisoned| poisoned.into_inner());
            segments.clone()
        } else {
            Vec::new()
        }
    }

    pub fn clear(&self) {
        self.mic_segments
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.system_segments
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.next_id.store(0, Ordering::SeqCst);
    }

    // Reconcile overlapping segments: keep the latest final segment per time range
    // and sort by start timestamp. Handles partial-to-final updates seamlessly.
    pub fn reconcile_overlaps(&self, source: &str) {
        let target_lock = match source {
            "microphone" => Some(self.mic_segments.clone()),
            "system" => Some(self.system_segments.clone()),
            _ => None,
        };

        if let Some(lock) = target_lock {
            let mut segments = lock
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Self::dedupe(&mut segments);
        }
    }

    fn dedupe(segments: &mut Vec<TranscriptionSegment>) {
        if segments.is_empty() {
            return;
        }

        // Sort by start timestamp ascending, then by is_final descending (finals preferred)
        segments.sort_by(|a, b| {
            a.start_timestamp
                .cmp(&b.start_timestamp)
                .then_with(|| b.is_final.cmp(&a.is_final))
        });

        let mut result: Vec<TranscriptionSegment> = Vec::new();

        for seg in segments.drain(..) {
            if let Some(last) = result.last_mut() {
                // Check if segment overlaps with the previous one
                let overlap = seg.start_timestamp < last.end_timestamp;

                if overlap {
                    if last.is_final && seg.is_final {
                        // If exact text duplicate, skip
                        if last.text.trim() == seg.text.trim() {
                            last.end_timestamp = last.end_timestamp.max(seg.end_timestamp);
                            continue;
                        }

                        // If new segment extends last, append text if distinct
                        if seg.end_timestamp > last.end_timestamp {
                            if !last.text.contains(&seg.text) {
                                last.text = format!("{} {}", last.text.trim(), seg.text.trim());
                            }
                            last.end_timestamp = seg.end_timestamp;
                        }
                        continue;
                    } else if last.is_final && !seg.is_final {
                        // Ignore partial if final already exists for overlapping range
                        continue;
                    } else if !last.is_final && seg.is_final {
                        // Partial segment replaced by final segment
                        *last = seg;
                        continue;
                    } else if !last.is_final && !seg.is_final {
                        // Update partial segment with latest partial text
                        last.text = seg.text;
                        last.end_timestamp = seg.end_timestamp;
                        continue;
                    }
                }
            }
            result.push(seg);
        }

        *segments = result;
    }

    pub fn count(&self) -> usize {
        let mic = self
            .mic_segments
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len();
        let sys = self
            .system_segments
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len();
        mic + sys
    }
}

impl Clone for TranscriptStore {
    fn clone(&self) -> Self {
        Self {
            mic_segments: Arc::clone(&self.mic_segments),
            system_segments: Arc::clone(&self.system_segments),
            next_id: AtomicU64::new(self.next_id.load(Ordering::Relaxed)),
        }
    }
}

impl Default for TranscriptStore {
    fn default() -> Self {
        Self::new()
    }
}
