use super::{PcmBufferStats, PcmFrame, SourceCaptureDiagnostics};
use crate::transcription::audio_processor::AudioProcessor;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Default)]
struct CaptureCounters {
    samples_captured: AtomicU64,
    callback_count: AtomicU64,
    dropped_frames: AtomicU64,
    last_rms_bits: AtomicU32,
    max_rms_bits: AtomicU32,
    last_min_bits: AtomicU32,
    last_max_bits: AtomicU32,
    last_peak_bits: AtomicU32,
    peak_ever_bits: AtomicU32,
    last_non_zero: AtomicU64,
    total_non_zero: AtomicU64,
    raw_last_rms_bits: AtomicU32,
    raw_max_rms_bits: AtomicU32,
    raw_last_peak_bits: AtomicU32,
    raw_peak_ever_bits: AtomicU32,
    raw_total_non_zero: AtomicU64,
}

fn update_max_f32(slot: &AtomicU32, candidate: f32) {
    let mut current = slot.load(Ordering::Relaxed);
    while candidate > f32::from_bits(current) {
        match slot.compare_exchange_weak(
            current,
            candidate.to_bits(),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(actual) => current = actual,
        }
    }
}

impl CaptureCounters {
    fn reset(&self) {
        self.samples_captured.store(0, Ordering::Relaxed);
        self.callback_count.store(0, Ordering::Relaxed);
        self.dropped_frames.store(0, Ordering::Relaxed);
        self.last_rms_bits.store(0f32.to_bits(), Ordering::Relaxed);
        self.max_rms_bits.store(0f32.to_bits(), Ordering::Relaxed);
        self.last_min_bits.store(0f32.to_bits(), Ordering::Relaxed);
        self.last_max_bits.store(0f32.to_bits(), Ordering::Relaxed);
        self.last_peak_bits.store(0f32.to_bits(), Ordering::Relaxed);
        self.peak_ever_bits.store(0f32.to_bits(), Ordering::Relaxed);
        self.last_non_zero.store(0, Ordering::Relaxed);
        self.total_non_zero.store(0, Ordering::Relaxed);
        self.raw_last_rms_bits
            .store(0f32.to_bits(), Ordering::Relaxed);
        self.raw_max_rms_bits
            .store(0f32.to_bits(), Ordering::Relaxed);
        self.raw_last_peak_bits
            .store(0f32.to_bits(), Ordering::Relaxed);
        self.raw_peak_ever_bits
            .store(0f32.to_bits(), Ordering::Relaxed);
        self.raw_total_non_zero.store(0, Ordering::Relaxed);
    }

    fn record_raw_and_mono(
        &self,
        raw_len: usize,
        raw_rms: f32,
        raw_peak: f32,
        raw_non_zero: usize,
        mono_stats: &PcmBufferStats,
    ) {
        self.callback_count.fetch_add(1, Ordering::Relaxed);
        self.samples_captured
            .fetch_add(raw_len as u64, Ordering::Relaxed);

        self.raw_last_rms_bits
            .store(raw_rms.to_bits(), Ordering::Relaxed);
        update_max_f32(&self.raw_max_rms_bits, raw_rms);
        self.raw_last_peak_bits
            .store(raw_peak.to_bits(), Ordering::Relaxed);
        update_max_f32(&self.raw_peak_ever_bits, raw_peak);
        self.raw_total_non_zero
            .fetch_add(raw_non_zero as u64, Ordering::Relaxed);

        self.last_rms_bits
            .store(mono_stats.rms.to_bits(), Ordering::Relaxed);
        update_max_f32(&self.max_rms_bits, mono_stats.rms);
        self.last_min_bits
            .store(mono_stats.min.to_bits(), Ordering::Relaxed);
        self.last_max_bits
            .store(mono_stats.max.to_bits(), Ordering::Relaxed);
        self.last_peak_bits
            .store(mono_stats.peak_abs.to_bits(), Ordering::Relaxed);
        update_max_f32(&self.peak_ever_bits, mono_stats.peak_abs);
        self.last_non_zero
            .store(mono_stats.non_zero_count as u64, Ordering::Relaxed);
        self.total_non_zero
            .fetch_add(mono_stats.non_zero_count as u64, Ordering::Relaxed);
    }
}

