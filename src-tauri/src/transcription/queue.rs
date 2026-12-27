use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueFullPolicy {
    DropNew,
    DropOldest,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueMetricsSnapshot {
    pub current_depth: u64,
    pub max_depth: u64,
    pub enqueued_chunks: u64,
    pub dequeued_chunks: u64,
    pub dropped_chunks: u64,
    #[serde(default)]
    pub coalesced_chunks: u64,
    pub total_inference_duration_ns: u64,
    pub last_wait_time_ms: u64,
}

pub struct QueueMetrics {
    pub current_depth: AtomicU64,
    pub max_depth: AtomicU64,
    pub enqueued_chunks: AtomicU64,
    pub dequeued_chunks: AtomicU64,
    pub total_wait_time_ns: AtomicU64,
    pub last_wait_time_ns: AtomicU64,
    pub total_inference_duration_ns: AtomicU64,
    pub total_latency_ns: AtomicU64,
    pub dropped_chunks: AtomicU64,
    pub coalesced_chunks: AtomicU64,
    pub dropped_by_source: Mutex<HashMap<String, u64>>,
}

impl Default for QueueMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl QueueMetrics {
    pub fn new() -> Self {
        Self {
            current_depth: AtomicU64::new(0),
            max_depth: AtomicU64::new(0),
            enqueued_chunks: AtomicU64::new(0),
            dequeued_chunks: AtomicU64::new(0),
            total_wait_time_ns: AtomicU64::new(0),
            last_wait_time_ns: AtomicU64::new(0),
            total_inference_duration_ns: AtomicU64::new(0),
            total_latency_ns: AtomicU64::new(0),
            dropped_chunks: AtomicU64::new(0),
            coalesced_chunks: AtomicU64::new(0),
            dropped_by_source: Mutex::new(HashMap::new()),
        }
    }

    pub fn record_wait_time(&self, ns: u64) {
        self.total_wait_time_ns.fetch_add(ns, Ordering::Relaxed);
        self.last_wait_time_ns.store(ns, Ordering::Relaxed);
    }

    pub fn record_inference_duration(&self, ns: u64) {
        self.total_inference_duration_ns
            .fetch_add(ns, Ordering::Relaxed);
    }

    pub fn record_latency(&self, ns: u64) {
        self.total_latency_ns.fetch_add(ns, Ordering::Relaxed);
    }

    pub fn record_dropped(&self, source: &str, count: u64) {
        if let Ok(mut dropped) = self.dropped_by_source.lock() {
            *dropped.entry(source.to_string()).or_insert(0) += count;
        }
        self.dropped_chunks.fetch_add(count, Ordering::Relaxed);
    }

    pub fn record_coalesced(&self, count: u64) {
        self.coalesced_chunks.fetch_add(count, Ordering::Relaxed);
    }

    pub fn reset(&self) {
        self.current_depth.store(0, Ordering::Relaxed);
        self.max_depth.store(0, Ordering::Relaxed);
        self.enqueued_chunks.store(0, Ordering::Relaxed);
        self.dequeued_chunks.store(0, Ordering::Relaxed);
        self.total_wait_time_ns.store(0, Ordering::Relaxed);
        self.last_wait_time_ns.store(0, Ordering::Relaxed);
        self.total_inference_duration_ns.store(0, Ordering::Relaxed);
        self.total_latency_ns.store(0, Ordering::Relaxed);
        self.dropped_chunks.store(0, Ordering::Relaxed);
        self.coalesced_chunks.store(0, Ordering::Relaxed);
        if let Ok(mut dropped) = self.dropped_by_source.lock() {
            dropped.clear();
        }
    }

    pub fn snapshot(&self) -> QueueMetricsSnapshot {
        QueueMetricsSnapshot {
            current_depth: self.current_depth.load(Ordering::Relaxed),
            max_depth: self.max_depth.load(Ordering::Relaxed),
            enqueued_chunks: self.enqueued_chunks.load(Ordering::Relaxed),
            dequeued_chunks: self.dequeued_chunks.load(Ordering::Relaxed),
            dropped_chunks: self.dropped_chunks.load(Ordering::Relaxed),
            coalesced_chunks: self.coalesced_chunks.load(Ordering::Relaxed),
            total_inference_duration_ns: self.total_inference_duration_ns.load(Ordering::Relaxed),
            last_wait_time_ms: self.last_wait_time_ns.load(Ordering::Relaxed) / 1_000_000,
        }
    }

    pub fn current_depth(&self) -> u64 {
        self.current_depth.load(Ordering::Relaxed)
    }

    pub fn max_depth(&self) -> u64 {
        self.max_depth.load(Ordering::Relaxed)
    }

    pub fn avg_wait_time_ns(&self) -> u64 {
        let count = self.dequeued_chunks.load(Ordering::Relaxed);
        if count == 0 {
            return 0;
        }
        self.total_wait_time_ns.load(Ordering::Relaxed) / count
    }
}

#[derive(Debug, Clone)]
pub struct QueuedChunk {
    pub source: String,
    pub pcm: Vec<f32>,
    pub start_time: u64,
    pub sample_rate: u32,
    pub utterance_id: u64,
    pub is_final: bool,
    pub timestamp: Instant,
    /// Optional monotonic capture timestamp correlated from audio callback -> UI emit.
    pub captured_at: Option<Instant>,
}

struct SharedQueueState {
    buffer: Mutex<VecDeque<QueuedChunk>>,
    not_empty: Condvar,
    closed: AtomicBool,
    capacity: usize,
    policy: QueueFullPolicy,
    metrics: Arc<QueueMetrics>,
}

/// Cloned producer handle that always sends into the same underlying queue.
#[derive(Clone)]
pub struct InferenceProducer {
    shared: Arc<SharedQueueState>,
}

impl InferenceProducer {
    /// Non-blocking enqueue honoring `QueueFullPolicy`.
    /// Returns `true` if the chunk was accepted into the queue, `false` if dropped or closed.
    pub fn try_send(
        &self,
        source: String,
        pcm: Vec<f32>,
        start_time: u64,
        sample_rate: u32,
    ) -> bool {
        self.try_send_utterance(source, pcm, start_time, sample_rate, 0, true)
    }

    /// Utterance-aware non-blocking enqueue:
    /// - Provisional chunks supersede older un-started provisional chunks for the
    ///   same `(source, utterance_id)` so slow CPUs never accumulate stale hypotheses.
    /// - Finalized chunks remove any superseded provisional chunk for the same
    ///   `(source, utterance_id)` so Whisper skips obsolete work and prioritizes finals.
    /// - Under `DropOldest` backlog, evicts an older provisional chunk before a final.
    pub fn try_send_utterance(
        &self,
        source: String,
        pcm: Vec<f32>,
        start_time: u64,
        sample_rate: u32,
        utterance_id: u64,
        is_final: bool,
    ) -> bool {
        self.try_send_utterance_timed(
            source,
            pcm,
            start_time,
            sample_rate,
            utterance_id,
            is_final,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_send_utterance_timed(
        &self,
        source: String,
        pcm: Vec<f32>,
        start_time: u64,
        sample_rate: u32,
        utterance_id: u64,
        is_final: bool,
        captured_at: Option<Instant>,
    ) -> bool {
        if self.shared.closed.load(Ordering::SeqCst) {
            return false;
        }

        let queued = QueuedChunk {
            source: source.clone(),
            pcm,
            start_time,
            sample_rate,
            utterance_id,
            is_final,
            timestamp: Instant::now(),
            captured_at,
        };

        let mut buf = match self.shared.buffer.lock() {
            Ok(guard) => guard,
            Err(_) => {
                self.shared.metrics.record_dropped(&source, 1);
                return false;
            }
        };

        if utterance_id > 0 {
            if let Some(pos) = buf.iter().position(|existing| {
                !existing.is_final
                    && existing.source == source
                    && existing.utterance_id == utterance_id
            }) {
                self.shared.metrics.record_coalesced(1);
                if !is_final {
                    buf[pos] = queued;
                    drop(buf);
                    self.shared.not_empty.notify_one();
                    return true;
                } else {
                    buf.remove(pos);
                }
            }
        }

        if buf.len() >= self.shared.capacity {
            match self.shared.policy {
                QueueFullPolicy::DropNew => {
                    self.shared.metrics.record_dropped(&source, 1);
                    return false;
                }
                QueueFullPolicy::DropOldest => {
                    let evict_idx = buf.iter().position(|c| !c.is_final).unwrap_or(0);
                    if let Some(evicted) = buf.remove(evict_idx) {
                        self.shared.metrics.record_dropped(&evicted.source, 1);
                    }
                }
            }
        }

        buf.push_back(queued);
        let new_depth = buf.len() as u64;
        self.shared
            .metrics
            .current_depth
            .store(new_depth, Ordering::Relaxed);
        let mut prev_max = self.shared.metrics.max_depth.load(Ordering::Relaxed);
        while new_depth > prev_max {
            match self.shared.metrics.max_depth.compare_exchange_weak(
                prev_max,
                new_depth,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => prev_max = actual,
            }
        }
        self.shared
            .metrics
            .enqueued_chunks
            .fetch_add(1, Ordering::Relaxed);
        drop(buf);

        self.shared.not_empty.notify_one();
        true
    }
}

/// Single consumer handle owned by the Whisper worker thread.
pub struct InferenceConsumer {
    shared: Arc<SharedQueueState>,
}

impl InferenceConsumer {
    pub fn try_recv(&mut self) -> Option<QueuedChunk> {
        let mut buf = self.shared.buffer.lock().ok()?;
        let chunk = buf.pop_front()?;
        let new_depth = buf.len() as u64;
        drop(buf);

        self.record_dequeue(&chunk, new_depth);
        Some(chunk)
    }

    pub fn recv_timeout(&mut self, timeout: Duration) -> Option<QueuedChunk> {
        let mut buf = self.shared.buffer.lock().ok()?;
        if buf.is_empty() && !self.shared.closed.load(Ordering::SeqCst) {
            let (guard, _) = self.shared.not_empty.wait_timeout(buf, timeout).ok()?;
            buf = guard;
        }
        let chunk = buf.pop_front()?;
        let new_depth = buf.len() as u64;
        drop(buf);

        self.record_dequeue(&chunk, new_depth);
        Some(chunk)
    }

    fn record_dequeue(&self, chunk: &QueuedChunk, new_depth: u64) {
        let wait_ns = chunk.timestamp.elapsed().as_nanos() as u64;
        self.shared
            .metrics
            .current_depth
            .store(new_depth, Ordering::Relaxed);
        self.shared
            .metrics
            .dequeued_chunks
            .fetch_add(1, Ordering::Relaxed);
        self.shared.metrics.record_wait_time(wait_ns);
        self.shared.metrics.record_latency(wait_ns);
    }

    pub fn len(&self) -> usize {
        self.shared.buffer.lock().map(|b| b.len()).unwrap_or(0)
    }
}

/// Shared bounded inference queue. Cloning always shares the same underlying
/// buffer and metrics via `Arc` — it never creates a disconnected channel.
#[derive(Clone)]
pub struct BoundedInferenceQueue {
    shared: Arc<SharedQueueState>,
}

impl BoundedInferenceQueue {
    pub fn new(
        capacity: usize,
        metrics: Arc<QueueMetrics>,
        policy: QueueFullPolicy,
    ) -> Result<Self, String> {
        if capacity == 0 {
            return Err("Inference queue capacity must be greater than 0".to_string());
        }
        Ok(Self {
            shared: Arc::new(SharedQueueState {
                buffer: Mutex::new(VecDeque::with_capacity(capacity)),
                not_empty: Condvar::new(),
                closed: AtomicBool::new(false),
                capacity,
                policy,
                metrics,
            }),
        })
    }

    pub fn producer(&self) -> InferenceProducer {
        InferenceProducer {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn consumer(&self) -> InferenceConsumer {
        InferenceConsumer {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn try_send(
        &self,
        source: String,
        pcm: Vec<f32>,
        start_time: u64,
        sample_rate: u32,
    ) -> bool {
        self.producer()
            .try_send(source, pcm, start_time, sample_rate)
    }

    pub fn try_recv(&self) -> Option<QueuedChunk> {
        let mut consumer = self.consumer();
        consumer.try_recv()
    }

    pub fn close(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        self.shared.not_empty.notify_all();
    }

    pub fn len(&self) -> usize {
        self.shared.buffer.lock().map(|b| b.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn drain_remaining(&self) -> usize {
        let mut count = 0;
        while self.try_recv().is_some() {
            count += 1;
        }
        count
    }

    pub fn metrics(&self) -> &Arc<QueueMetrics> {
        &self.shared.metrics
    }
}
