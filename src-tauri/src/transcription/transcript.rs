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

/// Returns true for characters belonging inside a word token across Latin,
/// Devanagari, and common Indic scripts — preserving alphanumeric code points
/// plus Indic combining/vowel marks (e.g., Devanagari matras `ा`..`ौ`, nukta `़`,
/// anusvara `ं`, chandrabindu `ँ`, visarga `ः`, virama `्`, ZWJ/ZWNJ).
/// Identical to `char::is_alphanumeric` for all ASCII input.
#[inline]
pub(crate) fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || is_indic_combining_mark(c)
}

#[inline]
fn is_indic_combining_mark(c: char) -> bool {
    matches!(
        c as u32,
        // Devanagari combining/vowel signs, anusvara, chandrabindu, visarga, nukta, virama, Vedic signs
        0x0900..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            // Devanagari Extended & Vedic extensions
            | 0xA8E0..=0xA8F1
            | 0x1CD0..=0x1CF9
            // Zero-width non-joiner / joiner (preserves Indic ligature shaping)
            | 0x200C..=0x200D
            // Common Indic scripts (future extensibility)
            | 0x0980..=0x0983
            | 0x09BC
            | 0x09BE..=0x09CD
            | 0x09D7
            | 0x09E2..=0x09E3
            | 0x0A01..=0x0A03
            | 0x0A3C
            | 0x0A3E..=0x0A4D
            | 0x0A51
            | 0x0A70..=0x0A71
            | 0x0A75
            | 0x0A81..=0x0A83
            | 0x0ABC
            | 0x0ABE..=0x0ACD
            | 0x0AE2..=0x0AE3
            | 0x0AFA..=0x0AFF
            | 0x0B01..=0x0B03
            | 0x0B3C
            | 0x0B3E..=0x0B4D
            | 0x0B55..=0x0B57
            | 0x0B62..=0x0B63
            | 0x0B82
            | 0x0BBE..=0x0BCD
            | 0x0BD7
            | 0x0C00..=0x0C04
            | 0x0C3C
            | 0x0C3E..=0x0C4D
            | 0x0C55..=0x0C56
            | 0x0C62..=0x0C63
            | 0x0C81..=0x0C83
            | 0x0CBC
            | 0x0CBE..=0x0CCD
            | 0x0CD5..=0x0CD6
            | 0x0CE2..=0x0CE3
            | 0x0D00..=0x0D03
            | 0x0D3B..=0x0D3C
            | 0x0D3E..=0x0D4D
            | 0x0D57
            | 0x0D62..=0x0D63
    )
}

/// Unicode-safe word normalization used strictly for token comparison (never
/// replaces displayed transcript text). Preserves Devanagari combining marks,
/// Latin letters, digits, and technical symbols (`+`, `#`) such as `C++`/`C#`,
/// while trimming sentence punctuation including Devanagari danda (`।`, `॥`).
/// For existing ASCII English words, behavior is byte-for-byte identical.
pub(crate) fn norm_word(word: &str) -> String {
    word.trim_matches(|c: char| !is_token_char(c) && !matches!(c, '+' | '#'))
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
            confirmed_text: None,
            provisional_text: None,
            engine: None,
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
        self.upsert_segment_detailed(
            id, source, text, start, end, language, is_final, None, None, None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_segment_detailed(
        &self,
        id: &str,
        source: &str,
        text: String,
        start: u64,
        end: u64,
        language: Option<String>,
        is_final: bool,
        confirmed_text: Option<String>,
        provisional_text: Option<String>,
        engine: Option<String>,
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
            confirmed_text,
            provisional_text,
            engine,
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

    /// Returns only the latest finalized segment for `source` without cloning
    /// the entire session transcript history (O(1) steady-state lookup).
    pub fn last_final_segment(
        &self,
        source: &str,
        exclude_id: Option<&str>,
    ) -> Option<TranscriptionSegment> {
        let target_lock = match source {
            "microphone" => &self.mic_segments,
            "system" => &self.system_segments,
            _ => return None,
        };
        let segments = target_lock
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        segments
            .iter()
            .rev()
            .find(|seg| {
                seg.source == source && seg.is_final && exclude_id.is_none_or(|id| seg.id != id)
            })
            .cloned()
    }

    /// Returns the maximum `end_timestamp` across stored segments for `source`,
    /// or `0` if none exist. Used to compute a monotonic session timestamp base
    /// so restarted sessions never reset to `0 ms` relative to prior entries.
    pub fn max_end_timestamp(&self, source: &str) -> u64 {
        let target_lock = match source {
            "microphone" => &self.mic_segments,
            "system" => &self.system_segments,
            _ => return 0,
        };
        let segments = target_lock
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        segments
            .iter()
            .filter(|seg| seg.source == source)
            .map(|seg| seg.end_timestamp)
            .max()
            .unwrap_or(0)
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