fn send_mono_frame(
    mono: Vec<f32>,
    sample_rate: u32,
    raw_len: usize,
    raw_rms: f32,
    raw_peak: f32,
    raw_non_zero: usize,
    counters: &CaptureCounters,
    pcm_tx: &Arc<Mutex<Option<mpsc::SyncSender<PcmFrame>>>>,
) {
    let mono_stats = PcmBufferStats::from_f32(&mono, sample_rate, 1);
    counters.record_raw_and_mono(raw_len, raw_rms, raw_peak, raw_non_zero, &mono_stats);

    if let Ok(tx_guard) = pcm_tx.try_lock() {
        if let Some(tx) = tx_guard.as_ref() {
            if tx
                .try_send(PcmFrame {
                    samples: mono,
                    sample_rate,
                    captured_at: Some(Instant::now()),
                })
                .is_err()
            {
                counters.dropped_frames.fetch_add(1, Ordering::Relaxed);
            }
        }
    } else {
        // Never silently lose a frame when try_lock contends with sink attach/detach.
        counters.dropped_frames.fetch_add(1, Ordering::Relaxed);
    }
}

pub struct SystemAudioCapture {
    is_running: Arc<AtomicBool>,
    counters: Arc<CaptureCounters>,
    last_error: Arc<Mutex<Option<String>>>,
    device_name: Option<String>,
    sample_format: Option<String>,
    pub sample_rate: u32,
    pub channels: u16,
    pcm_tx: Arc<Mutex<Option<mpsc::SyncSender<PcmFrame>>>>,
    worker_handle: Option<thread::JoinHandle<()>>,
}

impl Default for SystemAudioCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemAudioCapture {
    pub fn new() -> Self {
        Self {
            is_running: Arc::new(AtomicBool::new(false)),
            counters: Arc::new(CaptureCounters::default()),
            last_error: Arc::new(Mutex::new(None)),
            device_name: None,
            sample_format: None,
            sample_rate: 48000,
            channels: 2,
            pcm_tx: Arc::new(Mutex::new(None)),
            worker_handle: None,
        }
    }

    pub fn set_pcm_sink(&self, sender: mpsc::SyncSender<PcmFrame>) {
        if let Ok(mut guard) = self.pcm_tx.lock() {
            *guard = Some(sender);
        }
    }

    pub fn clear_pcm_sink(&self) {
        if let Ok(mut guard) = self.pcm_tx.lock() {
            *guard = None;
        }
    }

    pub fn start(&mut self, device_name: Option<String>) -> Result<(u32, u16), String> {
        if self.is_running.load(Ordering::SeqCst) {
            return Ok((self.sample_rate, self.channels));
        }

        if let Some(handle) = self.worker_handle.take() {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                self.is_running.store(false, Ordering::SeqCst);
                let _ = handle.join();
            }
        }

        if let Ok(mut err) = self.last_error.lock() {
            *err = None;
        }
        self.counters.reset();

        let running_flag = Arc::clone(&self.is_running);
        let counters = Arc::clone(&self.counters);
        let last_error = Arc::clone(&self.last_error);
        let pcm_tx = Arc::clone(&self.pcm_tx);

        running_flag.store(true, Ordering::SeqCst);
        let (ready_tx, ready_rx) =
            mpsc::sync_channel::<Result<(String, u32, u16, String), String>>(1);

        let handle = thread::Builder::new()
            .name("system-audio-capture".to_string())
            .spawn(move || {
                let fail = |msg: String| {
                    eprintln!("system audio capture error: {}", msg);
                    if let Ok(mut e) = last_error.lock() {
                        *e = Some(msg.clone());
                    }
                    running_flag.store(false, Ordering::SeqCst);
                    let _ = ready_tx.send(Err(msg));
                };

                let host = cpal::default_host();
                let device = match device_name {
                    Some(name) => match host.output_devices() {
                        Ok(mut devs) => {
                            match devs.find(|d| d.name().map_or(false, |n| n == name)) {
                                Some(d) => d,
                                None => {
                                    fail(format!("System output device '{}' not found", name));
                                    return;
                                }
                            }
                        }
                        Err(e) => {
                            fail(format!("Failed to enumerate output devices: {}", e));
                            return;
                        }
                    },
                    None => match host.default_output_device() {
                        Some(d) => d,
                        None => {
                            fail("No default system output device found".to_string());
                            return;
                        }
                    },
                };

                let resolved_name = device
                    .name()
                    .unwrap_or_else(|_| "Unknown Output Device".to_string());

                // On Windows WASAPI, building an input stream on an output device
                // opens loopback capture using the device's output mix format.
                let config = match device.default_output_config() {
                    Ok(c) => c,
                    Err(e) => {
                        fail(format!(
                            "Failed to read default output config for '{}': {}",
                            resolved_name, e
                        ));
                        return;
                    }
                };

                let sample_rate = config.sample_rate().0;
                let channels = config.channels();
                let sample_format = config.sample_format();
                let format_label = format!("{:?}", sample_format);
                let stream_config: cpal::StreamConfig = config.into();

                let err_store = Arc::clone(&last_error);
                let err_running = Arc::clone(&running_flag);
                let err_cb = move |err: cpal::StreamError| {
                    let msg = format!("System audio loopback error: {}", err);
                    eprintln!("{}", msg);
                    if let Ok(mut slot) = err_store.lock() {
                        *slot = Some(msg);
                    }
                    err_running.store(false, Ordering::SeqCst);
                };

                let cb_running = Arc::clone(&running_flag);
                let cb_counters = Arc::clone(&counters);
                let cb_tx = Arc::clone(&pcm_tx);

                let stream_result = match sample_format {
                    cpal::SampleFormat::F32 => device.build_input_stream(
                        &stream_config,
                        move |data: &[f32], _: &cpal::InputCallbackInfo| {
                            if cb_running.load(Ordering::SeqCst) && !data.is_empty() {
                                let mono = AudioProcessor::downmix_f32(data, channels as usize);
                                let raw_stats = if channels <= 1 {
                                    PcmBufferStats::from_f32(&mono, sample_rate, 1)
                                } else {
                                    PcmBufferStats::from_f32(data, sample_rate, channels)
                                };
                                send_mono_frame(
                                    mono,
                                    sample_rate,
                                    data.len(),
                                    raw_stats.rms,
                                    raw_stats.peak_abs,
                                    raw_stats.non_zero_count,
                                    &cb_counters,
                                    &cb_tx,
                                );
                            }
                        },
                        err_cb,
                        None,
                    ),
                    cpal::SampleFormat::I16 => device.build_input_stream(
                        &stream_config,
                        move |data: &[i16], _: &cpal::InputCallbackInfo| {
                            if cb_running.load(Ordering::SeqCst) && !data.is_empty() {
                                let f32_data = AudioProcessor::normalize_i16_to_f32(data);
                                let raw_stats =
                                    PcmBufferStats::from_f32(&f32_data, sample_rate, channels);
                                let mono =
                                    AudioProcessor::downmix_f32(&f32_data, channels as usize);
                                send_mono_frame(
                                    mono,
                                    sample_rate,
                                    data.len(),
                                    raw_stats.rms,
                                    raw_stats.peak_abs,
                                    raw_stats.non_zero_count,
                                    &cb_counters,
                                    &cb_tx,
                                );
                            }
                        },
                        err_cb,
                        None,
                    ),
                    cpal::SampleFormat::U16 => device.build_input_stream(
                        &stream_config,
                        move |data: &[u16], _: &cpal::InputCallbackInfo| {
                            if cb_running.load(Ordering::SeqCst) && !data.is_empty() {
                                let f32_data = AudioProcessor::normalize_u16_to_f32(data);
                                let raw_stats =
                                    PcmBufferStats::from_f32(&f32_data, sample_rate, channels);
                                let mono =
                                    AudioProcessor::downmix_f32(&f32_data, channels as usize);
                                send_mono_frame(
                                    mono,
                                    sample_rate,
                                    data.len(),
                                    raw_stats.rms,
                                    raw_stats.peak_abs,
                                    raw_stats.non_zero_count,
                                    &cb_counters,
                                    &cb_tx,
                                );
                            }
                        },
                        err_cb,
                        None,
                    ),
                    other => {
                        fail(format!(
                            "Unsupported system audio sample format {:?} on '{}'",
                            other, resolved_name
                        ));
                        return;
                    }
                };

                let stream = match stream_result {
                    Ok(s) => s,
                    Err(e) => {
                        fail(format!(
                            "Failed to build loopback stream on '{}': {}",
                            resolved_name, e
                        ));
                        return;
                    }
                };

                if let Err(e) = stream.play() {
                    fail(format!(
                        "Failed to start loopback stream on '{}': {}",
                        resolved_name, e
                    ));
                    return;
                }

                let _ = ready_tx.send(Ok((resolved_name, sample_rate, channels, format_label)));

                while running_flag.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(50));
                }
            });

        let handle = match handle {
            Ok(h) => h,
            Err(e) => {
                self.is_running.store(false, Ordering::SeqCst);
                let msg = format!("Failed to spawn system audio capture thread: {}", e);
                if let Ok(mut slot) = self.last_error.lock() {
                    *slot = Some(msg.clone());
                }
                return Err(msg);
            }
        };

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok((resolved_name, rate, channels, fmt))) => {
                self.device_name = Some(resolved_name);
                self.sample_rate = rate;
                self.channels = channels;
                self.sample_format = Some(fmt);
                self.worker_handle = Some(handle);
                Ok((rate, channels))
            }
            Ok(Err(err)) => {
                self.is_running.store(false, Ordering::SeqCst);
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                self.is_running.store(false, Ordering::SeqCst);
                let msg = "Timed out waiting for system audio loopback initialization".to_string();
                if let Ok(mut slot) = self.last_error.lock() {
                    *slot = Some(msg.clone());
                }
                self.worker_handle = Some(handle);
                Err(msg)
            }
        }
    }

    pub fn stop(&mut self) {
        self.is_running.store(false, Ordering::SeqCst);
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
    }

    pub fn is_active(&self) -> bool {
        self.is_running.load(Ordering::SeqCst)
    }

    pub fn device_name(&self) -> Option<String> {
        self.device_name.clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }

    pub fn get_samples_count(&self) -> u64 {
        self.counters.samples_captured.load(Ordering::Relaxed)
    }

    pub fn diagnostics(&self) -> SourceCaptureDiagnostics {
        let c = &self.counters;
        SourceCaptureDiagnostics {
            active: self.is_active(),
            device_name: self.device_name.clone(),
            sample_rate: self.sample_rate,
            channels: self.channels,
            sample_format: self.sample_format.clone(),
            callback_count: c.callback_count.load(Ordering::Relaxed),
            samples_captured: c.samples_captured.load(Ordering::Relaxed),
            last_rms: f32::from_bits(c.last_rms_bits.load(Ordering::Relaxed)),
            max_rms: f32::from_bits(c.max_rms_bits.load(Ordering::Relaxed)),
            last_min: f32::from_bits(c.last_min_bits.load(Ordering::Relaxed)),
            last_max: f32::from_bits(c.last_max_bits.load(Ordering::Relaxed)),
            last_peak: f32::from_bits(c.last_peak_bits.load(Ordering::Relaxed)),
            peak_ever: f32::from_bits(c.peak_ever_bits.load(Ordering::Relaxed)),
            last_non_zero: c.last_non_zero.load(Ordering::Relaxed),
            total_non_zero: c.total_non_zero.load(Ordering::Relaxed),
            raw_last_rms: f32::from_bits(c.raw_last_rms_bits.load(Ordering::Relaxed)),
            raw_max_rms: f32::from_bits(c.raw_max_rms_bits.load(Ordering::Relaxed)),
            raw_last_peak: f32::from_bits(c.raw_last_peak_bits.load(Ordering::Relaxed)),
            raw_peak_ever: f32::from_bits(c.raw_peak_ever_bits.load(Ordering::Relaxed)),
            raw_total_non_zero: c.raw_total_non_zero.load(Ordering::Relaxed),
            dropped_frames: c.dropped_frames.load(Ordering::Relaxed),
            last_error: self.last_error(),
        }
    }
}
