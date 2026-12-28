#[cfg(test)]
mod tests {
    use crate::transcription::{
        AudioProcessor, TranscriptStore, VadConfig, VadDetector, VadScheduler,
    };

    #[test]
    fn test_normalize_i16_to_f32() {
        let input = vec![0i16, 32767, -32768];
        let output = AudioProcessor::normalize_i16_to_f32(&input);
        assert!((output[0] - 0.0).abs() < 0.001);
        assert!((output[1] - 0.99997).abs() < 0.001);
        assert!((output[2] - (-1.0)).abs() < 0.001);
    }

    #[test]
    fn test_downmix_to_mono_stereo() {
        let stereo = vec![0.5f32, 0.5, 1.0, 1.0];
        let mono = AudioProcessor::downmix_to_mono(&stereo, 2);
        assert_eq!(mono.len(), 2);
        assert!((mono[0] - 0.5).abs() < 0.001);
        assert!((mono[1] - 1.0).abs() < 0.001);
    }

    #[test]
    fn test_downmix_to_mono_passthrough() {
        let mono_input = vec![0.1f32, 0.2];
        let mono = AudioProcessor::downmix_to_mono(&mono_input, 1);
        assert_eq!(mono, mono_input);
    }

    #[test]
    fn test_resample_passthrough() {
        let samples = vec![0.1f32, 0.2, 0.3];
        let out = AudioProcessor::resample_to_16khz(&samples, 16000);
        assert_eq!(out, samples);
    }

    #[test]
    fn test_transcript_store_add_and_get() {
        let store = TranscriptStore::new();
        store.add_segment(
            "microphone",
            "Hello world".to_string(),
            0,
            1000,
            Some("en".to_string()),
            true,
        );
        let segs = store.get_segments("microphone");
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "Hello world");
    }

    #[test]
    fn test_transcript_store_system_separate() {
        let store = TranscriptStore::new();
        store.add_segment("microphone", "Mic text".to_string(), 0, 1000, None, true);
        store.add_segment("system", "System text".to_string(), 0, 1000, None, true);
        assert_eq!(store.get_segments("microphone").len(), 1);
        assert_eq!(store.get_segments("system").len(), 1);
        assert_eq!(store.count(), 2);
    }

    #[test]
    fn test_transcript_store_clear() {
        let store = TranscriptStore::new();
        store.add_segment("microphone", "text".to_string(), 0, 1000, None, true);
        assert_eq!(store.count(), 1);
        store.clear();
        assert_eq!(store.count(), 0);
    }

    #[test]
    fn test_transcript_store_reconcile() {
        let store = TranscriptStore::new();
        // Add overlapping partials and finals
        store.add_segment("microphone", "Hello".to_string(), 0, 500, None, false);
        store.add_segment("microphone", "Hello world".to_string(), 0, 1000, None, true);

        store.reconcile_overlaps("microphone");
        let segs = store.get_segments("microphone");

        // Partial should be replaced by final
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "Hello world");
        assert!(segs[0].is_final);
    }

    #[test]
    fn test_vad_silence_and_speech() {
        let config = VadConfig {
            enabled: true,
            speech_threshold: 0.05,
            silence_duration_ms: 200,
            max_chunk_ms: 5000,
            overlap_ms: 100,
            min_speech_ms: 100,
        };
        let detector = VadDetector::new(config);

        let silence = vec![0.001f32; 1600];
        let speech = vec![0.1f32; 1600];

        assert!(!detector.is_speech(&silence));
        assert!(detector.is_speech(&speech));
    }

    #[test]
    fn test_vad_scheduler_chunking() {
        let config = VadConfig {
            enabled: true,
            speech_threshold: 0.02,
            silence_duration_ms: 100,
            max_chunk_ms: 2000,
            overlap_ms: 200,
            min_speech_ms: 100,
        };
        let scheduler = VadScheduler::new(config);
        scheduler.start();

        // Feed speech
        let speech_pcm = vec![0.05f32; 16000]; // 1 second of speech
        let chunk1 = scheduler.ingest_audio("microphone", speech_pcm, 16000);

        // Feed silence to trigger silence duration threshold
        let silence_pcm = vec![0.001f32; 16000 * 2]; // 2 seconds of silence
        let chunk2 = scheduler.ingest_audio("microphone", silence_pcm, 16000);

        assert!(chunk1.is_some() || chunk2.is_some());

        scheduler.stop();
    }

    fn make_temp_models_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai-desktop-copilot-test-{}-{}",
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn test_ensure_model_manager_initializes_once() {
        use crate::commands::transcription::AppState;

        let dir1 = make_temp_models_dir("init-once-1");
        let dir2 = make_temp_models_dir("init-once-2");
        let state = AppState::new();

        let first = state.ensure_model_manager(dir1.clone()).unwrap();
        assert_eq!(first, dir1);
        assert!(dir1.is_dir());

        // Second call must preserve the first manager and not switch directories
        let second = state.ensure_model_manager(dir2.clone()).unwrap();
        assert_eq!(second, dir1);
        assert!(!dir2.exists());

        let _ = std::fs::remove_dir_all(&dir1);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn test_resolve_model_path_requires_init_and_existing_file() {
        use crate::commands::transcription::AppState;

        let state = AppState::new();
        let err_uninit = state.resolve_model_path("base").unwrap_err();
        assert!(err_uninit.contains("Model manager not initialized"));

        let dir = make_temp_models_dir("missing-model");
        state.ensure_model_manager(dir.clone()).unwrap();

        let err_missing = state.resolve_model_path("base").unwrap_err();
        assert!(err_missing.contains("Model Not Found"));
        assert!(err_missing.contains("ggml-base.bin"));
        assert!(err_missing.contains(&dir.display().to_string()));

        let status = state.model_status("base").unwrap();
        assert!(status.initialized);
        assert!(!status.model_exists);
        assert!(!status.engine_ready);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_validate_model_rejects_unsupported_and_empty_file() {
        use crate::commands::transcription::AppState;

        let dir = make_temp_models_dir("invalid-model");
        let state = AppState::new();
        state.ensure_model_manager(dir.clone()).unwrap();

        let unsupported = state.resolve_model_path("nonexistent").unwrap_err();
        assert!(unsupported.contains("Unsupported Whisper model"));

        let model_file = dir.join("ggml-base.bin");
        std::fs::write(&model_file, b"").unwrap();
        let empty_err = state.resolve_model_path("base").unwrap_err();
        assert!(empty_err.contains("empty"));

        std::fs::write(&model_file, b"fake-non-empty-bytes").unwrap();
        let status = state.model_status("base").unwrap();
        assert!(status.model_exists);
        assert!(!status.engine_ready);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_duplicate_concurrent_engine_init_blocked() {
        use crate::commands::transcription::AppState;
        use std::sync::atomic::Ordering;

        let dir = make_temp_models_dir("concurrent-init");
        let state = AppState::new();
        state.ensure_model_manager(dir.clone()).unwrap();
        std::fs::write(dir.join("ggml-base.bin"), b"stub").unwrap();

        // Simulate an in-flight initialization
        state.engine_initializing.store(true, Ordering::SeqCst);
        let err = state
            .init_engine_with("base", |_| Err("should not be called".to_string()))
            .unwrap_err();
        assert!(err.contains("already in progress"));
        assert!(!state.model_status("base").unwrap().engine_ready);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_failed_model_load_leaves_engine_none_and_resets_flag() {
        use crate::commands::transcription::AppState;
        use std::sync::atomic::Ordering;

        let dir = make_temp_models_dir("failed-load");
        let state = AppState::new();
        state.ensure_model_manager(dir.clone()).unwrap();
        std::fs::write(dir.join("ggml-base.bin"), b"corrupt-model-data").unwrap();

        let err = state
            .init_engine_with("base", |path| Err(format!("Load failed for {}", path)))
            .unwrap_err();
        assert!(err.contains("Load failed"));
        assert!(!state.engine_initializing.load(Ordering::SeqCst));
        assert!(state.engine.lock().unwrap().is_none());
        assert!(!state.model_status("base").unwrap().engine_ready);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn spawn_one_shot_http_server(raw_response: Vec<u8>) -> String {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let _ = stream.write_all(&raw_response);
                let _ = stream.flush();
            }
        });
        format!("http://127.0.0.1:{}/model.bin", addr.port())
    }

    #[test]
    fn test_model_urls_and_filenames() {
        use crate::transcription::ModelManager;

        let dir = make_temp_models_dir("urls");
        let mgr = ModelManager::new(dir.clone());

        let base = mgr.model_info("base").unwrap();
        assert_eq!(base.filename(), "ggml-base.bin");
        assert_eq!(
            base.url,
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin"
        );

        let small = mgr.model_info("small").unwrap();
        assert_eq!(small.filename(), "ggml-small.bin");
        assert_eq!(
            small.url,
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin"
        );

        let medium = mgr.model_info("medium").unwrap();
        assert_eq!(medium.filename(), "ggml-medium.bin");
        assert_eq!(
            medium.url,
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin"
        );

        assert!(mgr.model_info("unknown").is_none());
        assert_eq!(mgr.part_path("base"), dir.join("ggml-base.bin.part"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_existing_and_missing_model_detection() {
        use crate::transcription::ModelManager;
        use std::sync::atomic::AtomicBool;

        let dir = make_temp_models_dir("existing");
        std::fs::create_dir_all(&dir).unwrap();
        let mgr = ModelManager::new(dir.clone());

        assert!(!mgr.is_model_present("base"));
        let catalog_before = mgr.list_catalog();
        assert!(
            !catalog_before
                .iter()
                .find(|c| c.name == "base")
                .unwrap()
                .downloaded
        );

        let existing_bytes = b"existing-valid-model-bytes";
        std::fs::write(mgr.model_path("base"), existing_bytes).unwrap();

        assert!(mgr.is_model_present("base"));
        let catalog_after = mgr.list_catalog();
        let base_item = catalog_after.iter().find(|c| c.name == "base").unwrap();
        assert!(base_item.downloaded);
        assert_eq!(base_item.size_on_disk, Some(existing_bytes.len() as u64));

        // Never overwrite an existing valid model unnecessarily
        let cancel = AtomicBool::new(false);
        let mut statuses = Vec::new();
        let returned_path = mgr
            .download_model_with_progress("base", &cancel, |p| statuses.push(p.status))
            .unwrap();
        assert_eq!(returned_path, mgr.model_path("base"));
        assert_eq!(std::fs::read(&returned_path).unwrap(), existing_bytes);
        assert_eq!(statuses.last().map(String::as_str), Some("completed"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_download_cancellation_cleans_up_part_file() {
        use crate::transcription::ModelManager;
        use std::sync::atomic::AtomicBool;

        let dir = make_temp_models_dir("cancel");
        std::fs::create_dir_all(&dir).unwrap();
        let mgr = ModelManager::new(dir.clone());
        let part = mgr.part_path("base");
        let final_path = mgr.model_path("base");
        std::fs::write(&part, b"stale-partial").unwrap();

        let cancel = AtomicBool::new(true);
        let mut last_status = String::new();
        let err = mgr
            .download_from_url_to_paths(
                "base",
                "http://127.0.0.1:1/unused",
                "",
                &part,
                &final_path,
                &cancel,
                |p| last_status = p.status,
            )
            .unwrap_err();

        assert!(err.contains("cancelled"));
        assert_eq!(last_status, "cancelled");
        assert!(!part.exists());
        assert!(!final_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_failed_and_incomplete_download_cleanup() {
        use crate::transcription::ModelManager;
        use std::sync::atomic::AtomicBool;

        let dir = make_temp_models_dir("cleanup");
        let mgr = ModelManager::new(dir.clone());
        let part = mgr.part_path("base");
        let final_path = mgr.model_path("base");
        let cancel = AtomicBool::new(false);

        // 1) HTTP 404 failure
        let url_404 = spawn_one_shot_http_server(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found"
                .to_vec(),
        );
        let err_404 = mgr
            .download_from_url_to_paths("base", &url_404, "", &part, &final_path, &cancel, |_| {})
            .unwrap_err();
        assert!(err_404.contains("HTTP error"));
        assert!(!part.exists());
        assert!(!final_path.exists());

        // 2) Incomplete body shorter than Content-Length
        let url_short = spawn_one_shot_http_server(
            b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort".to_vec(),
        );
        let err_short = mgr
            .download_from_url_to_paths("base", &url_short, "", &part, &final_path, &cancel, |_| {})
            .unwrap_err();
        assert!(
            err_short.contains("Incomplete download") || err_short.contains("Download interrupted")
        );
        assert!(!part.exists());
        assert!(!final_path.exists());

        // 3) Empty (0-byte) body
        let url_empty = spawn_one_shot_http_server(
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        );
        let err_empty = mgr
            .download_from_url_to_paths("base", &url_empty, "", &part, &final_path, &cancel, |_| {})
            .unwrap_err();
        assert!(err_empty.contains("empty"));
        assert!(!part.exists());
        assert!(!final_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_download_concurrency_protection_and_cancel() {
        use crate::commands::transcription::AppState;
        use std::sync::atomic::Ordering;

        let state = AppState::new();
        let base_flag = state.register_download("base").unwrap();

        // Duplicate download of the same model is rejected
        let dup_err = state.register_download("base").unwrap_err();
        assert!(dup_err.contains("already in progress"));

        // Different model can be registered independently
        let small_flag = state.register_download("small").unwrap();

        // Cancel targets only the specified model
        assert!(state.cancel_download("base").unwrap());
        assert!(base_flag.load(Ordering::SeqCst));
        assert!(!small_flag.load(Ordering::SeqCst));
        assert!(!state.cancel_download("medium").unwrap());

        // Shutdown cancellation flags remaining downloads
        state.cancel_all_downloads();
        assert!(small_flag.load(Ordering::SeqCst));
    }

    #[test]
    fn test_successful_local_loopback_download_atomic_rename() {
        use crate::transcription::ModelManager;
        use std::sync::atomic::AtomicBool;

        let dir = make_temp_models_dir("success-loopback");
        let mgr = ModelManager::new(dir.clone());
        let part = mgr.part_path("base");
        let final_path = mgr.model_path("base");
        let cancel = AtomicBool::new(false);

        let payload = b"whisper-loopback-test-payload-0123456789";
        let mut raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        )
        .into_bytes();
        raw.extend_from_slice(payload);

        let url = spawn_one_shot_http_server(raw);
        let mut events = Vec::new();
        let saved = mgr
            .download_from_url_to_paths("base", &url, "", &part, &final_path, &cancel, |p| {
                events.push(p)
            })
            .unwrap();

        assert_eq!(saved, final_path);
        assert!(!part.exists());
        assert!(final_path.is_file());
        assert_eq!(std::fs::read(&final_path).unwrap(), payload);

        let last = events.last().unwrap();
        assert_eq!(last.status, "completed");
        assert_eq!(last.downloaded_bytes, payload.len() as u64);
        assert_eq!(last.total_bytes, Some(payload.len() as u64));
        assert_eq!(last.percentage, Some(100.0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_shared_queue_clone_and_dual_producer_delivery() {
        use crate::transcription::queue::{BoundedInferenceQueue, QueueFullPolicy, QueueMetrics};
        use std::sync::Arc;

        let metrics = Arc::new(QueueMetrics::new());
        let queue =
            BoundedInferenceQueue::new(8, Arc::clone(&metrics), QueueFullPolicy::DropNew).unwrap();
        let cloned_queue = queue.clone();
        let mic_tx = queue.producer();
        let sys_tx = cloned_queue.producer();
        let mut rx = queue.consumer();

        assert!(mic_tx.try_send("microphone".to_string(), vec![0.2; 1600], 0, 16000));
        assert!(sys_tx.try_send("system".to_string(), vec![0.3; 1600], 1600, 16000));

        let first = rx.try_recv().expect("mic chunk must reach shared consumer");
        let second = rx
            .try_recv()
            .expect("system chunk must reach shared consumer");
        assert_eq!(first.source, "microphone");
        assert_eq!(second.source, "system");
        assert!(rx.try_recv().is_none());

        let snap = metrics.snapshot();
        assert_eq!(snap.enqueued_chunks, 2);
        assert_eq!(snap.dequeued_chunks, 2);
        assert_eq!(snap.current_depth, 0);
        assert_eq!(snap.max_depth, 2);
        assert_eq!(snap.dropped_chunks, 0);
    }

    #[test]
    fn test_queue_full_drop_new_and_drop_oldest_policies() {
        use crate::transcription::queue::{BoundedInferenceQueue, QueueFullPolicy, QueueMetrics};
        use std::sync::Arc;

        // DropNew keeps oldest two chunks and rejects the third.
        let m_new = Arc::new(QueueMetrics::new());
        let q_new =
            BoundedInferenceQueue::new(2, Arc::clone(&m_new), QueueFullPolicy::DropNew).unwrap();
        assert!(q_new.try_send("microphone".to_string(), vec![1.0], 1, 16000));
        assert!(q_new.try_send("microphone".to_string(), vec![2.0], 2, 16000));
        assert!(!q_new.try_send("system".to_string(), vec![3.0], 3, 16000));
        assert_eq!(m_new.snapshot().dropped_chunks, 1);
        assert_eq!(m_new.snapshot().current_depth, 2);
        let mut r_new = q_new.consumer();
        assert_eq!(r_new.try_recv().unwrap().start_time, 1);
        assert_eq!(r_new.try_recv().unwrap().start_time, 2);

        // DropOldest evicts oldest chunk so newest two remain.
        let m_old = Arc::new(QueueMetrics::new());
        let q_old =
            BoundedInferenceQueue::new(2, Arc::clone(&m_old), QueueFullPolicy::DropOldest).unwrap();
        assert!(q_old.try_send("microphone".to_string(), vec![1.0], 1, 16000));
        assert!(q_old.try_send("microphone".to_string(), vec![2.0], 2, 16000));
        assert!(q_old.try_send("system".to_string(), vec![3.0], 3, 16000));
        assert_eq!(m_old.snapshot().dropped_chunks, 1);
        assert_eq!(m_old.snapshot().current_depth, 2);
        let mut r_old = q_old.consumer();
        assert_eq!(r_old.try_recv().unwrap().start_time, 2);
        assert_eq!(r_old.try_recv().unwrap().start_time, 3);
    }

    #[test]
    fn test_pipeline_running_state_lifecycle() {
        use crate::commands::transcription::AppState;
        use std::sync::atomic::Ordering;

        let state = AppState::new();
        assert!(!state.transcription_running.load(Ordering::SeqCst));
        assert!(state.try_mark_pipeline_running().is_ok());
        assert!(state.transcription_running.load(Ordering::SeqCst));

        // Duplicate start rejected while running.
        let dup = state.try_mark_pipeline_running().unwrap_err();
        assert!(dup.contains("already running"));

        state
            .stop_pipeline_workers()
            .expect("stop_pipeline_workers should succeed");
        assert!(!state.transcription_running.load(Ordering::SeqCst));
        assert!(state.try_mark_pipeline_running().is_ok());
    }

    #[test]
    fn test_empty_and_multichannel_audio_processing() {
        assert!(AudioProcessor::resample_to_16khz(&[], 48000).is_empty());
        assert!(AudioProcessor::resample_to_16khz(&[0.5, 0.2], 0).is_empty());
        assert!(AudioProcessor::downmix_f32(&[], 2).is_empty());

        // 4-channel frame plus incomplete trailing sample should not panic
        let interleaved = vec![0.2f32, 0.4, 0.6, 0.8, 0.99];
        let mono = AudioProcessor::downmix_f32(&interleaved, 4);
        assert_eq!(mono.len(), 1);
        assert!((mono[0] - 0.5).abs() < 0.001);

        let scheduler = VadScheduler::new(VadConfig::default());
        scheduler.start();
        assert!(
            scheduler
                .ingest_audio("microphone", vec![], 48000)
                .is_none()
        );
        assert!(
            scheduler
                .ingest_audio("microphone", vec![0.1; 10], 0)
                .is_none()
        );
    }

    #[test]
    fn test_resample_48khz_and_44100hz_to_16khz() {
        let input_48k = vec![0.5f32; 48000];
        let out_from_48k = AudioProcessor::resample_to_16khz(&input_48k, 48000);
        assert_eq!(out_from_48k.len(), 16000);
        assert!((out_from_48k[0] - 0.5).abs() < 0.001);

        let input_44k = vec![0.25f32; 44100];
        let out_from_44k = AudioProcessor::resample_to_16khz(&input_44k, 44100);
        assert!((out_from_44k.len() as i64 - 16000).abs() <= 2);
    }

    #[test]
    fn test_language_mapping_for_whisper() {
        use crate::transcription::engine::normalize_language;

        assert_eq!(normalize_language(Some("English")), Some("en"));
        assert_eq!(normalize_language(Some("english")), Some("en"));
        assert_eq!(normalize_language(Some("en")), Some("en"));
        assert_eq!(normalize_language(Some("Hindi")), Some("hi"));
        assert_eq!(normalize_language(Some("hi")), Some("hi"));
        assert_eq!(normalize_language(Some("Hinglish")), None);
        assert_eq!(normalize_language(Some("hinglish")), None);
        assert_eq!(normalize_language(Some("auto")), None);
        assert_eq!(normalize_language(None), None);
    }

    #[test]
    fn test_unique_segment_ids_and_timestamp_units() {
        use crate::commands::transcription::{AppState, compute_abs_segment_ms};

        let state = AppState::new();
        assert_eq!(state.next_segment_id(), "seg-0");
        assert_eq!(state.next_segment_id(), "seg-1");
        assert_eq!(state.next_segment_id(), "seg-2");

        // 32000 samples at 16 kHz = 2000 ms; Whisper centiseconds (50, 180) = (500ms, 1800ms)
        let (start_ms, end_ms) = compute_abs_segment_ms(32000, 50, 180);
        assert_eq!(start_ms, 2500);
        assert_eq!(end_ms, 3800);
    }

    #[test]
    fn test_graceful_worker_shutdown_drains_and_exits() {
        use crate::transcription::queue::{BoundedInferenceQueue, QueueFullPolicy, QueueMetrics};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        let metrics = Arc::new(QueueMetrics::new());
        let queue =
            BoundedInferenceQueue::new(4, Arc::clone(&metrics), QueueFullPolicy::DropOldest)
                .unwrap();
        let running = Arc::new(AtomicBool::new(true));
        let running_worker = Arc::clone(&running);
        let mut consumer = queue.consumer();

        let worker = std::thread::spawn(move || {
            let mut processed = 0usize;
            while running_worker.load(Ordering::SeqCst) || consumer.len() > 0 {
                if consumer.recv_timeout(Duration::from_millis(50)).is_some() {
                    processed += 1;
                }
            }
            processed
        });

        assert!(queue.try_send("microphone".to_string(), vec![0.1; 1600], 0, 16000));
        assert!(queue.try_send("system".to_string(), vec![0.1; 1600], 1600, 16000));

        running.store(false, Ordering::SeqCst);
        queue.close();

        let processed = worker.join().expect("worker should exit cleanly");
        assert_eq!(processed, 2);
        assert_eq!(metrics.snapshot().current_depth, 0);
    }

    #[test]
    fn test_whisper_detect_language_flag_stays_false_for_transcription() {
        use crate::transcription::engine::resolve_whisper_language_param;

        assert_eq!(resolve_whisper_language_param(Some("Hinglish")), "auto");
        assert_eq!(resolve_whisper_language_param(Some("auto")), "auto");
        assert_eq!(resolve_whisper_language_param(None), "auto");
        assert_eq!(resolve_whisper_language_param(Some("English")), "en");
        assert_eq!(resolve_whisper_language_param(Some("Hindi")), "hi");
    }

    #[test]
    fn test_pcm_buffer_stats_precision_and_silence_vs_signal() {
        use crate::audio::PcmBufferStats;

        let silence = vec![0.0f32; 160];
        let s_stats = PcmBufferStats::from_f32(&silence, 16000, 1);
        assert_eq!(s_stats.buffer_len, 160);
        assert_eq!(s_stats.non_zero_count, 0);
        assert_eq!(s_stats.peak_abs, 0.0);
        assert_eq!(s_stats.rms, 0.0);

        // Amplitude 0.00004 previously rounded to "0.0000" with toFixed(4).
        let quiet = vec![-0.00004f32, 0.00004f32, -0.00004f32, 0.00004f32];
        let q_stats = PcmBufferStats::from_f32(&quiet, 16000, 1);
        assert_eq!(q_stats.buffer_len, 4);
        assert_eq!(q_stats.non_zero_count, 4);
        assert!((q_stats.min - (-0.00004)).abs() < 1e-7);
        assert!((q_stats.max - 0.00004).abs() < 1e-7);
        assert!((q_stats.peak_abs - 0.00004).abs() < 1e-7);
        assert!((q_stats.rms - 0.00004).abs() < 1e-7);
        assert!(q_stats.rms > 0.0);
    }

    #[test]
    fn test_signal_preservation_through_conversion_vad_and_queue() {
        use crate::audio::PcmBufferStats;
        use crate::transcription::queue::{BoundedInferenceQueue, QueueFullPolicy, QueueMetrics};
        use std::sync::Arc;

        // 1) F32 mono 16kHz signal (must NOT be divided by 32768).
        let f32_speech: Vec<f32> = (0..16000)
            .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16000.0).sin())
            .collect();
        let raw_stats = PcmBufferStats::from_f32(&f32_speech, 16000, 1);
        let mono = AudioProcessor::downmix_f32(&f32_speech, 1);
        let resampled = AudioProcessor::resample_to_16khz(&mono, 16000);
        let post_stats = PcmBufferStats::from_f32(&resampled, 16000, 1);
        assert_eq!(raw_stats, post_stats);
        assert!((post_stats.peak_abs - 0.25).abs() < 0.001);
        assert!((post_stats.rms - 0.1767).abs() < 0.01);

        // 2) I16 normalization scales once by 1/32768.
        let i16_wave: Vec<i16> = vec![16384, -16384, 16384, -16384];
        let i16_f32 = AudioProcessor::normalize_i16_to_f32(&i16_wave);
        let i16_stats = PcmBufferStats::from_f32(&i16_f32, 16000, 1);
        assert!((i16_stats.peak_abs - 0.5).abs() < 0.001);

        // 3) U16 normalization scales once around 32768.
        let u16_wave: Vec<u16> = vec![49152, 16384, 49152, 16384];
        let u16_f32 = AudioProcessor::normalize_u16_to_f32(&u16_wave);
        let u16_stats = PcmBufferStats::from_f32(&u16_f32, 16000, 1);
        assert!((u16_stats.peak_abs - 0.5).abs() < 0.001);

        // 4) Feed F32 speech + silence into VAD and verify non-zero chunk reaches queue.
        let scheduler = VadScheduler::new(VadConfig::default());
        scheduler.start();
        let _ = scheduler.ingest_audio("microphone", resampled, 16000);
        let chunk = scheduler
            .ingest_audio("microphone", vec![0.0; 16000], 16000)
            .expect("VAD should finalize chunk after 1s speech + 1s silence");

        let queue = BoundedInferenceQueue::new(
            4,
            Arc::new(QueueMetrics::new()),
            QueueFullPolicy::DropOldest,
        )
        .unwrap();
        let producer = queue.producer();
        let mut consumer = queue.consumer();
        assert!(producer.try_send(chunk.source, chunk.pcm, chunk.start_time, 16000));
        let received = consumer
            .try_recv()
            .expect("chunk must reach Whisper consumer");
        let whisper_stats = PcmBufferStats::from_f32(&received.pcm, received.sample_rate, 1);
        assert_eq!(whisper_stats.sample_rate, 16000);
        assert_eq!(whisper_stats.channels, 1);
        assert!(whisper_stats.buffer_len >= 16000);
        assert!((whisper_stats.peak_abs - 0.25).abs() < 0.001);
        assert!(whisper_stats.rms > 0.05);
        assert!(whisper_stats.non_zero_count > 10000);
        assert!(scheduler.speech_frames() >= 1);
    }

    #[test]
    #[ignore = "Requires live Windows microphone hardware"]
    fn test_live_mic_capture_probe() {
        use crate::audio::microphone::MicrophoneCapture;
        use std::sync::mpsc;
        use std::time::Duration;

        let mut mic = MicrophoneCapture::new();
        let (tx, rx) = mpsc::sync_channel(512);
        mic.set_pcm_sink(tx);

        let (rate, ch) = mic.start(None).expect("failed to start default mic");
        let mut received_frames = 0usize;
        let mut received_samples = 0usize;
        let mut sink_peak = 0.0f32;
        let mut sink_non_zero = 0usize;

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if let Ok(frame) = rx.recv_timeout(Duration::from_millis(100)) {
                received_frames += 1;
                received_samples += frame.samples.len();
                for &s in &frame.samples {
                    if s != 0.0 {
                        sink_non_zero += 1;
                    }
                    let a = s.abs();
                    if a > sink_peak {
                        sink_peak = a;
                    }
                }
            }
        }

        let diag = mic.diagnostics();
        mic.stop();

        println!(
            "LIVE_MIC_PROBE device={:?} rate={} ch={} fmt={:?} callbacks={} samples={} raw_peak_ever={:.6} raw_max_rms={:.6} raw_non_zero={} mono_peak_ever={:.6} mono_max_rms={:.6} mono_non_zero={} sink_frames={} sink_samples={} sink_peak={:.6} sink_non_zero={}",
            diag.device_name,
            rate,
            ch,
            diag.sample_format,
            diag.callback_count,
            diag.samples_captured,
            diag.raw_peak_ever,
            diag.raw_max_rms,
            diag.raw_total_non_zero,
            diag.peak_ever,
            diag.max_rms,
            diag.total_non_zero,
            received_frames,
            received_samples,
            sink_peak,
            sink_non_zero
        );
        assert!(
            diag.callback_count > 0,
            "Expected at least one CPAL callback"
        );
    }

    fn levenshtein<T: PartialEq>(a: &[T], b: &[T]) -> usize {
        let mut prev: Vec<usize> = (0..=b.len()).collect();
        let mut curr = vec![0usize; b.len() + 1];
        for (i, ca) in a.iter().enumerate() {
            curr[0] = i + 1;
            for (j, cb) in b.iter().enumerate() {
                let cost = usize::from(ca != cb);
                curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
            }
            std::mem::swap(&mut prev, &mut curr);
        }
        prev[b.len()]
    }

    fn compute_wer(reference: &str, hypothesis: &str) -> f64 {
        let ref_words: Vec<&str> = reference.split_whitespace().collect();
        let hyp_words: Vec<&str> = hypothesis.split_whitespace().collect();
        if ref_words.is_empty() {
            return if hyp_words.is_empty() { 0.0 } else { 1.0 };
        }
        levenshtein(&ref_words, &hyp_words) as f64 / ref_words.len() as f64
    }

    fn compute_cer(reference: &str, hypothesis: &str) -> f64 {
        let ref_chars: Vec<char> = reference.chars().filter(|c| !c.is_whitespace()).collect();
        let hyp_chars: Vec<char> = hypothesis.chars().filter(|c| !c.is_whitespace()).collect();
        if ref_chars.is_empty() {
            return if hyp_chars.is_empty() { 0.0 } else { 1.0 };
        }
        levenshtein(&ref_chars, &hyp_chars) as f64 / ref_chars.len() as f64
    }

    #[test]
    fn test_wer_and_cer_unicode_hindi_hinglish() {
        assert!((compute_wer("नमस्ते दोस्त", "नमस्ते दोस्त") - 0.0).abs() < 1e-9);
        assert!((compute_cer("नमस्ते दोस्त", "नमस्ते दोस्त") - 0.0).abs() < 1e-9);
        assert!((compute_wer("mera API server down hai", "mera API down hai") - 0.2).abs() < 1e-9);
        assert!(compute_cer("हिंदी बातचीत", "हिंदी बातचत") > 0.0);
    }

    #[test]
    fn test_decoding_config_hindi_hinglish_defaults_and_prompts() {
        use crate::transcription::engine::{
            DEFAULT_HINDI_INITIAL_PROMPT, DecodingConfig, default_initial_prompt,
        };

        let cfg = DecodingConfig::default();
        assert_eq!(cfg.beam_size, 3);
        assert_eq!(cfg.patience, -1.0);
        assert!(!cfg.translate);
        assert!(cfg.no_context);
        assert!(!cfg.detect_language);
        assert!((cfg.temperature - 0.0).abs() < 1e-6);
        assert!((cfg.temperature_inc - 0.2).abs() < 1e-6);
        assert!((cfg.no_speech_thold - 0.6).abs() < 1e-6);
        assert!((cfg.entropy_thold - 2.4).abs() < 1e-6);
        assert!((cfg.logprob_thold - (-1.0)).abs() < 1e-6);

        assert_eq!(
            cfg.effective_prompt(Some("Hindi")),
            Some(DEFAULT_HINDI_INITIAL_PROMPT)
        );
        assert_eq!(cfg.effective_prompt(Some("Hinglish")), None);
        assert_eq!(cfg.effective_prompt(Some("English")), None);
        assert_eq!(default_initial_prompt(Some("auto")), None);

        let custom = DecodingConfig {
            custom_initial_prompt: Some("API server deployment".to_string()),
            ..DecodingConfig::default()
        };
        assert_eq!(
            custom.effective_prompt(Some("Hinglish")),
            Some("API server deployment")
        );
    }

    #[test]
    fn test_live_language_and_prompt_updates_on_app_state() {
        use crate::commands::transcription::AppState;

        let state = AppState::new();
        assert_eq!(state.pipeline_diagnostics().active_language, "auto");

        state.set_active_language(Some("Hindi".to_string()));
        assert_eq!(state.pipeline_diagnostics().active_language, "hi");

        state.set_active_language(Some("Hinglish".to_string()));
        assert_eq!(state.pipeline_diagnostics().active_language, "auto");

        state.set_active_language(Some("English".to_string()));
        assert_eq!(state.pipeline_diagnostics().active_language, "en");

        state.set_custom_initial_prompt(Some("  FastAPI, Docker, Rust  ".to_string()));
        assert_eq!(
            state.custom_initial_prompt.lock().unwrap().as_deref(),
            Some("FastAPI, Docker, Rust")
        );

        state.set_custom_initial_prompt(Some("   ".to_string()));
        assert!(state.custom_initial_prompt.lock().unwrap().is_none());
    }

    #[test]
    fn test_vad_silence_vs_max_chunk_overlap() {
        let cfg = VadConfig::default();
        assert_eq!(cfg.silence_duration_ms, 550);
        assert_eq!(cfg.max_chunk_ms, 4000);
        assert_eq!(cfg.overlap_ms, 500);
        assert_eq!(cfg.min_speech_ms, 200);

        let scheduler = VadScheduler::new(cfg);
        scheduler.start();

        // 1s speech emits a rolling provisional update (default interval is 1000ms),
        // then 600ms silence finalizes promptly on pause (retains <= 200ms = 3200 samples).
        let prov = scheduler
            .ingest_audio("microphone", vec![0.1f32; 16000], 16000)
            .expect("should emit provisional snapshot at 1000ms");
        assert!(!prov.is_final);
        assert_eq!(prov.pcm.len(), 16000);
        let sil_chunk = scheduler
            .ingest_audio("microphone", vec![0.0f32; 9600], 16000)
            .expect("should finalize on natural 550ms+ pause");
        assert!(sil_chunk.is_final);
        assert_eq!(sil_chunk.utterance_id, prov.utterance_id);
        assert_eq!(sil_chunk.pcm.len(), 25600);

        let flushed = scheduler
            .flush("microphone")
            .expect("should retain brief 200ms tail");
        assert_eq!(flushed.pcm.len(), 3200);
    }

    #[test]
    fn test_live_streaming_chunks_emit_before_stop_and_trim_silence() {
        let cfg = VadConfig::default();
        let scheduler = VadScheduler::new(cfg);
        scheduler.start();

        // 1) Long leading silence must be capped at 300ms (4800 samples) and emit nothing.
        for _ in 0..10 {
            assert!(
                scheduler
                    .ingest_audio("microphone", vec![0.0f32; 3200], 16000)
                    .is_none()
            );
        }
        assert!(scheduler.flush_if_speech("microphone").is_none());

        // 2) Continuous uninterrupted speech (9 seconds in 200ms frames) MUST emit
        //    provisional rolling updates BEFORE Stop / flush() is ever called,
        //    all sharing the SAME utterance_id so the UI updates one entry in place.
        let mut emitted = Vec::new();
        for _ in 0..45 {
            if let Some(chunk) = scheduler.ingest_audio("microphone", vec![0.12f32; 3200], 16000) {
                emitted.push(chunk);
            }
        }
        assert!(
            emitted.len() >= 4,
            "Expected >= 4 provisional updates during 9s continuous speech, got {}",
            emitted.len()
        );
        let utt_id = emitted[0].utterance_id;
        assert!(
            emitted
                .iter()
                .all(|c| !c.is_final && c.utterance_id == utt_id)
        );
        // Rolling window grows monotonically with full sentence context.
        assert!(emitted.last().unwrap().pcm.len() > emitted[0].pcm.len());

        // 3) Remaining buffered speech is flushed on Stop as a single finalized utterance
        //    sharing the exact same utterance_id so it promotes the provisional text cleanly.
        let final_chunk = scheduler
            .flush_if_speech("microphone")
            .expect("flush must emit final utterance");
        assert!(final_chunk.is_final);
        assert_eq!(final_chunk.utterance_id, utt_id);
        // 4) Subsequent flush after drain returns None.
        assert!(scheduler.flush_if_speech("microphone").is_none());
    }

    #[test]
    fn test_two_stage_utterance_separation_and_source_isolation() {
        let cfg = VadConfig::default();
        let scheduler = VadScheduler::new(cfg)
            .with_provisional_interval_ms(1000)
            .with_max_utterance_ms(10000);
        scheduler.start();

        // Utterance 1 on microphone: 1.2s speech -> provisional, then 600ms silence -> final.
        let prov1 = scheduler
            .ingest_audio("microphone", vec![0.1f32; 19200], 16000)
            .expect("provisional for utterance 1");
        assert!(!prov1.is_final);
        let fin1 = scheduler
            .ingest_audio("microphone", vec![0.0f32; 9600], 16000)
            .expect("final for utterance 1");
        assert!(fin1.is_final);
        assert_eq!(fin1.utterance_id, prov1.utterance_id);

        // Concurrent system audio maintains an independent utterance_id and buffer.
        let sys_prov = scheduler
            .ingest_audio("system", vec![0.1f32; 19200], 16000)
            .expect("provisional for system");
        assert_eq!(sys_prov.source, "system");
        assert!(!sys_prov.is_final);

        // Utterance 2 on microphone gets a strictly incremented utterance_id.
        let prov2 = scheduler
            .ingest_audio("microphone", vec![0.1f32; 19200], 16000)
            .expect("provisional for utterance 2");
        assert_eq!(prov2.utterance_id, fin1.utterance_id + 1);
    }

    #[test]
    fn test_transcript_store_upsert_replaces_provisional_and_never_downgrades() {
        use crate::transcription::transcript::TranscriptStore;

        let store = TranscriptStore::new();
        store.upsert_segment(
            "utt-microphone-1",
            "microphone",
            "What is your".to_string(),
            0,
            1800,
            Some("en".to_string()),
            false,
        );
        store.upsert_segment(
            "utt-microphone-1",
            "microphone",
            "What is your name? Explain me".to_string(),
            0,
            3600,
            Some("en".to_string()),
            false,
        );
        // Only ONE entry exists (replaced in place, never fragmented).
        let after_prov = store.get_segments("microphone");
        assert_eq!(after_prov.len(), 1);
        assert_eq!(after_prov[0].text, "What is your name? Explain me");
        assert!(!after_prov[0].is_final);

        // Promote to finalized utterance.
        store.upsert_segment(
            "utt-microphone-1",
            "microphone",
            "What is your name? Explain me about yourself.".to_string(),
            0,
            4900,
            Some("en".to_string()),
            true,
        );
        let after_final = store.get_segments("microphone");
        assert_eq!(after_final.len(), 1);
        assert!(after_final[0].is_final);
        assert_eq!(
            after_final[0].text,
            "What is your name? Explain me about yourself."
        );

        // Out-of-order provisional must never downgrade a finalized segment.
        store.upsert_segment(
            "utt-microphone-1",
            "microphone",
            "What is your".to_string(),
            0,
            1800,
            Some("en".to_string()),
            false,
        );
        let after_stale = store.get_segments("microphone");
        assert!(after_stale[0].is_final);
        assert_eq!(
            after_stale[0].text,
            "What is your name? Explain me about yourself."
        );
    }

    #[test]
    fn test_queue_coalesces_provisional_and_prioritizes_finals_under_backlog() {
        use crate::transcription::queue::{BoundedInferenceQueue, QueueFullPolicy, QueueMetrics};
        use std::sync::Arc;

        let metrics = Arc::new(QueueMetrics::new());
        let queue =
            BoundedInferenceQueue::new(2, Arc::clone(&metrics), QueueFullPolicy::DropOldest)
                .unwrap();
        let p = queue.producer();
        let mut c = queue.consumer();

        // Two provisionals for the same (source, utterance_id) coalesce into 1 entry.
        assert!(p.try_send_utterance("microphone".to_string(), vec![1.0], 0, 16000, 1, false));
        assert!(p.try_send_utterance("microphone".to_string(), vec![2.0], 0, 16000, 1, false));
        assert_eq!(queue.len(), 1);

        // Final for the same utterance replaces the obsolete provisional immediately.
        assert!(p.try_send_utterance("microphone".to_string(), vec![3.0], 0, 16000, 1, true));
        assert_eq!(queue.len(), 1);

        // Add a provisional for utterance 2 (fills capacity=2), then enqueue final for utterance 3:
        // DropOldest must evict the provisional (utt 2), preserving the finalized utt 1!
        assert!(p.try_send_utterance("system".to_string(), vec![4.0], 0, 16000, 2, false));
        assert!(p.try_send_utterance("microphone".to_string(), vec![5.0], 0, 16000, 3, true));
        assert_eq!(queue.len(), 2);

        let first = c.try_recv().unwrap();
        let second = c.try_recv().unwrap();
        assert!(first.is_final && first.utterance_id == 1);
        assert!(second.is_final && second.utterance_id == 3);
        assert_eq!(metrics.snapshot().dropped_chunks, 1);
    }

    #[test]
    #[ignore = "Set COPILOT_EVAL_DIR with recorded .wav/.txt pairs and a downloaded ggml model"]
    fn test_evaluate_hindi_hinglish_samples() {
        use crate::transcription::engine::{DecodingConfig, TranscriptionEngine};
        use std::path::PathBuf;

        let eval_dir =
            PathBuf::from(std::env::var("COPILOT_EVAL_DIR").expect(
                "Set COPILOT_EVAL_DIR to directory containing 16kHz mono .wav and .txt pairs",
            ));
        let model_path = std::env::var("COPILOT_MODEL_PATH")
            .expect("Set COPILOT_MODEL_PATH to ggml-base.bin / ggml-small.bin / ggml-medium.bin");
        let language = std::env::var("COPILOT_EVAL_LANG").ok();

        let engine = TranscriptionEngine::new(&model_path).expect("failed to load Whisper model");
        let greedy = DecodingConfig {
            beam_size: 1,
            custom_initial_prompt: None,
            ..DecodingConfig::default()
        };
        let beam = DecodingConfig::default();

        for entry in std::fs::read_dir(&eval_dir).expect("read eval dir") {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("wav") {
                continue;
            }
            let ref_path = path.with_extension("txt");
            if !ref_path.is_file() {
                continue;
            }
            let reference = std::fs::read_to_string(&ref_path).unwrap();
            let mut reader = hound::WavReader::open(&path).unwrap();
            let pcm: Vec<f32> = reader
                .samples::<i16>()
                .map(|s| s.unwrap() as f32 / 32768.0)
                .collect();

            let r_greedy = engine
                .transcribe_with_config(&pcm, language.as_deref(), &greedy)
                .unwrap();
            let t_greedy = r_greedy
                .segments
                .into_iter()
                .map(|s| s.text)
                .collect::<Vec<_>>()
                .join("");

            let r_beam = engine
                .transcribe_with_config(&pcm, language.as_deref(), &beam)
                .unwrap();
            let t_beam = r_beam
                .segments
                .into_iter()
                .map(|s| s.text)
                .collect::<Vec<_>>()
                .join("");

            println!(
                "EVAL {:?} | greedy WER={:.3} CER={:.3} ({}) | beam3 WER={:.3} CER={:.3} ({})",
                path.file_name().unwrap(),
                compute_wer(&reference, &t_greedy),
                compute_cer(&reference, &t_greedy),
                t_greedy.trim(),
                compute_wer(&reference, &t_beam),
                compute_cer(&reference, &t_beam),
                t_beam.trim(),
            );
        }
    }

    #[test]
    fn test_pipeline_shutdown_signalling_and_completion() {
        use crate::commands::transcription::{AppState, BeginShutdownOutcome, PipelinePhase};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Condvar, Mutex};

        let state = AppState::new();
        state.try_mark_pipeline_running().unwrap();
        assert_eq!(state.pipeline_phase(), PipelinePhase::Running);

        let started = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_exited = Arc::new(AtomicBool::new(false));

        let running = Arc::clone(&state.transcription_running);
        let started_bg = Arc::clone(&started);
        let exited_bg = Arc::clone(&worker_exited);
        let handle = std::thread::spawn(move || {
            {
                let (lock, cvar) = &*started_bg;
                *lock.lock().unwrap() = true;
                cvar.notify_all();
            }
            while running.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            exited_bg.store(true, Ordering::SeqCst);
        });
        *state.transcription_task.lock().unwrap() = Some(handle);

        // Wait deterministically until worker is active.
        let (lock, cvar) = &*started;
        drop(cvar.wait_while(lock.lock().unwrap(), |s| !*s).unwrap());

        match state.begin_pipeline_shutdown() {
            BeginShutdownOutcome::RunCleanup(work) => {
                assert_eq!(state.pipeline_phase(), PipelinePhase::Stopping);
                assert!(!state.transcription_running.load(Ordering::SeqCst));
                work.execute().expect("clean shutdown");
            }
            _ => panic!("Expected RunCleanup outcome"),
        }

        assert!(worker_exited.load(Ordering::SeqCst));
        assert_eq!(state.pipeline_phase(), PipelinePhase::Idle);
        assert!(!state.transcription_running.load(Ordering::SeqCst));
    }

    #[test]
    fn test_repeated_shutdown_requests_and_wait_coordination() {
        use crate::commands::transcription::{AppState, BeginShutdownOutcome, PipelinePhase};

        let state = AppState::new();
        state.try_mark_pipeline_running().unwrap();

        // First call transitions Running -> Stopping and owns cleanup.
        let work = match state.begin_pipeline_shutdown() {
            BeginShutdownOutcome::RunCleanup(w) => w,
            _ => panic!("First shutdown should return RunCleanup"),
        };
        assert_eq!(state.pipeline_phase(), PipelinePhase::Stopping);

        // Second call while Stopping must NOT start competing cleanup.
        assert!(matches!(
            state.begin_pipeline_shutdown(),
            BeginShutdownOutcome::WaitForExisting
        ));

        work.execute().expect("cleanup succeeds");
        assert_eq!(state.pipeline_phase(), PipelinePhase::Idle);

        // Third call once Idle is a safe no-op.
        assert!(matches!(
            state.begin_pipeline_shutdown(),
            BeginShutdownOutcome::AlreadyIdle
        ));
    }

    #[test]
    fn test_panicking_worker_still_resets_pipeline_to_idle() {
        use crate::commands::transcription::{AppState, BeginShutdownOutcome, PipelinePhase};
        use std::sync::atomic::Ordering;

        let state = AppState::new();
        state.try_mark_pipeline_running().unwrap();

        let panicking_handle = std::thread::spawn(|| {
            panic!("simulated worker panic");
        });
        *state.transcription_task.lock().unwrap() = Some(panicking_handle);

        let work = match state.begin_pipeline_shutdown() {
            BeginShutdownOutcome::RunCleanup(w) => w,
            _ => panic!("Expected RunCleanup"),
        };
        let err = work.execute().unwrap_err();
        assert!(err.contains("panicked"));
        assert_eq!(state.pipeline_phase(), PipelinePhase::Idle);
        assert!(!state.transcription_running.load(Ordering::SeqCst));
        assert!(
            state
                .last_inference_error
                .lock()
                .unwrap()
                .as_deref()
                .unwrap_or("")
                .contains("panicked")
        );
    }

    #[test]
    fn test_single_and_simultaneous_audio_cleanup() {
        use crate::audio::manager::AudioManager;
        use crate::audio::microphone::MicrophoneCapture;
        use crate::audio::system_audio::SystemAudioCapture;
        use std::sync::mpsc;

        // Only microphone sink configured.
        let mut mic = MicrophoneCapture::new();
        let mut system = SystemAudioCapture::new();
        let (mic_tx, mic_rx) = mpsc::sync_channel(4);
        mic.set_pcm_sink(mic_tx);
        AudioManager::stop_captures(&mut mic, &mut system);
        assert!(!mic.is_active());
        assert!(!system.is_active());
        assert!(mic_rx.try_recv().is_err());

        // Only system sink configured.
        let (sys_tx, sys_rx) = mpsc::sync_channel(4);
        system.set_pcm_sink(sys_tx);
        AudioManager::stop_captures(&mut mic, &mut system);
        assert!(!mic.is_active());
        assert!(!system.is_active());
        assert!(sys_rx.try_recv().is_err());

        // Both sinks configured simultaneously.
        let (mic_tx2, mic_rx2) = mpsc::sync_channel(4);
        let (sys_tx2, sys_rx2) = mpsc::sync_channel(4);
        mic.set_pcm_sink(mic_tx2);
        system.set_pcm_sink(sys_tx2);
        AudioManager::stop_captures(&mut mic, &mut system);
        assert!(!mic.is_active());
        assert!(!system.is_active());
        assert_eq!(
            mic_rx2.try_recv().unwrap_err(),
            mpsc::TryRecvError::Disconnected
        );
        assert_eq!(
            sys_rx2.try_recv().unwrap_err(),
            mpsc::TryRecvError::Disconnected
        );
    }

    #[test]
    fn test_engine_clear_blocked_while_running_stopping_or_initializing() {
        use crate::commands::transcription::{AppState, BeginShutdownOutcome};
        use std::sync::atomic::Ordering;

        let state = AppState::new();

        // Repeated clear while Idle succeeds safely.
        assert!(state.try_clear_engine().is_ok());
        assert!(state.try_clear_engine().is_ok());

        // Blocked while initializing.
        state.engine_initializing.store(true, Ordering::SeqCst);
        assert!(
            state
                .try_clear_engine()
                .unwrap_err()
                .contains("initialization")
        );
        state.engine_initializing.store(false, Ordering::SeqCst);

        // Blocked while Running.
        state.try_mark_pipeline_running().unwrap();
        assert!(state.try_clear_engine().unwrap_err().contains("running"));

        // Blocked while Stopping.
        let work = match state.begin_pipeline_shutdown() {
            BeginShutdownOutcome::RunCleanup(w) => w,
            _ => panic!("Expected RunCleanup"),
        };
        assert!(state.try_clear_engine().unwrap_err().contains("stopping"));

        // Allowed again once shutdown completes.
        work.execute().unwrap();
        assert!(state.try_clear_engine().is_ok());
    }

    #[test]
    fn test_repeated_start_stop_and_idempotent_exit_shutdown() {
        use crate::commands::transcription::{AppState, PipelinePhase};

        let state = AppState::new();

        for _ in 0..3 {
            assert!(state.try_mark_pipeline_running().is_ok());
            assert_eq!(state.pipeline_phase(), PipelinePhase::Running);
            assert!(state.try_mark_pipeline_running().is_err());
            assert!(state.stop_pipeline_workers().is_ok());
            assert_eq!(state.pipeline_phase(), PipelinePhase::Idle);
            assert!(state.stop_pipeline_workers().is_ok());
        }

        // Exit cleanup is idempotent and blocks subsequent starts.
        state.shutdown_for_exit();
        state.shutdown_for_exit();
        assert_eq!(state.pipeline_phase(), PipelinePhase::Idle);
        assert!(
            state
                .try_mark_pipeline_running()
                .unwrap_err()
                .contains("shutting down")
        );
    }

    #[test]
    fn test_optimal_n_threads_for_cpu_topologies() {
        use crate::transcription::engine::optimal_n_threads_for_logical;

        assert_eq!(optimal_n_threads_for_logical(8), 4); // Intel i5-1135G7 (4C/8T)
        assert_eq!(optimal_n_threads_for_logical(4), 2);
        assert_eq!(optimal_n_threads_for_logical(16), 4);
        assert_eq!(optimal_n_threads_for_logical(2), 2);
        assert_eq!(optimal_n_threads_for_logical(1), 1);
    }

    #[test]
    fn test_decoding_config_fast_cpu_vs_default() {
        use crate::transcription::engine::DecodingConfig;

        let default_cfg = DecodingConfig::default();
        let fast_cfg = DecodingConfig::fast_cpu();
        assert_eq!(default_cfg.beam_size, 3);
        assert_eq!(fast_cfg.beam_size, 1);
        assert!(!default_cfg.translate);
        assert!(!fast_cfg.translate);
        assert!(!default_cfg.detect_language);
        assert!(!fast_cfg.detect_language);
    }

    #[test]
    fn test_sanitize_pcm_f32_non_finite_and_clipping() {
        use crate::transcription::audio_processor::AudioProcessor;

        let raw = vec![
            0.25,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1.8,
            -2.4,
            -0.5,
        ];
        let (clean, corrected) = AudioProcessor::sanitize_pcm_f32(&raw);
        assert_eq!(corrected, 5);
        assert_eq!(clean, vec![0.25, 0.0, 0.0, 0.0, 1.0, -1.0, -0.5]);

        let resampled = AudioProcessor::resample_to_16khz(&raw, 48000);
        assert!(
            resampled
                .iter()
                .all(|s| s.is_finite() && *s >= -1.0 && *s <= 1.0)
        );
    }

    #[test]
    fn test_hallucination_artifact_filtering() {
        use crate::transcription::transcript::is_hallucination_artifact;

        assert!(is_hallucination_artifact("", 0.0));
        assert!(is_hallucination_artifact("[BLANK_AUDIO]", 0.1));
        assert!(is_hallucination_artifact("[MUSIC]", 0.1));
        assert!(is_hallucination_artifact("(silence)", 0.1));
        assert!(is_hallucination_artifact("...", 0.1));
        assert!(is_hallucination_artifact("♪ ♪", 0.1));
        assert!(is_hallucination_artifact("Okay", 0.90)); // high no_speech_prob

        // Real short Hindi, Hinglish, and English utterances must be preserved.
        assert!(!is_hallucination_artifact("Haan", 0.15));
        assert!(!is_hallucination_artifact("Java Spring Boot", 0.2));
        assert!(!is_hallucination_artifact("आज हम सीखेंगे", 0.25));
    }

    #[test]
    fn test_collapse_repetition_loop() {
        use crate::transcription::transcript::collapse_repetition_loop;

        assert_eq!(
            collapse_repetition_loop("thank you thank you thank you thank you"),
            "thank you"
        );
        assert_eq!(
            collapse_repetition_loop("hello hello hello hello world"),
            "hello world"
        );
        // Natural 2x emphasis stays intact.
        assert_eq!(
            collapse_repetition_loop("haan haan bilkul"),
            "haan haan bilkul"
        );
    }

    #[test]
    fn test_strip_overlap_prefix_hindi_hinglish_english() {
        use crate::transcription::transcript::strip_overlap_prefix;

        assert_eq!(
            strip_overlap_prefix(
                "Today we learn Java Spring Boot",
                "Java Spring Boot authentication setup"
            ),
            "authentication setup"
        );
        assert_eq!(
            strip_overlap_prefix("Aaj hum Java Spring Boot", "spring boot seekhenge"),
            "seekhenge"
        );
        assert_eq!(
            strip_overlap_prefix("completely different", "new sentence here"),
            "new sentence here"
        );
    }

    #[test]
    fn test_streaming_sha256_verify_checksum_and_unavailable_metadata() {
        use crate::transcription::model_manager::ModelManager;
        use sha2::{Digest, Sha256};

        let dir_path = std::env::temp_dir().join(format!(
            "ai-desktop-copilot-sha256-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir_path);
        std::fs::create_dir_all(&dir_path).unwrap();
        let mgr = ModelManager::new(dir_path.clone());
        let file = dir_path.join("ggml-test.bin");
        let content = b"whisper streaming checksum payload";
        std::fs::write(&file, content).unwrap();

        let mut hasher = Sha256::new();
        hasher.update(content);
        let expected = format!("{:x}", hasher.finalize());

        assert_eq!(ModelManager::sha256_file(&file).unwrap(), expected);
        assert!(mgr.verify_checksum(&file, &expected).is_ok());
        assert!(mgr.verify_checksum(&file, "0000bad").is_err());
        assert!(mgr.verify_checksum(&file, "").is_ok());

        // Base/small/medium have no bundled upstream checksum; hinglish-swift-q5_1 is SHA-256 verified.
        let catalog = mgr.list_catalog();
        assert!(!catalog.is_empty());
        for item in &catalog {
            if item.name == crate::transcription::model_manager::HINGLISH_SWIFT_MODEL_NAME {
                assert!(item.checksum_available);
            } else {
                assert!(!item.checksum_available);
            }
        }

        let _ = std::fs::remove_dir_all(&dir_path);
    }

    #[test]
    fn test_stateful_resampler_continuity_48k_and_44100() {
        use crate::transcription::audio_processor::StatefulResampler;

        for (src_rate, chunk_size) in [
            (48000u32, 480usize),
            (44100, 441),
            (48000, 127),
            (44100, 512),
        ] {
            let total = src_rate as usize; // 1 second
            let signal: Vec<f32> = (0..total)
                .map(|i| (2.0 * std::f32::consts::PI * 330.0 * i as f32 / src_rate as f32).sin())
                .collect();

            let reference = AudioProcessor::resample_to_16khz(&signal, src_rate);

            let mut resampler = StatefulResampler::new(src_rate);
            let mut streamed = Vec::new();
            for chunk in signal.chunks(chunk_size) {
                streamed.extend(resampler.process(chunk, src_rate));
            }

            assert!(
                (streamed.len() as i64 - reference.len() as i64).abs() <= 1,
                "rate={src_rate}, chunk={chunk_size}: streamed={} ref={}",
                streamed.len(),
                reference.len()
            );

            let cmp_len = streamed.len().min(reference.len());
            let max_err = streamed[..cmp_len]
                .iter()
                .zip(reference[..cmp_len].iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_err < 1e-4,
                "rate={src_rate}, chunk={chunk_size}: max_err={max_err}"
            );

            // Reset clears carried boundary phase/sample cleanly.
            resampler.reset();
            let replay = resampler.process(&signal[..chunk_size], src_rate);
            let first_chunk_ref =
                AudioProcessor::resample_to_16khz(&signal[..chunk_size], src_rate);
            assert_eq!(replay.len(), first_chunk_ref.len());
        }
    }

    #[test]
    fn test_transcript_store_last_final_segment_isolated_and_excludes_id() {
        let store = TranscriptStore::new();
        store.upsert_segment(
            "utt-mic-1",
            "microphone",
            "First final".to_string(),
            0,
            1000,
            Some("en".to_string()),
            true,
        );
        store.upsert_segment(
            "utt-sys-1",
            "system",
            "System final".to_string(),
            500,
            1500,
            Some("en".to_string()),
            true,
        );
        store.upsert_segment(
            "utt-mic-2",
            "microphone",
            "Rolling draft".to_string(),
            1200,
            2000,
            Some("en".to_string()),
            false,
        );

        let last_mic = store
            .last_final_segment("microphone", None)
            .expect("should return finalized mic segment");
        assert_eq!(last_mic.id, "utt-mic-1");
        assert_eq!(last_mic.text, "First final");

        // Excluding the only finalized mic segment returns None (never falls back to provisional or system).
        assert!(
            store
                .last_final_segment("microphone", Some("utt-mic-1"))
                .is_none()
        );

        let last_sys = store
            .last_final_segment("system", None)
            .expect("should return finalized system segment");
        assert_eq!(last_sys.id, "utt-sys-1");
    }

    #[test]
    fn test_queue_coalesced_chunks_and_captured_at_preserved() {
        use crate::transcription::queue::{BoundedInferenceQueue, QueueFullPolicy, QueueMetrics};
        use std::sync::Arc;
        use std::time::Instant;

        let metrics = Arc::new(QueueMetrics::new());
        let queue =
            BoundedInferenceQueue::new(4, Arc::clone(&metrics), QueueFullPolicy::DropOldest)
                .unwrap();
        let producer = queue.producer();
        let mut consumer = queue.consumer();

        let t0 = Instant::now();
        let t1 = Instant::now();
        assert!(producer.try_send_utterance_timed(
            "microphone".to_string(),
            vec![0.1; 1600],
            0,
            16000,
            7,
            false,
            Some(t0),
        ));
        // Second provisional for same utterance coalesces in place without counting as drop.
        assert!(producer.try_send_utterance_timed(
            "microphone".to_string(),
            vec![0.2; 3200],
            0,
            16000,
            7,
            false,
            Some(t1),
        ));
        // Final replaces queued provisional and records another coalesce.
        assert!(producer.try_send_utterance_timed(
            "microphone".to_string(),
            vec![0.3; 4800],
            0,
            16000,
            7,
            true,
            Some(t1),
        ));

        let snap = metrics.snapshot();
        assert_eq!(snap.coalesced_chunks, 2);
        assert_eq!(snap.dropped_chunks, 0);

        let item = consumer.try_recv().expect("final chunk should be queued");
        assert!(item.is_final);
        assert_eq!(item.pcm.len(), 4800);
        assert!(item.captured_at.is_some());
        assert!(consumer.try_recv().is_none());
    }

    #[test]
    fn test_decoding_config_provisional_fast_vs_default() {
        use crate::transcription::engine::DecodingConfig;

        let fast = DecodingConfig::provisional_fast();
        assert_eq!(fast.beam_size, 1);
        assert_eq!(fast.temperature_inc, 0.0);
        assert!(!fast.detect_language);
        assert!(!fast.translate);

        let default = DecodingConfig::default();
        assert_eq!(default.beam_size, 3);
        assert!((default.temperature_inc - 0.2).abs() < 1e-6);
        assert!(!default.detect_language);
        assert!(!default.translate);
    }

    #[test]
    fn test_vad_default_provisional_interval_is_1000ms() {
        use crate::transcription::vad::DEFAULT_PROVISIONAL_INTERVAL_MS;

        assert_eq!(DEFAULT_PROVISIONAL_INTERVAL_MS, 1000);

        let scheduler = VadScheduler::new(VadConfig::default());
        scheduler.start();
        // 1.05s of speech should emit a provisional snapshot promptly.
        let speech = vec![0.1f32; 16800];
        let provisional = scheduler.ingest_audio("microphone", speech, 16000);
        assert!(provisional.is_some());
        let p = provisional.unwrap();
        assert!(!p.is_final);
        assert_eq!(p.source, "microphone");

        // 0.6s of silence finalizes the same utterance id.
        let finalized = scheduler.ingest_audio("microphone", vec![0.0f32; 9600], 16000);
        assert!(finalized.is_some());
        let f = finalized.unwrap();
        assert!(f.is_final);
        assert_eq!(f.utterance_id, p.utterance_id);
        scheduler.stop();
    }

    #[test]
    fn test_capture_status_and_source_pipeline_diagnostics_independent() {
        use crate::audio::CaptureStatus;
        use crate::commands::transcription::SourcePipelineState;

        let status = CaptureStatus {
            mic_active: false,
            system_audio_active: true,
            selected_mic: None,
            selected_system_device: Some("Speakers".to_string()),
            sample_rate: 48000,
            channels: 2,
            error: Some("mic failed".to_string()),
            mic_error: Some("mic failed".to_string()),
            system_error: Some("sys degraded".to_string()),
        };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["mic_error"], "mic failed");
        assert_eq!(json["system_error"], "sys degraded");

        let mic_state = SourcePipelineState::new();
        let sys_state = SourcePipelineState::new();
        mic_state.record_timing(12, 340, 0.34);
        mic_state.record_emit_latency(1, false, 1120);
        mic_state.record_emit_latency(1, true, 1650);
        sys_state.record_timing(4, 210, 0.21);

        let mic_snap = mic_state.snapshot();
        let sys_snap = sys_state.snapshot();
        assert_eq!(mic_snap.last_ttft_ms, Some(1120));
        assert_eq!(mic_snap.last_finalization_ms, Some(1650));
        assert_eq!(mic_snap.last_inference_ms, 340);
        assert_eq!(sys_snap.last_ttft_ms, None);
        assert_eq!(sys_snap.last_inference_ms, 210);
    }

    #[test]
    fn test_streaming_model_catalog_verified_metadata() {
        use crate::transcription::streaming_models::{
            DEFAULT_STREAMING_MODEL_ID, StreamingModelManager,
        };

        let dir = make_temp_models_dir("streaming-catalog");
        let mgr = StreamingModelManager::new(dir.clone());
        let catalog = mgr.list_catalog();
        assert_eq!(catalog.len(), 4);
        assert!(
            catalog
                .iter()
                .filter(|c| c.language == "en")
                .all(|c| c.license == "Apache-2.0")
        );
        assert!(
            catalog
                .iter()
                .filter(|c| c.language == "hi")
                .all(|c| c.license == "CC-BY-4.0")
        );
        assert!(catalog.iter().all(|c| c.checksum_verified_files == 3));
        assert!(catalog.iter().all(|c| !c.downloaded));

        let general = StreamingModelManager::spec(DEFAULT_STREAMING_MODEL_ID).unwrap();
        assert_eq!(general.chunk_ms, 320);
        let sum_bytes: u64 = general.files.iter().map(|f| f.size_bytes).sum();
        assert_eq!(sum_bytes, general.total_size_bytes);

        let indian = StreamingModelManager::spec("zipformer-indian-en").unwrap();
        assert_eq!(indian.chunk_ms, 640);
        assert_eq!(
            indian.files.iter().map(|f| f.size_bytes).sum::<u64>(),
            indian.total_size_bytes
        );

        let compact = StreamingModelManager::spec("zipformer-en-20M").unwrap();
        assert_eq!(compact.chunk_ms, 320);
        assert!(compact.total_size_bytes < general.total_size_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_streaming_model_download_sha256_and_cleanup() {
        use crate::transcription::streaming_models::{StreamingModelFile, StreamingModelManager};
        use sha2::{Digest, Sha256};
        use std::sync::atomic::AtomicBool;

        let dir = make_temp_models_dir("streaming-dl");
        std::fs::create_dir_all(&dir).unwrap();
        let mgr = StreamingModelManager::new(dir.clone());

        let payload = b"fake-onnx-streaming-payload-verified";
        let mut hasher = Sha256::new();
        hasher.update(payload);
        let good_sha = format!("{:x}", hasher.finalize());

        // 1) Valid SHA-256 succeeds and atomically renames .part -> final
        let mut raw_ok = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        )
        .into_bytes();
        raw_ok.extend_from_slice(payload);
        let url_ok = spawn_one_shot_http_server(raw_ok.clone());
        let ok_spec = StreamingModelFile {
            role: "encoder".to_string(),
            filename: "encoder.onnx".to_string(),
            url: url_ok,
            size_bytes: payload.len() as u64,
            sha256: good_sha,
        };
        let part_ok = dir.join("encoder.onnx.part");
        let final_ok = dir.join("encoder.onnx");
        let cancel = AtomicBool::new(false);
        let mut statuses = Vec::new();
        mgr.download_single_file(
            "test-model",
            &ok_spec,
            &part_ok,
            &final_ok,
            0,
            payload.len() as u64,
            &cancel,
            &mut |p| statuses.push(p.status),
        )
        .expect("valid SHA-256 download should succeed");
        assert!(!part_ok.exists());
        assert_eq!(std::fs::read(&final_ok).unwrap(), payload);

        // 2) Bad SHA-256 rejects and deletes .part file
        let url_bad = spawn_one_shot_http_server(raw_ok);
        let bad_spec = StreamingModelFile {
            role: "encoder".to_string(),
            filename: "bad.onnx".to_string(),
            url: url_bad,
            size_bytes: payload.len() as u64,
            sha256: "0".repeat(64),
        };
        let part_bad = dir.join("bad.onnx.part");
        let final_bad = dir.join("bad.onnx");
        let err = mgr
            .download_single_file(
                "test-model",
                &bad_spec,
                &part_bad,
                &final_bad,
                0,
                payload.len() as u64,
                &cancel,
                &mut |_| {},
            )
            .unwrap_err();
        assert!(err.contains("SHA-256 verification failed"));
        assert!(!part_bad.exists());
        assert!(!final_bad.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_transcript_stabilizer_confirmed_prefix_casing_and_no_flicker() {
        use crate::transcription::streaming_asr::{TranscriptStabilizer, format_streaming_casing};

        assert_eq!(
            format_streaming_casing("HELLO I NEED AN API FOR CPU", true),
            "Hello I need an API for CPU"
        );
        // Mixed-case input preserved untouched.
        assert_eq!(
            format_streaming_casing("Hello, can you explain Java?", true),
            "Hello, can you explain Java?"
        );

        let mut stab = TranscriptStabilizer::new(2);
        let s1 = stab.push_partial("HELLO").unwrap();
        assert_eq!(s1.confirmed, "");
        assert_eq!(s1.provisional, "Hello");
        assert!(!s1.is_final);

        // Duplicate hypothesis suppressed (zero flicker).
        assert!(stab.push_partial("HELLO").is_none());

        let s2 = stab.push_partial("HELLO CAN YOU").unwrap();
        assert_eq!(s2.confirmed, "Hello");
        assert_eq!(s2.provisional, "can you");

        let s3 = stab.push_partial("HELLO CAN YOU EXPLAIN WHAT").unwrap();
        assert!(s3.confirmed.starts_with("Hello can you"));
        assert!(!s3.is_final);

        // Finalize promotes full utterance cleanly and advances utterance id.
        let fin = stab
            .finalize(Some("HELLO CAN YOU EXPLAIN WHAT JAVA IS"))
            .unwrap();
        assert!(fin.is_final);
        assert!(fin.provisional.is_empty());
        assert!(fin.full.starts_with("Hello can you"));
        assert!(fin.full.ends_with("java is"));
        assert_eq!(stab.utterance_id(), 2);

        // Overlap from end of previous finalized utterance is stripped from the next utterance.
        // Zipformer ALL-CAPS input is sentence-cased cleanly after overlap stripping.
        let next = stab.push_partial("JAVA IS VERY FAST").unwrap();
        assert_eq!(next.full, "Very fast");
    }

    #[test]
    fn test_streaming_worker_end_to_end_incremental_and_source_isolation() {
        use crate::audio::PcmFrame;
        use crate::transcription::streaming_asr::{
            AsrEngineKind, AsrError, AsrStream, RawStreamHypothesis,
        };
        use crate::transcription::streaming_worker::run_streaming_source_worker;
        use std::sync::atomic::AtomicBool;
        use std::sync::{Arc, mpsc};
        use std::time::Instant;

        struct MockStream {
            source: String,
            steps: usize,
            finished: bool,
            script: Vec<RawStreamHypothesis>,
            resets: usize,
        }

        impl AsrStream for MockStream {
            fn source(&self) -> &str {
                &self.source
            }
            fn accept_waveform(
                &mut self,
                sample_rate: u32,
                _samples: &[f32],
            ) -> Result<(), AsrError> {
                assert_eq!(sample_rate, 16000);
                Ok(())
            }
            fn input_finished(&mut self) {
                self.finished = true;
            }
            fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError> {
                let idx = self.steps;
                self.steps += 1;
                if let Some(h) = self.script.get(idx) {
                    return Ok(Some(h.clone()));
                }
                Ok(None)
            }
            fn is_endpoint(&self) -> bool {
                false
            }
            fn reset(&mut self) {
                self.resets += 1;
            }
        }

        let mic_script = vec![
            RawStreamHypothesis {
                text: "HELLO".into(),
                is_endpoint: false,
            },
            RawStreamHypothesis {
                text: "HELLO CAN YOU".into(),
                is_endpoint: false,
            },
            RawStreamHypothesis {
                text: "HELLO CAN YOU EXPLAIN".into(),
                is_endpoint: false,
            },
            RawStreamHypothesis {
                text: "HELLO CAN YOU EXPLAIN JAVA".into(),
                is_endpoint: true,
            },
        ];
        let sys_script = vec![
            RawStreamHypothesis {
                text: "JAVA IS".into(),
                is_endpoint: false,
            },
            RawStreamHypothesis {
                text: "JAVA IS A LANGUAGE".into(),
                is_endpoint: true,
            },
        ];

        let (mic_tx, mic_rx) = mpsc::channel();
        let (sys_tx, sys_rx) = mpsc::channel();
        // Feed 48 kHz frames (4800 samples = 100 ms each) to verify continuous resampling.
        for _ in 0..4 {
            mic_tx
                .send(PcmFrame {
                    samples: vec![0.1f32; 4800],
                    sample_rate: 48000,
                    captured_at: Some(Instant::now()),
                })
                .unwrap();
        }
        drop(mic_tx);
        for _ in 0..2 {
            sys_tx
                .send(PcmFrame {
                    samples: vec![0.1f32; 4800],
                    sample_rate: 48000,
                    captured_at: Some(Instant::now()),
                })
                .unwrap();
        }
        drop(sys_tx);

        let running_mic = Arc::new(AtomicBool::new(true));
        let running_sys = Arc::new(AtomicBool::new(true));
        let mut mic_events = Vec::new();
        let mut sys_events = Vec::new();

        let mic_stats = run_streaming_source_worker(
            "microphone",
            "en",
            AsrEngineKind::SherpaOnnxStreaming,
            mic_rx,
            running_mic,
            Box::new(MockStream {
                source: "microphone".into(),
                steps: 0,
                finished: false,
                script: mic_script,
                resets: 0,
            }),
            |res, _| mic_events.push(res),
            |_, err| panic!("unexpected mic error: {}", err),
        );
        let sys_stats = run_streaming_source_worker(
            "system",
            "en",
            AsrEngineKind::SherpaOnnxStreaming,
            sys_rx,
            running_sys,
            Box::new(MockStream {
                source: "system".into(),
                steps: 0,
                finished: false,
                script: sys_script,
                resets: 0,
            }),
            |res, _| sys_events.push(res),
            |_, err| panic!("unexpected sys error: {}", err),
        );

        // Incremental partials appeared BEFORE endpoint finalization.
        assert_eq!(mic_stats.partial_updates_emitted, 3);
        assert_eq!(mic_stats.final_segments_emitted, 1);
        assert!(mic_events.iter().all(|e| e.source == "microphone"));
        assert!(!mic_events[0].is_final);
        assert_eq!(mic_events[0].full_text, "Hello");
        assert!(mic_events.last().unwrap().is_final);
        assert_eq!(
            mic_events.last().unwrap().utterance_id,
            mic_events[0].utterance_id
        );
        assert_eq!(
            mic_events.last().unwrap().full_text,
            "Hello can you explain java"
        );

        // System audio stayed completely independent from microphone.
        assert_eq!(sys_stats.partial_updates_emitted, 1);
        assert_eq!(sys_stats.final_segments_emitted, 1);
        assert!(sys_events.iter().all(|e| e.source == "system"));
        assert_eq!(sys_events.last().unwrap().full_text, "Java is a language");
    }

    #[test]
    fn test_sherpa_engine_missing_model_and_state_download_isolation() {
        use crate::commands::transcription::AppState;
        use crate::transcription::sherpa_engine::SherpaOnnxEngine;
        use crate::transcription::streaming_asr::{AsrConfig, AsrError};
        use crate::transcription::streaming_models::{
            ResolvedStreamingModelPaths, StreamingModelManager,
        };
        use std::path::PathBuf;
        use std::sync::atomic::Ordering;

        let spec = StreamingModelManager::spec("zipformer-en-2023-06-26").unwrap();
        let fake = ResolvedStreamingModelPaths {
            model_dir: PathBuf::from("nonexistent-dir"),
            encoder: PathBuf::from("nonexistent-dir/encoder.onnx"),
            decoder: PathBuf::from("nonexistent-dir/decoder.onnx"),
            joiner: PathBuf::from("nonexistent-dir/joiner.onnx"),
            tokens: PathBuf::from("nonexistent-dir/tokens.txt"),
            spec,
        };
        let cfg = AsrConfig::for_sherpa("zipformer-en-2023-06-26", "nonexistent-dir", 320);
        match SherpaOnnxEngine::from_resolved_paths(&fake, cfg) {
            Err(AsrError::ModelNotFound(_)) => {}
            _ => panic!("expected AsrError::ModelNotFound"),
        }

        let state = AppState::new();
        assert!(state.try_begin_streaming_pipeline_start().is_err());

        let s_flag = state
            .register_streaming_download("zipformer-en-2023-06-26")
            .unwrap();
        assert!(
            state
                .register_streaming_download("zipformer-en-2023-06-26")
                .is_err()
        );
        let w_flag = state.register_download("base").unwrap();
        assert!(
            state
                .cancel_streaming_download("zipformer-en-2023-06-26")
                .unwrap()
        );
        assert!(s_flag.load(Ordering::SeqCst));
        assert!(!w_flag.load(Ordering::SeqCst));
    }

    #[test]
    #[ignore = "Requires locally downloaded sherpa-onnx streaming model"]
    fn test_real_sherpa_model_init_probe() {
        use crate::transcription::sherpa_engine::SherpaOnnxEngine;
        use crate::transcription::streaming_asr::{AsrConfig, StreamingAsrEngine};
        use crate::transcription::streaming_models::{
            DEFAULT_STREAMING_MODEL_ID, StreamingModelManager,
        };
        use std::path::PathBuf;
        use std::time::Instant;

        let local_app_data = std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA missing");
        let models_dir = PathBuf::from(local_app_data)
            .join("com.aidesktop.copilot")
            .join("models");
        let mgr = StreamingModelManager::new(models_dir);
        let t0 = Instant::now();
        eprintln!("[probe] resolving model {}", DEFAULT_STREAMING_MODEL_ID);
        let resolved = mgr
            .resolve_model_paths(DEFAULT_STREAMING_MODEL_ID)
            .expect("resolve_model_paths failed");
        eprintln!(
            "[probe] resolved in {:?}: {}",
            t0.elapsed(),
            resolved.model_dir.display()
        );
        let cfg = AsrConfig::for_sherpa(
            &resolved.spec.id,
            &resolved.model_dir.display().to_string(),
            resolved.spec.chunk_ms,
        );
        let t1 = Instant::now();
        eprintln!(
            "[probe] calling SherpaOnnxEngine::from_resolved_paths (threads={})",
            cfg.num_threads
        );
        let eng = SherpaOnnxEngine::from_resolved_paths(&resolved, cfg)
            .expect("SherpaOnnxEngine::from_resolved_paths failed");
        eprintln!("[probe] engine ready in {:?}!", t1.elapsed());
        let mut stream = eng
            .create_stream("microphone")
            .expect("create_stream failed");
        eprintln!("[probe] stream created, feeding 500ms silence...");
        stream.accept_waveform(16000, &vec![0.0f32; 8000]).unwrap();
        let hyp = stream.decode_available().expect("decode_available failed");
        eprintln!("[probe] decode_available returned: {:?}", hyp);
    }

    #[test]
    fn test_streaming_init_validation_missing_empty_and_bad_tokens() {
        use crate::transcription::sherpa_engine::{
            is_conflicting_system_ort_path, validate_streaming_model_files,
        };
        use crate::transcription::streaming_asr::AsrError;
        use crate::transcription::streaming_models::{
            ResolvedStreamingModelPaths, StreamingModelManager,
        };

        assert!(is_conflicting_system_ort_path(
            r"C:\WINDOWS\System32\onnxruntime.dll"
        ));
        assert!(is_conflicting_system_ort_path(
            r"C:\Windows\SysWOW64\onnxruntime.dll"
        ));
        assert!(!is_conflicting_system_ort_path(
            r"C:\Apps\Nexora\onnxruntime.dll"
        ));

        let dir = make_temp_models_dir("sherpa-validate");
        std::fs::create_dir_all(&dir).unwrap();
        let enc = dir.join("enc.onnx");
        let dec = dir.join("dec.onnx");
        let joi = dir.join("joi.onnx");
        let tok = dir.join("tokens.txt");
        let spec = StreamingModelManager::spec("zipformer-en-2023-06-26").unwrap();

        let paths = ResolvedStreamingModelPaths {
            model_dir: dir.clone(),
            encoder: enc.clone(),
            decoder: dec.clone(),
            joiner: joi.clone(),
            tokens: tok.clone(),
            spec,
        };

        // Missing file -> ModelNotFound
        assert!(matches!(
            validate_streaming_model_files(&paths),
            Err(AsrError::ModelNotFound(_))
        ));

        // Empty 0-byte file -> ModelInitFailed
        std::fs::write(&enc, b"").unwrap();
        std::fs::write(&dec, b"ok").unwrap();
        std::fs::write(&joi, b"ok").unwrap();
        std::fs::write(&tok, b"<blk> 0\n").unwrap();
        assert!(matches!(
            validate_streaming_model_files(&paths),
            Err(AsrError::ModelInitFailed(_))
        ));

        // Empty/whitespace tokens.txt -> ModelInitFailed
        std::fs::write(&enc, b"ok").unwrap();
        std::fs::write(&tok, b"   \n\n").unwrap();
        assert!(matches!(
            validate_streaming_model_files(&paths),
            Err(AsrError::ModelInitFailed(_))
        ));

        // Valid files -> Ok
        std::fs::write(&tok, b"<blk> 0\nA 1\n").unwrap();
        assert!(validate_streaming_model_files(&paths).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_init_streaming_asr_with_loader_lifecycle_errors_and_timeout() {
        use crate::commands::transcription::{AppState, init_streaming_asr_with_loader};
        use crate::transcription::streaming_asr::{
            AsrEngineKind, AsrError, AsrStream, RawStreamHypothesis, StreamingAsrEngine,
        };
        use std::sync::Arc;
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        struct FakeStream;
        impl AsrStream for FakeStream {
            fn source(&self) -> &str {
                "fake"
            }
            fn accept_waveform(&mut self, _: u32, _: &[f32]) -> Result<(), AsrError> {
                Ok(())
            }
            fn input_finished(&mut self) {}
            fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError> {
                Ok(None)
            }
            fn is_endpoint(&self) -> bool {
                false
            }
            fn reset(&mut self) {}
        }

        struct FakeEngine {
            fail_stream: bool,
        }
        impl StreamingAsrEngine for FakeEngine {
            fn kind(&self) -> AsrEngineKind {
                AsrEngineKind::SherpaOnnxStreaming
            }
            fn model_id(&self) -> &str {
                "zipformer-en-2023-06-26"
            }
            fn chunk_ms(&self) -> u32 {
                320
            }
            fn chunk_samples(&self) -> usize {
                5120
            }
            fn create_stream(&self, source: &str) -> Result<Box<dyn AsrStream>, AsrError> {
                if self.fail_stream && source.contains("sys") {
                    return Err(AsrError::StreamInitFailed("simulated sys failure".into()));
                }
                Ok(Box::new(FakeStream))
            }
        }

        let state = AppState::new();

        // 1) Duplicate init blocked while streaming_initializing is true
        state.streaming_initializing.store(true, Ordering::SeqCst);
        let dup_err = init_streaming_asr_with_loader(
            &state,
            "zipformer-en-2023-06-26",
            Duration::from_secs(2),
            |_, _| {},
            || Ok(Arc::new(FakeEngine { fail_stream: false })),
        )
        .unwrap_err();
        assert!(dup_err.contains("already in progress"));
        state.streaming_initializing.store(false, Ordering::SeqCst);

        // 2) Loader error resets flag cleanly
        let mut stages = Vec::new();
        let err = init_streaming_asr_with_loader(
            &state,
            "zipformer-en-2023-06-26",
            Duration::from_secs(2),
            |st, _| stages.push(st.to_string()),
            || Err("dll load failed".to_string()),
        )
        .unwrap_err();
        assert!(err.contains("dll load failed"));
        assert!(!state.streaming_initializing.load(Ordering::SeqCst));
        assert_eq!(stages.last().map(String::as_str), Some("failed"));

        // 3) Panic inside loader is caught and resets flag
        let panic_err = init_streaming_asr_with_loader(
            &state,
            "zipformer-en-2023-06-26",
            Duration::from_secs(2),
            |_, _| {},
            || panic!("native loader boom"),
        )
        .unwrap_err();
        assert!(panic_err.contains("panicked"));
        assert!(!state.streaming_initializing.load(Ordering::SeqCst));

        // 4) Timeout prevents permanent hang and resets flag
        let timeout_err = init_streaming_asr_with_loader(
            &state,
            "zipformer-en-2023-06-26",
            Duration::from_millis(80),
            |_, _| {},
            || {
                std::thread::sleep(Duration::from_millis(350));
                Ok(Arc::new(FakeEngine { fail_stream: false }))
            },
        )
        .unwrap_err();
        assert!(timeout_err.contains("timed out"));
        assert!(!state.streaming_initializing.load(Ordering::SeqCst));

        // 5) Stream probe failure rejects before storing engine
        let probe_err = init_streaming_asr_with_loader(
            &state,
            "zipformer-en-2023-06-26",
            Duration::from_secs(2),
            |_, _| {},
            || Ok(Arc::new(FakeEngine { fail_stream: true })),
        )
        .unwrap_err();
        assert!(probe_err.contains("stream probe failed"));
        assert!(state.streaming_engine.lock().unwrap().is_none());

        // 6) Success reaches ready and repeated call is a clean no-op
        let mut ok_stages = Vec::new();
        init_streaming_asr_with_loader(
            &state,
            "zipformer-en-2023-06-26",
            Duration::from_secs(2),
            |st, _| ok_stages.push(st.to_string()),
            || Ok(Arc::new(FakeEngine { fail_stream: false })),
        )
        .expect("init should succeed");
        assert_eq!(
            ok_stages,
            vec![
                "requested",
                "recognizer_starting",
                "recognizer_ready",
                "stream_verified",
                "ready"
            ]
        );
        assert!(state.streaming_engine.lock().unwrap().is_some());
        assert!(!state.streaming_initializing.load(Ordering::SeqCst));

        init_streaming_asr_with_loader(
            &state,
            "zipformer-en-2023-06-26",
            Duration::from_secs(2),
            |_, _| {},
            || Err("should not reload already-loaded model".into()),
        )
        .expect("repeated init of same model should be a no-op");
    }

    #[test]
    fn test_streaming_model_manager_safe_inside_tokio_async_context() {
        use crate::commands::transcription::{AppState, init_streaming_asr_with_loader};
        use crate::transcription::streaming_asr::{
            AsrEngineKind, AsrError, AsrStream, RawStreamHypothesis, StreamingAsrEngine,
        };
        use crate::transcription::streaming_models::{
            DEFAULT_STREAMING_MODEL_ID, StreamingModelManager,
        };
        use std::sync::Arc;
        use std::time::Duration;

        struct NoopStream;
        impl AsrStream for NoopStream {
            fn source(&self) -> &str {
                "noop"
            }
            fn accept_waveform(&mut self, _: u32, _: &[f32]) -> Result<(), AsrError> {
                Ok(())
            }
            fn input_finished(&mut self) {}
            fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError> {
                Ok(None)
            }
            fn is_endpoint(&self) -> bool {
                false
            }
            fn reset(&mut self) {}
        }
        struct NoopEngine;
        impl StreamingAsrEngine for NoopEngine {
            fn kind(&self) -> AsrEngineKind {
                AsrEngineKind::SherpaOnnxStreaming
            }
            fn model_id(&self) -> &str {
                DEFAULT_STREAMING_MODEL_ID
            }
            fn chunk_ms(&self) -> u32 {
                320
            }
            fn chunk_samples(&self) -> usize {
                5120
            }
            fn create_stream(&self, _: &str) -> Result<Box<dyn AsrStream>, AsrError> {
                Ok(Box::new(NoopStream))
            }
        }

        let dir = make_temp_models_dir("tokio-async-safe");
        std::fs::create_dir_all(&dir).unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();

        // Previously panicked on tokio-rt-worker because StreamingModelManager::new()
        // eagerly created and dropped reqwest::blocking::Client inside async context.
        rt.block_on(async {
            let mgr = StreamingModelManager::new(dir.clone());
            let catalog = mgr.list_catalog();
            assert_eq!(catalog.len(), 4);
            assert!(mgr.resolve_model_paths(DEFAULT_STREAMING_MODEL_ID).is_err());
            drop(mgr);

            // Repeated init & failure cleanup inside async context must never panic.
            let state = AppState::new();
            let err = init_streaming_asr_with_loader(
                &state,
                DEFAULT_STREAMING_MODEL_ID,
                Duration::from_secs(2),
                |_, _| {},
                || Err("simulated failure".into()),
            )
            .unwrap_err();
            assert!(err.contains("simulated failure"));

            let mut stages = Vec::new();
            init_streaming_asr_with_loader(
                &state,
                DEFAULT_STREAMING_MODEL_ID,
                Duration::from_secs(2),
                |s, _| stages.push(s.to_string()),
                || Ok(Arc::new(NoopEngine)),
            )
            .expect("async-context init should succeed without runtime panic");
            assert_eq!(stages.last().map(String::as_str), Some("ready"));
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "Requires locally downloaded sherpa-onnx streaming model"]
    fn test_real_sherpa_init_from_tokio_async_context_reaches_ready() {
        use crate::commands::transcription::{AppState, init_streaming_asr_with_loader};
        use crate::transcription::sherpa_engine::SherpaOnnxEngine;
        use crate::transcription::streaming_asr::{AsrConfig, StreamingAsrEngine};
        use crate::transcription::streaming_models::{
            DEFAULT_STREAMING_MODEL_ID, StreamingModelManager,
        };
        use std::path::PathBuf;
        use std::sync::Arc;
        use std::time::Duration;

        let local_app_data = std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA missing");
        let models_dir = PathBuf::from(local_app_data)
            .join("com.aidesktop.copilot")
            .join("models");

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();

        let stages = rt.block_on(async {
            // Exact path executed inside `init_streaming_asr_command`:
            let resolved = StreamingModelManager::new(models_dir)
                .resolve_model_paths(DEFAULT_STREAMING_MODEL_ID)
                .expect("resolve_model_paths failed inside tokio runtime");
            let cfg = AsrConfig::for_sherpa(
                &resolved.spec.id,
                &resolved.model_dir.display().to_string(),
                resolved.spec.chunk_ms,
            );
            let state = AppState::new();
            let mut stages = Vec::new();
            init_streaming_asr_with_loader(
                &state,
                DEFAULT_STREAMING_MODEL_ID,
                Duration::from_secs(45),
                |s, _| stages.push(s.to_string()),
                move || {
                    SherpaOnnxEngine::from_resolved_paths(&resolved, cfg)
                        .map(|e| Arc::new(e) as Arc<dyn StreamingAsrEngine>)
                        .map_err(|e| e.to_string())
                },
            )
            .expect("real streaming init from tokio async context must reach ready");
            assert!(state.streaming_engine.lock().unwrap().is_some());
            // Repeated call on already-loaded engine must stay ready with zero reload.
            init_streaming_asr_with_loader(
                &state,
                DEFAULT_STREAMING_MODEL_ID,
                Duration::from_secs(5),
                |s, _| stages.push(format!("repeat:{}", s)),
                || Err("must not reload".into()),
            )
            .expect("repeated init should be a no-op");
            stages
        });

        eprintln!("[async-probe] stages={:?}", stages);
        assert!(stages.contains(&"ready".to_string()));
        assert!(stages.contains(&"stream_verified".to_string()));
        assert!(stages.contains(&"repeat:ready".to_string()));
    }

    #[test]
    fn test_rolling_latency_percentiles_and_duplicate_suppression_counter() {
        use crate::transcription::streaming_asr::TranscriptStabilizer;
        use crate::transcription::streaming_worker::RollingLatencyWindow;

        let mut win = RollingLatencyWindow::new(5);
        assert_eq!(win.percentiles().count, 0);
        for v in [10u64, 50, 20, 40, 30] {
            win.push(v);
        }
        let p = win.percentiles();
        assert_eq!(p.count, 5);
        assert_eq!(p.p50_ms, 30);
        assert_eq!(p.p90_ms, 40);
        assert_eq!(p.p95_ms, 40);
        assert_eq!(p.max_ms, 50);

        // Rolling eviction keeps only last 5 samples.
        win.push(100);
        let p2 = win.percentiles();
        assert_eq!(p2.count, 5);
        assert_eq!(p2.max_ms, 100);

        let mut stab = TranscriptStabilizer::new(2);
        assert!(stab.push_partial("HELLO WORLD").is_some());
        assert!(stab.push_partial("HELLO WORLD").is_none());
        assert!(stab.push_partial("HELLO WORLD").is_none());
        assert_eq!(stab.duplicate_updates_suppressed(), 2);
    }

    #[test]
    fn test_streaming_source_failure_isolation() {
        use crate::audio::PcmFrame;
        use crate::transcription::streaming_asr::{
            AsrEngineKind, AsrError, AsrStream, RawStreamHypothesis,
        };
        use crate::transcription::streaming_worker::run_streaming_source_worker;
        use std::sync::atomic::AtomicBool;
        use std::sync::{Arc, mpsc};
        use std::time::Instant;

        struct FailingStream;
        impl AsrStream for FailingStream {
            fn source(&self) -> &str {
                "microphone"
            }
            fn accept_waveform(&mut self, _: u32, _: &[f32]) -> Result<(), AsrError> {
                Err(AsrError::InferenceFailed("mic device failed".into()))
            }
            fn input_finished(&mut self) {}
            fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError> {
                Ok(None)
            }
            fn is_endpoint(&self) -> bool {
                false
            }
            fn reset(&mut self) {}
        }

        struct HealthyStream {
            step: usize,
        }
        impl AsrStream for HealthyStream {
            fn source(&self) -> &str {
                "system"
            }
            fn accept_waveform(&mut self, _: u32, _: &[f32]) -> Result<(), AsrError> {
                Ok(())
            }
            fn input_finished(&mut self) {}
            fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError> {
                self.step += 1;
                if self.step == 1 {
                    Ok(Some(RawStreamHypothesis {
                        text: "SYSTEM OK".into(),
                        is_endpoint: true,
                    }))
                } else {
                    Ok(None)
                }
            }
            fn is_endpoint(&self) -> bool {
                false
            }
            fn reset(&mut self) {}
        }

        let (m_tx, m_rx) = mpsc::channel();
        let (s_tx, s_rx) = mpsc::channel();
        m_tx.send(PcmFrame {
            samples: vec![0.1; 1600],
            sample_rate: 16000,
            captured_at: Some(Instant::now()),
        })
        .unwrap();
        drop(m_tx);
        s_tx.send(PcmFrame {
            samples: vec![0.1; 1600],
            sample_rate: 16000,
            captured_at: Some(Instant::now()),
        })
        .unwrap();
        drop(s_tx);

        let r_m = Arc::new(AtomicBool::new(true));
        let r_s = Arc::new(AtomicBool::new(true));

        let h_m = std::thread::spawn(move || {
            let mut errs = Vec::new();
            run_streaming_source_worker(
                "microphone",
                "en",
                AsrEngineKind::SherpaOnnxStreaming,
                m_rx,
                r_m,
                Box::new(FailingStream),
                |_, _| {},
                |src, e| errs.push((src.to_string(), e)),
            );
            errs
        });
        let h_s = std::thread::spawn(move || {
            let mut results = Vec::new();
            let mut errs = Vec::new();
            run_streaming_source_worker(
                "system",
                "en",
                AsrEngineKind::SherpaOnnxStreaming,
                s_rx,
                r_s,
                Box::new(HealthyStream { step: 0 }),
                |res, _| results.push(res.full_text),
                |_, e| errs.push(e),
            );
            (results, errs)
        });

        let m_errs = h_m.join().unwrap();
        let (s_res, s_errs) = h_s.join().unwrap();
        assert!(!m_errs.is_empty());
        assert_eq!(m_errs[0].0, "microphone");
        assert!(s_errs.is_empty());
        assert_eq!(s_res, vec!["System OK".to_string()]);
    }

    #[test]
    #[ignore = "Requires locally downloaded zipformer-en-2023-06-26, ggml-base.bin, and WAV bench fixtures"]
    fn test_phase4_streaming_benchmark_suite() {
        use crate::audio::PcmFrame;
        use crate::transcription::engine::{DecodingConfig, TranscriptionEngine};
        use crate::transcription::sherpa_engine::SherpaOnnxEngine;
        use crate::transcription::streaming_asr::{AsrConfig, AsrEngineKind, StreamingAsrEngine};
        use crate::transcription::streaming_models::{
            DEFAULT_STREAMING_MODEL_ID, StreamingModelManager,
        };
        use crate::transcription::streaming_worker::{
            RollingLatencyWindow, StreamingWorkerConfig, run_streaming_source_worker_with_config,
        };
        use std::path::{Path, PathBuf};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};
        use std::time::{Duration, Instant};

        fn load_wav_16k_mono_f32(path: &Path) -> Vec<f32> {
            let bytes = std::fs::read(path).expect("failed to read wav fixture");
            assert!(bytes.len() > 44, "wav too short");
            let data = &bytes[44..];
            data.chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
                .collect()
        }

        fn norm_for_wer(s: &str) -> String {
            s.chars()
                .map(|c| {
                    if c.is_alphanumeric() || c.is_whitespace() {
                        c.to_ascii_lowercase()
                    } else {
                        ' '
                    }
                })
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        }

        fn run_paced_case(
            eng: &Arc<SherpaOnnxEngine>,
            source: &str,
            pcm: &[f32],
            worker_cfg: StreamingWorkerConfig,
            paced: bool,
        ) -> (
            String,
            Option<u64>,
            Option<u64>,
            f64,
            u64,
            u64,
            u64,
            RollingLatencyWindow,
            RollingLatencyWindow,
            RollingLatencyWindow,
        ) {
            let stream = eng.create_stream(source).expect("create_stream failed");
            let (tx, rx) = mpsc::channel();
            let running = Arc::new(AtomicBool::new(true));
            let running_f = Arc::clone(&running);
            let samples_owned = pcm.to_vec();

            let feeder = std::thread::spawn(move || {
                // Feed 100 ms chunks (1600 samples @ 16 kHz).
                for chunk in samples_owned.chunks(1600) {
                    if !running_f.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = tx.send(PcmFrame {
                        samples: chunk.to_vec(),
                        sample_rate: 16000,
                        captured_at: Some(Instant::now()),
                    });
                    if paced {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                drop(tx);
            });

            let mut infer_win = RollingLatencyWindow::new(512);
            let mut upd_win = RollingLatencyWindow::new(512);
            let mut q_win = RollingLatencyWindow::new(512);
            let mut ttft_ms: Option<u64> = None;
            let mut final_ms: Option<u64> = None;
            let mut finals = Vec::new();
            let mut seen_utt = 0u64;

            let stats = run_streaming_source_worker_with_config(
                source,
                "en",
                AsrEngineKind::SherpaOnnxStreaming,
                worker_cfg,
                rx,
                running,
                stream,
                |res, _| {
                    infer_win.push(res.inference_ms);
                    q_win.push(res.queue_wait_ms);
                    if let Some(ui) = res.update_interval_ms {
                        upd_win.push(ui);
                    }
                    if res.utterance_id > seen_utt && !res.is_final {
                        seen_utt = res.utterance_id;
                        if ttft_ms.is_none() {
                            ttft_ms = res.end_to_end_ms;
                        }
                    }
                    if res.is_final {
                        final_ms = res.end_to_end_ms;
                        finals.push(res.full_text);
                    }
                },
                |src, err| eprintln!("[bench-err] {}: {}", src, err),
            );
            let _ = feeder.join();

            let rtf = if stats.total_audio_ms > 0 {
                (stats.total_inference_ns as f64 / 1_000_000.0) / stats.total_audio_ms as f64
            } else {
                0.0
            };
            (
                finals.join(" "),
                ttft_ms,
                final_ms,
                rtf,
                stats.partial_updates_emitted,
                stats.final_segments_emitted,
                stats.duplicate_updates_suppressed,
                infer_win,
                upd_win,
                q_win,
            )
        }

        let Some(bench_dir) = std::env::var_os("NEXORA_EN_BENCH_DIR").map(PathBuf::from) else {
            eprintln!("EN_BENCH_SKIPPED: set NEXORA_EN_BENCH_DIR to local WAV fixture folder");
            return;
        };
        let local_app_data = std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA missing");
        let models_dir = PathBuf::from(local_app_data)
            .join("com.aidesktop.copilot")
            .join("models");

        let fixtures: &[(&str, &str)] = &[
            ("short_2_5s.wav", "Hello, can you explain what Java is?"),
            (
                "normal_5_15s.wav",
                "Can you walk through how a REST API uses HTTP, JSON, and SQL to serve requests on a modern CPU?",
            ),
            (
                "long_15_30s.wav",
                "In a distributed backend service, how do you prevent cascading failures when a downstream database slows down? Please explain circuit breakers, timeouts, bounded queues, and graceful fallback strategies, and describe how you would measure latency percentiles like P50, P90, and P95 in production without logging private user data.",
            ),
            (
                "pauses.wav",
                "First let us review the architecture. Then we will measure streaming latency and accuracy.",
            ),
            (
                "slow_rate.wav",
                "Hello, can you explain the difference between a thread and a process on Windows?",
            ),
            (
                "fast_rate.wav",
                "Hello, can you explain the difference between a thread and a process on Windows?",
            ),
            (
                "noisy_15db.wav",
                "Can you walk through how a REST API uses HTTP, JSON, and SQL to serve requests on a modern CPU?",
            ),
        ];

        let resolved = StreamingModelManager::new(models_dir.clone())
            .resolve_model_paths(DEFAULT_STREAMING_MODEL_ID)
            .expect("zipformer-en-2023-06-26 must be downloaded");

        // 1) Optimized paced real-time run (using AsrConfig::optimal_streaming_threads() = 1, step=100ms, confirm=2)
        let opt_threads = AsrConfig::optimal_streaming_threads();
        eprintln!(
            "\n=== PHASE 4 BENCHMARK: AFTER (threads={opt_threads}, step=100ms, confirm=2) ==="
        );
        let cfg = AsrConfig::for_sherpa(
            &resolved.spec.id,
            &resolved.model_dir.display().to_string(),
            resolved.spec.chunk_ms,
        );
        let t_init = Instant::now();
        let eng = Arc::new(SherpaOnnxEngine::from_resolved_paths(&resolved, cfg).unwrap());
        eprintln!(
            "INIT_MS(threads={opt_threads})={}",
            t_init.elapsed().as_millis()
        );

        for (file, gt) in fixtures {
            let pcm = load_wav_16k_mono_f32(&bench_dir.join(file));
            let dur_s = pcm.len() as f64 / 16000.0;
            let (hyp, ttft, fin, rtf, partials, finals, dups, infer_w, upd_w, q_w) = run_paced_case(
                &eng,
                "microphone",
                &pcm,
                StreamingWorkerConfig::default(),
                true,
            );
            let wer = compute_wer(&norm_for_wer(gt), &norm_for_wer(&hyp));
            let ip = infer_w.percentiles();
            let up = upd_w.percentiles();
            let qp = q_w.percentiles();
            eprintln!(
                "CASE={file} dur={dur_s:.2}s ttft={ttft:?}ms fin={fin:?}ms rtf={rtf:.4} wer={:.2}% partials={partials} finals={finals} dups={dups} infer(p50/p90/p95/max)={}/{}/{}/{}ms upd(p50/p90/p95)={}/{}/{}ms q(p50/p95)={}/{}ms",
                wer * 100.0,
                ip.p50_ms,
                ip.p90_ms,
                ip.p95_ms,
                ip.max_ms,
                up.p50_ms,
                up.p90_ms,
                up.p95_ms,
                qp.p50_ms,
                qp.p95_ms,
            );
            if *file == "normal_5_15s.wav" {
                eprintln!(
                    "NORMAL_HYP_WORDS={}",
                    norm_for_wer(&hyp).split_whitespace().count()
                );
                eprintln!(
                    "NORMAL_GT_WORDS={}",
                    norm_for_wer(gt).split_whitespace().count()
                );
                eprintln!("NORMAL_SAMPLE_HYP={hyp}");
            }
        }

        // 2) Thread-count & step-size & confirm sweep (offline burst for clean RTF/WER, paced for TTFT/upd)
        eprintln!("\n=== SWEEP: THREADS & STEP SIZE & CONFIRM ===");
        let sweep_pcm = load_wav_16k_mono_f32(&bench_dir.join("normal_5_15s.wav"));
        let sweep_gt = fixtures[1].1;
        for threads in [1i32, 2, 4] {
            let mut c = AsrConfig::for_sherpa(
                &resolved.spec.id,
                &resolved.model_dir.display().to_string(),
                resolved.spec.chunk_ms,
            );
            c.num_threads = threads;
            let ti = Instant::now();
            let e = Arc::new(SherpaOnnxEngine::from_resolved_paths(&resolved, c).unwrap());
            let init_ms = ti.elapsed().as_millis();
            for step in [1600usize, 3200, 5120] {
                let (hyp, ttft, fin, rtf, partials, finals, dups, infer_w, upd_w, _) =
                    run_paced_case(
                        &e,
                        "microphone",
                        &sweep_pcm,
                        StreamingWorkerConfig {
                            step_samples: step,
                            confirm_after_updates: 2,
                        },
                        true,
                    );
                let wer = compute_wer(&norm_for_wer(sweep_gt), &norm_for_wer(&hyp));
                let ip = infer_w.percentiles();
                let up = upd_w.percentiles();
                eprintln!(
                    "SWEEP thr={threads} init={init_ms}ms step={step} ttft={ttft:?}ms fin={fin:?}ms rtf={rtf:.4} wer={:.2}% partials={partials} finals={finals} dups={dups} infer_p50/p95={}/{}ms upd_p50/p95={}/{}ms",
                    wer * 100.0,
                    ip.p50_ms,
                    ip.p95_ms,
                    up.p50_ms,
                    up.p95_ms,
                );
            }
        }

        // 3) Confirm-after-updates sweep (1 vs 2)
        eprintln!("\n=== SWEEP: CONFIRM_AFTER_UPDATES (threads=2, step=1600) ===");
        for confirm in [1usize, 2] {
            let (hyp, ttft, fin, rtf, partials, finals, dups, _, upd_w, _) = run_paced_case(
                &eng,
                "microphone",
                &sweep_pcm,
                StreamingWorkerConfig {
                    step_samples: 1600,
                    confirm_after_updates: confirm,
                },
                true,
            );
            let wer = compute_wer(&norm_for_wer(sweep_gt), &norm_for_wer(&hyp));
            let up = upd_w.percentiles();
            eprintln!(
                "CONFIRM={confirm} ttft={ttft:?}ms fin={fin:?}ms rtf={rtf:.4} wer={:.2}% partials={partials} finals={finals} dups={dups} upd_p50={}",
                wer * 100.0,
                up.p50_ms
            );
        }

        // 4) Simultaneous dual-source real-time replay (mic + system concurrently)
        eprintln!("\n=== DUAL-SOURCE CONCURRENT REAL-TIME REPLAY (threads={opt_threads}) ===");
        let mic_pcm = load_wav_16k_mono_f32(&bench_dir.join("normal_5_15s.wav"));
        let sys_pcm = load_wav_16k_mono_f32(&bench_dir.join("pauses.wav"));
        let eng_mic = Arc::clone(&eng);
        let eng_sys = Arc::clone(&eng);
        let h_mic = std::thread::spawn(move || {
            run_paced_case(
                &eng_mic,
                "microphone",
                &mic_pcm,
                StreamingWorkerConfig::default(),
                true,
            )
        });
        let h_sys = std::thread::spawn(move || {
            run_paced_case(
                &eng_sys,
                "system",
                &sys_pcm,
                StreamingWorkerConfig::default(),
                true,
            )
        });
        let (m_hyp, m_ttft, m_fin, m_rtf, m_p, m_f, m_d, m_iw, m_uw, m_qw) = h_mic.join().unwrap();
        let (s_hyp, s_ttft, s_fin, s_rtf, s_p, s_f, s_d, s_iw, s_uw, s_qw) = h_sys.join().unwrap();
        eprintln!(
            "DUAL MIC ttft={m_ttft:?}ms fin={m_fin:?}ms rtf={m_rtf:.4} wer={:.2}% p={m_p} f={m_f} d={m_d} infer_p95={}ms upd_p50={}ms q_p95={}ms",
            compute_wer(&norm_for_wer(fixtures[1].1), &norm_for_wer(&m_hyp)) * 100.0,
            m_iw.percentiles().p95_ms,
            m_uw.percentiles().p50_ms,
            m_qw.percentiles().p95_ms,
        );
        eprintln!(
            "DUAL SYS ttft={s_ttft:?}ms fin={s_fin:?}ms rtf={s_rtf:.4} wer={:.2}% p={s_p} f={s_f} d={s_d} infer_p95={}ms upd_p50={}ms q_p95={}ms",
            compute_wer(&norm_for_wer(fixtures[3].1), &norm_for_wer(&s_hyp)) * 100.0,
            s_iw.percentiles().p95_ms,
            s_uw.percentiles().p50_ms,
            s_qw.percentiles().p95_ms,
        );

        // 5) Whisper Base baseline comparison (batch, non-streaming)
        eprintln!("\n=== WHISPER BASE BASELINE (NON-STREAMING) ===");
        let whisper_path = models_dir.join("ggml-base.bin");
        if whisper_path.is_file() {
            let tw = Instant::now();
            let w_eng = TranscriptionEngine::new(&whisper_path.to_string_lossy()).unwrap();
            eprintln!("WHISPER_INIT_MS={}", tw.elapsed().as_millis());
            for (file, gt) in [fixtures[0], fixtures[1], fixtures[6]] {
                let pcm = load_wav_16k_mono_f32(&bench_dir.join(file));
                let dur_ms = (pcm.len() as f64 * 1000.0) / 16000.0;
                let t0 = Instant::now();
                let rep = w_eng
                    .transcribe_with_config(&pcm, Some("en"), &DecodingConfig::default())
                    .unwrap();
                let inf_ms = t0.elapsed().as_millis() as f64;
                let text: String = rep.segments.iter().map(|s| s.text.as_str()).collect();
                let wer = compute_wer(&norm_for_wer(gt), &norm_for_wer(&text));
                eprintln!(
                    "WHISPER CASE={file} dur={:.2}s infer={inf_ms:.0}ms rtf={:.4} wer={:.2}%",
                    dur_ms / 1000.0,
                    inf_ms / dur_ms,
                    wer * 100.0
                );
            }
        } else {
            eprintln!("WHISPER UNAVAILABLE");
        }
    }

    #[test]
    fn test_resolve_target_engine_and_model_routing_and_hindi_fallback() {
        use crate::commands::transcription::resolve_target_engine_and_model;
        use crate::transcription::streaming_asr::AsrEngineKind;

        // 1) Explicit streaming override with English stays on Sherpa-ONNX streaming.
        let (eng, model, lang) = resolve_target_engine_and_model(
            Some("sherpa_onnx_streaming"),
            Some("zipformer-indian-en"),
            Some("en"),
            AsrEngineKind::Whisper,
            "whisper",
            "zipformer-en-2023-06-26",
            "base",
            None,
            Some("base"),
        );
        assert_eq!(eng, AsrEngineKind::SherpaOnnxStreaming);
        assert_eq!(model, "zipformer-indian-en");
        assert_eq!(lang, "en");

        // 2) No explicit override uses persisted streaming engine and model.
        let (eng, model, lang) = resolve_target_engine_and_model(
            None,
            None,
            None,
            AsrEngineKind::Whisper,
            "sherpa_onnx_streaming",
            "zipformer-en-2023-06-26",
            "small",
            None,
            None,
        );
        assert_eq!(eng, AsrEngineKind::SherpaOnnxStreaming);
        assert_eq!(model, "zipformer-en-2023-06-26");
        assert_eq!(lang, "en");

        // 3) Hindi routes from streaming Zipformer to Whisper using persisted Whisper model,
        //    and Hinglish routes to the dedicated Oriserve Hinglish Swift model.
        for req_lang in ["hi", "Hindi", "hinglish"] {
            let (eng, model, lang) = resolve_target_engine_and_model(
                Some("sherpa_onnx_streaming"),
                Some("zipformer-en-2023-06-26"),
                Some(req_lang),
                AsrEngineKind::SherpaOnnxStreaming,
                "sherpa_onnx_streaming",
                "zipformer-en-2023-06-26",
                "small",
                Some("zipformer-en-2023-06-26"),
                None,
            );
            assert_eq!(
                eng,
                AsrEngineKind::Whisper,
                "expected Whisper for {req_lang}"
            );
            let expected_model = if req_lang.eq_ignore_ascii_case("hinglish") {
                crate::transcription::model_manager::HINGLISH_SWIFT_MODEL_NAME
            } else {
                "small"
            };
            assert_eq!(model, expected_model);
            assert_eq!(lang, req_lang.to_ascii_lowercase());
        }

        // 4) Already-loaded streaming engine is reused when no override is supplied.
        let (eng, model, lang) = resolve_target_engine_and_model(
            None,
            None,
            Some("en"),
            AsrEngineKind::SherpaOnnxStreaming,
            "whisper",
            "zipformer-en-2023-06-26",
            "base",
            Some("zipformer-en-20M"),
            None,
        );
        assert_eq!(eng, AsrEngineKind::SherpaOnnxStreaming);
        assert_eq!(model, "zipformer-en-20M");
        assert_eq!(lang, "en");
    }

    #[test]
    fn test_run_session_start_lifecycle_all_scenarios() {
        use crate::commands::transcription::run_session_start_lifecycle;
        use std::cell::RefCell;
        use std::sync::atomic::{AtomicBool, Ordering};

        // 1) Auto-initializes engine, starts both audio sources, then starts pipeline.
        let order = RefCell::new(Vec::new());
        let res = run_session_start_lifecycle(
            false,
            true,
            || {
                order.borrow_mut().push("engine");
                Ok(())
            },
            || {
                order.borrow_mut().push("mic");
                Ok(())
            },
            || {
                order.borrow_mut().push("sys");
                Ok(())
            },
            || {
                order.borrow_mut().push("pipeline");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(res, (true, true, vec![]));
        assert_eq!(*order.borrow(), vec!["engine", "mic", "sys", "pipeline"]);

        // 2) Idempotent duplicate Start does not re-init or spawn duplicate workers.
        let called = AtomicBool::new(false);
        let res = run_session_start_lifecycle(
            true,
            true,
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
            || {
                called.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(res, (true, true, vec![]));
        assert!(!called.load(Ordering::SeqCst));

        // 3) Init failure aborts before audio/pipeline, and a subsequent retry succeeds.
        let audio_started = AtomicBool::new(false);
        let pipeline_started = AtomicBool::new(false);
        let fail_err = run_session_start_lifecycle(
            false,
            true,
            || Err("missing model".to_string()),
            || {
                audio_started.store(true, Ordering::SeqCst);
                Ok(())
            },
            || {
                audio_started.store(true, Ordering::SeqCst);
                Ok(())
            },
            || {
                pipeline_started.store(true, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(fail_err, "missing model");
        assert!(!audio_started.load(Ordering::SeqCst));
        assert!(!pipeline_started.load(Ordering::SeqCst));

        let retry =
            run_session_start_lifecycle(false, true, || Ok(()), || Ok(()), || Ok(()), || Ok(()));
        assert!(retry.is_ok());

        // 4) Mic failure does not prevent system audio + pipeline from starting.
        let res = run_session_start_lifecycle(
            false,
            true,
            || Ok(()),
            || Err("no mic".to_string()),
            || Ok(()),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(res.0, false);
        assert_eq!(res.1, true);
        assert_eq!(res.2.len(), 1);
        assert!(res.2[0].contains("Microphone"));

        // 5) System audio failure does not prevent microphone + pipeline from starting.
        let res = run_session_start_lifecycle(
            false,
            true,
            || Ok(()),
            || Ok(()),
            || Err("loopback denied".to_string()),
            || Ok(()),
        )
        .unwrap();
        assert_eq!(res.0, true);
        assert_eq!(res.1, false);
        assert_eq!(res.2.len(), 1);
        assert!(res.2[0].contains("System audio"));

        // 6) Both audio sources failing returns combined error without starting pipeline.
        let mut pipe_ran = false;
        let err = run_session_start_lifecycle(
            false,
            true,
            || Ok(()),
            || Err("mic unavailable".to_string()),
            || Err("sys unavailable".to_string()),
            || {
                pipe_ran = true;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(!pipe_ran);
        assert!(err.contains("Microphone: mic unavailable"));
        assert!(err.contains("System audio: sys unavailable"));
    }

    #[test]
    fn test_settings_asr_engine_backward_compat_and_sanitization() {
        use crate::storage::settings::AppSettings;

        // Legacy settings.json without asr_engine or streaming_model deserializes cleanly.
        let legacy: AppSettings = serde_json::from_str(r#"{"version": 1, "language": "English"}"#)
            .expect("legacy settings should deserialize");
        assert_eq!(legacy.asr_engine, "whisper");
        assert_eq!(legacy.streaming_model, "zipformer-en-2023-06-26");
        assert_eq!(legacy.language, "English");

        // Invalid persisted values sanitize to safe defaults.
        let mut bad = legacy.clone();
        bad.asr_engine = "unknown-engine".to_string();
        bad.streaming_model = "nonexistent-model".to_string();
        let bad = bad.sanitized();
        assert_eq!(bad.asr_engine, "whisper");
        assert_eq!(bad.streaming_model, "zipformer-en-2023-06-26");

        // Valid streaming selection is preserved through sanitize.
        let mut valid = legacy;
        valid.asr_engine = "sherpa_onnx_streaming".to_string();
        valid.streaming_model = "zipformer-indian-en".to_string();
        let valid = valid.sanitized();
        assert_eq!(valid.asr_engine, "sherpa_onnx_streaming");
        assert_eq!(valid.streaming_model, "zipformer-indian-en");

        // Optional Hindi streaming model is accepted by sanitize.
        let mut valid_hi = valid;
        valid_hi.streaming_model = "indic-lekhan-hi".to_string();
        let valid_hi = valid_hi.sanitized();
        assert_eq!(valid_hi.streaming_model, "indic-lekhan-hi");
    }

    #[test]
    fn test_devanagari_unicode_token_normalization_and_stabilization() {
        use crate::transcription::streaming_asr::{
            TranscriptStabilizer, format_streaming_casing, strip_control_tokens,
        };
        use crate::transcription::transcript::{norm_word, strip_overlap_prefix};

        // 1) Devanagari words with matras, anusvara, nukta, virama preserve all combining marks.
        for (raw, expected) in [
            ("मुझे", "मुझे"),
            ("समझाओ,", "समझाओ"),
            ("कैसे?", "कैसे"),
            ("काम", "काम"),
            ("करता", "करता"),
            ("हिंदी।", "हिंदी"),
            ("प्रोग्रामिंग", "प्रोग्रामिंग"),
            ("स्प्रिंग", "स्प्रिंग"),
            ("संस्कृति॥", "संस्कृति"),
            ("कॉम्प्यूटर", "कॉम्प्यूटर"),
            ("पढ़ाई", "पढ़ाई"),
            ("में", "में"),
            ("क्योंकि", "क्योंकि"),
            ("Java.", "java"),
            ("Spring", "spring"),
            ("REST", "rest"),
            ("API", "api"),
            ("SQL", "sql"),
            ("C++", "c++"),
            ("C#", "c#"),
        ] {
            assert_eq!(norm_word(raw), expected, "norm_word failed for {raw}");
        }
        assert_ne!(norm_word("मुझे"), norm_word("मुझ"));
        assert_ne!(norm_word("कैसे"), norm_word("कैस"));
        assert_ne!(norm_word("हिंदी"), norm_word("हिंद"));
        assert_ne!(norm_word("C++"), norm_word("C"));
        assert_ne!(norm_word("C#"), norm_word("C"));

        // 2) Overlap stripping preserves Devanagari matras and trims duplicate boundary words.
        assert_eq!(
            strip_overlap_prefix("मुझे समझाओ कैसे काम", "कैसे काम करता है"),
            "करता है"
        );
        assert_eq!(
            strip_overlap_prefix("Java Spring Boot", "Spring Boot REST API SQL"),
            "REST API SQL"
        );

        // 3) Control token stripping removes indic-lekhan language tags cleanly.
        let tags = vec![
            "<hi>".to_string(),
            "<ta>".to_string(),
            "<te>".to_string(),
            "<ur>".to_string(),
        ];
        assert_eq!(
            strip_control_tokens("<hi> मुझे समझाओ <hi> कैसे काम करता है", &tags),
            "मुझे समझाओ कैसे काम करता है"
        );
        // Handle sherpa-onnx dropping the leading `<` on the very first token (`<hi>` -> `hi>`).
        assert_eq!(
            strip_control_tokens("hi> हर कोई दुनिया को बदलने की सोचता है", &tags),
            "हर कोई दुनिया को बदलने की सोचता है"
        );
        assert_eq!(
            strip_control_tokens("Java Spring Boot", &[]),
            "Java Spring Boot"
        );

        // 4) Casing formatter preserves Devanagari and mixed Latin verbatim while
        // keeping existing English ALL-CAPS behavior byte-for-byte identical.
        assert_eq!(
            format_streaming_casing("मुझे समझाओ Java Spring Boot REST API SQL", true),
            "मुझे समझाओ Java Spring Boot REST API SQL"
        );
        assert_eq!(
            format_streaming_casing("HELLO CAN YOU EXPLAIN WHAT JAVA IS", true),
            "Hello can you explain what java is"
        );
        assert_eq!(
            format_streaming_casing("I USE REST API AND SQL", true),
            "I use REST API and SQL"
        );

        // 5) TranscriptStabilizer locks Devanagari confirmed prefix, suppresses duplicates,
        // and finalizes without stripping vowel signs.
        let mut st = TranscriptStabilizer::new(2);
        let p1 = st.push_partial("मुझे समझाओ कैसे").expect("first partial");
        assert_eq!(p1.confirmed, "");
        assert_eq!(p1.provisional, "मुझे समझाओ कैसे");
        assert!(st.push_partial("मुझे समझाओ कैसे").is_none());
        assert_eq!(st.duplicate_updates_suppressed(), 1);

        let p2 = st
            .push_partial("मुझे समझाओ कैसे काम करता")
            .expect("second partial");
        assert_eq!(p2.confirmed, "मुझे समझाओ कैसे");
        assert_eq!(p2.provisional, "काम करता");

        let p3 = st
            .push_partial("मुझे समझाओ कैसे काम करता हिंदी")
            .expect("third partial");
        assert!(p3.confirmed.starts_with("मुझे समझाओ कैसे काम करता"));

        let fin = st
            .finalize(Some("मुझे समझाओ कैसे काम करता हिंदी"))
            .expect("final");
        assert!(fin.is_final);
        assert_eq!(fin.full, "मुझे समझाओ कैसे काम करता हिंदी");
        assert_eq!(fin.provisional, "");
    }

    #[test]
    fn test_indic_lekhan_hi_catalog_metadata_and_english_isolation() {
        use crate::transcription::streaming_models::{
            DEFAULT_STREAMING_MODEL_ID, HINDI_STREAMING_MODEL_ID, StreamingModelManager,
        };

        let hi = StreamingModelManager::spec(HINDI_STREAMING_MODEL_ID)
            .expect("indic-lekhan-hi must exist");
        assert_eq!(hi.id, "indic-lekhan-hi");
        assert_eq!(hi.language, "hi");
        assert_eq!(hi.script, "Devanagari");
        assert_eq!(hi.license, "CC-BY-4.0");
        assert!(hi.attribution.contains("Henil1/indic-lekhan"));
        assert!(hi.attribution.contains("IndicVoices"));
        assert_eq!(hi.chunk_ms, 320);
        assert_eq!(hi.total_size_bytes, 28_456_119);
        assert_eq!(hi.files.len(), 4);
        assert_eq!(
            hi.files.iter().map(|f| f.size_bytes).sum::<u64>(),
            hi.total_size_bytes
        );
        assert_eq!(hi.files.iter().filter(|f| !f.sha256.is_empty()).count(), 3);
        assert_eq!(hi.strip_tokens, vec!["<hi>", "<ta>", "<te>", "<ur>"]);

        // Existing English default spec stays intact.
        let en = StreamingModelManager::spec(DEFAULT_STREAMING_MODEL_ID)
            .expect("english default must exist");
        assert_eq!(en.language, "en");
        assert_eq!(en.script, "Latin");
        assert_eq!(en.license, "Apache-2.0");
        assert_eq!(en.total_size_bytes, 72_654_782);
        assert!(en.strip_tokens.is_empty());
    }

    #[test]
    fn test_hindi_and_english_streaming_routing_never_cross_contaminate() {
        use crate::commands::transcription::resolve_target_engine_and_model;
        use crate::transcription::streaming_asr::AsrEngineKind;

        // 1) Explicit Hindi streaming request routes to indic-lekhan-hi.
        let (eng, model, lang) = resolve_target_engine_and_model(
            Some("sherpa_onnx_streaming"),
            Some("indic-lekhan-hi"),
            Some("hi"),
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            "zipformer-en-2023-06-26",
            "base",
            Some("zipformer-en-2023-06-26"),
            None,
        );
        assert_eq!(eng, AsrEngineKind::SherpaOnnxStreaming);
        assert_eq!(model, "indic-lekhan-hi");
        assert_eq!(lang, "hi");

        // 2) Hindi WITHOUT indic-lekhan-hi does NOT route into English Zipformer.
        let (eng, model, lang) = resolve_target_engine_and_model(
            Some("sherpa_onnx_streaming"),
            Some("zipformer-en-2023-06-26"),
            Some("Hindi"),
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            "zipformer-en-2023-06-26",
            "small",
            Some("zipformer-en-2023-06-26"),
            None,
        );
        assert_eq!(eng, AsrEngineKind::Whisper);
        assert_eq!(model, "small");
        assert_eq!(lang, "hindi");

        // 3) English when indic-lekhan-hi is loaded falls back to English Zipformer.
        let (eng, model, lang) = resolve_target_engine_and_model(
            Some("sherpa_onnx_streaming"),
            None,
            Some("en"),
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            "indic-lekhan-hi",
            "base",
            Some("indic-lekhan-hi"),
            None,
        );
        assert_eq!(eng, AsrEngineKind::SherpaOnnxStreaming);
        assert_eq!(model, "zipformer-en-2023-06-26");
        assert_eq!(lang, "en");

        // 4) Hinglish routes to Whisper with the dedicated Oriserve Swift model (never indic-lekhan-hi).
        let (eng, model, lang) = resolve_target_engine_and_model(
            Some("sherpa_onnx_streaming"),
            Some("indic-lekhan-hi"),
            Some("hinglish"),
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            "indic-lekhan-hi",
            "small",
            Some("indic-lekhan-hi"),
            None,
        );
        assert_eq!(eng, AsrEngineKind::Whisper);
        assert_eq!(
            model,
            crate::transcription::model_manager::HINGLISH_SWIFT_MODEL_NAME
        );
        assert_eq!(lang, "hinglish");
    }

    #[test]
    fn test_hinglish_swift_catalog_sha256_and_corruption_rejection() {
        use crate::transcription::model_manager::{
            HINGLISH_SWIFT_FILENAME, HINGLISH_SWIFT_MODEL_NAME, HINGLISH_SWIFT_SHA256,
            HINGLISH_SWIFT_SIZE_BYTES, ModelManager,
        };

        let dir = make_temp_models_dir("hinglish-swift-meta");
        let mgr = ModelManager::new(dir.clone());
        let catalog = mgr.list_catalog();

        // Existing base/small/medium remain untouched.
        for existing in ["base", "small", "medium"] {
            assert!(
                catalog.iter().any(|m| m.name == existing),
                "missing existing model {existing}"
            );
        }

        let swift = catalog
            .iter()
            .find(|m| m.name == HINGLISH_SWIFT_MODEL_NAME)
            .expect("hinglish-swift-q5_1 catalog entry missing");
        assert_eq!(swift.filename, HINGLISH_SWIFT_FILENAME);
        assert_eq!(swift.approx_size_bytes, Some(HINGLISH_SWIFT_SIZE_BYTES));
        assert!(swift.checksum_available);
        assert!(!swift.downloaded);

        let info = mgr.model_info(HINGLISH_SWIFT_MODEL_NAME).unwrap();
        assert_eq!(info.checksum, HINGLISH_SWIFT_SHA256);
        assert!(info.url.contains("ggml-hinglish-swift-q5_1.bin"));

        // Corrupted file must fail SHA-256 verification and remain on disk untouched.
        std::fs::create_dir_all(&dir).unwrap();
        let model_path = dir.join(HINGLISH_SWIFT_FILENAME);
        std::fs::write(&model_path, b"corrupted-not-a-valid-ggml-model").unwrap();
        let val_err = mgr
            .validate_model_file(HINGLISH_SWIFT_MODEL_NAME)
            .unwrap_err();
        assert!(val_err.contains("integrity verification"));
        assert!(model_path.exists());

        // download_model_with_progress must also refuse a corrupted existing file.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let dl_err = mgr
            .download_model_with_progress(HINGLISH_SWIFT_MODEL_NAME, &cancel, |_| {})
            .unwrap_err();
        assert!(dl_err.contains("integrity verification"));
        assert!(model_path.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hinglish_swift_decoding_language_and_prompt_isolation() {
        use crate::transcription::engine::{
            DEFAULT_HINDI_INITIAL_PROMPT, decoding_config_for_model,
            resolve_segment_language_label, resolve_whisper_language_for_model,
        };
        use crate::transcription::model_manager::HINGLISH_SWIFT_MODEL_NAME;

        // Oriserve Swift: forced "en" internal param, "hinglish" UI tag, greedy beam=1, no prompt.
        for input in [
            None,
            Some(""),
            Some("Hinglish"),
            Some("hinglish"),
            Some("auto"),
        ] {
            assert_eq!(
                resolve_whisper_language_for_model(input, Some(HINGLISH_SWIFT_MODEL_NAME)),
                "en"
            );
        }
        assert_eq!(
            resolve_segment_language_label(Some("Hinglish"), Some(HINGLISH_SWIFT_MODEL_NAME)),
            "hinglish"
        );
        assert_eq!(
            resolve_segment_language_label(Some("en"), Some(HINGLISH_SWIFT_MODEL_NAME)),
            "en"
        );

        let prov = decoding_config_for_model(
            Some(HINGLISH_SWIFT_MODEL_NAME),
            false,
            Some("custom bias".to_string()),
        );
        let fin = decoding_config_for_model(
            Some(HINGLISH_SWIFT_MODEL_NAME),
            true,
            Some("custom bias".to_string()),
        );
        for cfg in [prov, fin] {
            assert_eq!(cfg.beam_size, 1);
            assert_eq!(cfg.temperature, 0.0);
            assert_eq!(cfg.temperature_inc, 0.0);
            assert!(!cfg.translate);
            assert!(!cfg.detect_language);
            assert!(cfg.no_context);
            assert_eq!(cfg.effective_prompt(Some("Hinglish")), None);
            assert_eq!(cfg.effective_prompt(Some("en")), None);
        }

        // Standard Whisper models remain 100% unchanged.
        assert_eq!(
            resolve_whisper_language_for_model(Some("Hinglish"), Some("base")),
            "auto"
        );
        let base_final = decoding_config_for_model(Some("base"), true, None);
        assert_eq!(base_final.beam_size, 3);
        assert_eq!(
            base_final.effective_prompt(Some("Hindi")),
            Some(DEFAULT_HINDI_INITIAL_PROMPT)
        );
        let base_prov = decoding_config_for_model(Some("base"), false, None);
        assert_eq!(base_prov.beam_size, 1);
        assert_eq!(base_prov.temperature_inc, 0.0);
    }

    #[test]
    fn test_hinglish_routing_and_settings_persistence() {
        use crate::commands::transcription::{AppState, resolve_target_engine_and_model};
        use crate::storage::settings::AppSettings;
        use crate::transcription::model_manager::HINGLISH_SWIFT_MODEL_NAME;
        use crate::transcription::streaming_asr::AsrEngineKind;

        // Switching language to Hinglish from Whisper base selects Oriserve Swift.
        let (eng, model, lang) = resolve_target_engine_and_model(
            None,
            None,
            Some("Hinglish"),
            AsrEngineKind::Whisper,
            "whisper",
            "zipformer-en-2023-06-26",
            "base",
            None,
            Some("base"),
        );
        assert_eq!(eng, AsrEngineKind::Whisper);
        assert_eq!(model, HINGLISH_SWIFT_MODEL_NAME);
        assert_eq!(lang, "hinglish");

        // Settings allow persisting hinglish-swift-q5_1 without changing default ("base").
        let defaults = AppSettings::default();
        assert_eq!(defaults.whisper_model, "base");

        let mut custom = AppSettings::default();
        custom.whisper_model = HINGLISH_SWIFT_MODEL_NAME.to_string();
        custom.language = "Hinglish".to_string();
        let sanitized = custom.sanitized();
        assert_eq!(sanitized.whisper_model, HINGLISH_SWIFT_MODEL_NAME);
        assert_eq!(sanitized.language, "Hinglish");

        // model_status("hinglish-swift-q5_1") must not report ready when a different model is loaded.
        let state = AppState::new();
        *state.loaded_model_name.lock().unwrap() = Some("base".to_string());
        let status = state.model_status(HINGLISH_SWIFT_MODEL_NAME).unwrap();
        assert!(!status.engine_ready);
        assert_eq!(status.model_filename, "ggml-hinglish-swift-q5_1.bin");
    }

    #[test]
    #[ignore = "Requires network to download approved indic-lekhan-hi model and local Hindi WAV fixtures"]
    fn test_real_hindi_indic_lekhan_download_init_and_benchmark() {
        use crate::audio::PcmFrame;
        use crate::transcription::sherpa_engine::SherpaOnnxEngine;
        use crate::transcription::streaming_asr::{AsrConfig, AsrEngineKind, StreamingAsrEngine};
        use crate::transcription::streaming_models::{
            HINDI_STREAMING_MODEL_ID, StreamingModelManager,
        };
        use crate::transcription::streaming_worker::{
            RollingLatencyWindow, StreamingWorkerConfig, run_streaming_source_worker_with_config,
        };
        use std::path::PathBuf;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        fn load_wav_16k_mono_f32(path: &std::path::Path) -> Vec<f32> {
            let bytes = std::fs::read(path).expect("failed to read wav");
            let mut pos = 12usize;
            while pos + 8 <= bytes.len() {
                let id = &bytes[pos..pos + 4];
                let sz = u32::from_le_bytes([
                    bytes[pos + 4],
                    bytes[pos + 5],
                    bytes[pos + 6],
                    bytes[pos + 7],
                ]) as usize;
                pos += 8;
                if id == b"data" {
                    let end = (pos + sz).min(bytes.len());
                    return bytes[pos..end]
                        .chunks_exact(2)
                        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
                        .collect();
                }
                pos += sz + (sz % 2);
            }
            panic!("WAV missing data chunk: {}", path.display());
        }

        fn run_hi_case(
            eng: &Arc<SherpaOnnxEngine>,
            source: &str,
            pcm: &[f32],
            paced: bool,
        ) -> (
            String,
            Option<u64>,
            Option<u64>,
            f64,
            u64,
            u64,
            u64,
            RollingLatencyWindow,
            RollingLatencyWindow,
            RollingLatencyWindow,
        ) {
            let stream = eng.create_stream(source).expect("create_stream failed");
            let (tx, rx) = mpsc::channel();
            let running = Arc::new(AtomicBool::new(true));
            let running_f = Arc::clone(&running);
            let samples_owned = pcm.to_vec();

            let feeder = std::thread::spawn(move || {
                for chunk in samples_owned.chunks(1600) {
                    if !running_f.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = tx.send(PcmFrame {
                        samples: chunk.to_vec(),
                        sample_rate: 16000,
                        captured_at: Some(Instant::now()),
                    });
                    if paced {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                drop(tx);
            });

            let mut infer_win = RollingLatencyWindow::new(512);
            let mut upd_win = RollingLatencyWindow::new(512);
            let mut q_win = RollingLatencyWindow::new(512);
            let mut ttft_ms: Option<u64> = None;
            let mut final_ms: Option<u64> = None;
            let mut finals = Vec::new();
            let mut seen_utt = 0u64;

            let stats = run_streaming_source_worker_with_config(
                source,
                "hi",
                AsrEngineKind::SherpaOnnxStreaming,
                StreamingWorkerConfig::default(),
                rx,
                running,
                stream,
                |res, _| {
                    infer_win.push(res.inference_ms);
                    q_win.push(res.queue_wait_ms);
                    if let Some(ui) = res.update_interval_ms {
                        upd_win.push(ui);
                    }
                    if res.utterance_id > seen_utt && !res.is_final {
                        seen_utt = res.utterance_id;
                        if ttft_ms.is_none() {
                            ttft_ms = res.end_to_end_ms;
                        }
                    }
                    if res.is_final {
                        final_ms = res.end_to_end_ms;
                        finals.push(res.full_text);
                    }
                },
                |src, err| eprintln!("[hi-bench-err] {}: {}", src, err),
            );
            let _ = feeder.join();
            let rtf = if stats.total_audio_ms > 0 {
                (stats.total_inference_ns as f64 / 1_000_000.0) / stats.total_audio_ms as f64
            } else {
                0.0
            };
            (
                finals.join(" "),
                ttft_ms,
                final_ms,
                rtf,
                stats.partial_updates_emitted,
                stats.final_segments_emitted,
                stats.duplicate_updates_suppressed,
                infer_win,
                upd_win,
                q_win,
            )
        }

        let local_app_data = std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA missing");
        let models_dir = PathBuf::from(local_app_data)
            .join("com.aidesktop.copilot")
            .join("models");
        let mgr = StreamingModelManager::new(models_dir);
        let cancel = AtomicBool::new(false);
        let resolved = mgr
            .download_model_with_progress(HINDI_STREAMING_MODEL_ID, &cancel, |p| {
                if p.status == "completed" || p.status == "failed" {
                    eprintln!(
                        "HI_DOWNLOAD status={} bytes={}",
                        p.status, p.downloaded_bytes
                    );
                }
            })
            .expect("indic-lekhan-hi download & SHA-256 verification failed");

        let cfg = AsrConfig::for_sherpa(
            &resolved.spec.id,
            &resolved.model_dir.display().to_string(),
            resolved.spec.chunk_ms,
        );
        let t_init = Instant::now();
        let eng = Arc::new(
            SherpaOnnxEngine::from_resolved_paths(&resolved, cfg)
                .expect("indic-lekhan-hi init failed"),
        );
        let init_ms = t_init.elapsed().as_millis();
        assert_eq!(eng.language(), "hi");
        eprintln!("HI_INIT_MS={init_ms}");

        let Some(bench_dir) = std::env::var_os("NEXORA_HI_BENCH_DIR").map(PathBuf::from) else {
            eprintln!(
                "HI_BENCH_SKIPPED: set NEXORA_HI_BENCH_DIR to local Hindi WAV fixture folder"
            );
            return;
        };
        if !bench_dir.is_dir() {
            eprintln!("HI_BENCH_SKIPPED: missing {}", bench_dir.display());
            return;
        }
        let manifest_path = bench_dir.join("manifest.txt");
        let manifest = std::fs::read_to_string(&manifest_path).expect("missing manifest.txt");
        let mut cases = Vec::new();
        for line in manifest.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((file, gt)) = trimmed.split_once('|') {
                cases.push((file.to_string(), gt.to_string()));
            }
        }

        eprintln!("\n=== HINDI INDIC-LEKHAN STREAMING BENCHMARK (320ms INT8, threads=1) ===");
        for (file, gt) in &cases {
            let pcm = load_wav_16k_mono_f32(&bench_dir.join(file));
            let (hyp, ttft, fin, rtf, partials, finals, dups, iw, uw, qw) =
                run_hi_case(&eng, "microphone", &pcm, true);
            assert!(
                !hyp.contains("<hi>")
                    && !hyp.contains("hi>")
                    && !hyp.contains("<ta>")
                    && !hyp.contains("ta>")
                    && !hyp.contains("<te>")
                    && !hyp.contains("te>")
                    && !hyp.contains("<ur>")
                    && !hyp.contains("ur>"),
                "control token leaked into output: {hyp}"
            );
            let wer_str = if gt.trim().is_empty() {
                "N/A".to_string()
            } else {
                format!("{:.2}%", compute_wer(gt, &hyp) * 100.0)
            };
            let cer_str = if gt.trim().is_empty() {
                "N/A".to_string()
            } else {
                format!("{:.2}%", compute_cer(gt, &hyp) * 100.0)
            };
            let ip = iw.percentiles();
            let up = uw.percentiles();
            let qp = qw.percentiles();
            eprintln!(
                "HI_CASE={file} dur={:.2}s ttft={ttft:?}ms fin={fin:?}ms rtf={rtf:.4} wer={wer_str} cer={cer_str} partials={partials} finals={finals} dups={dups} infer_p50/p95={}/{}ms upd_p50/p95={}/{}ms q_p95={}ms\n  GT:  {}\n  HYP: {hyp}",
                pcm.len() as f64 / 16000.0,
                ip.p50_ms,
                ip.p95_ms,
                up.p50_ms,
                up.p95_ms,
                qp.p95_ms,
                if gt.trim().is_empty() {
                    "(unlabeled external clip)"
                } else {
                    gt.as_str()
                }
            );
        }

        // Dual-source concurrent Hindi replay (first two fixtures if available).
        if cases.len() >= 2 {
            let mic_pcm = load_wav_16k_mono_f32(&bench_dir.join(&cases[0].0));
            let sys_pcm = load_wav_16k_mono_f32(&bench_dir.join(&cases[1].0));
            let eng_m = Arc::clone(&eng);
            let eng_s = Arc::clone(&eng);
            let hm = std::thread::spawn(move || run_hi_case(&eng_m, "microphone", &mic_pcm, true));
            let hs = std::thread::spawn(move || run_hi_case(&eng_s, "system", &sys_pcm, true));
            let (m_hyp, m_ttft, m_fin, m_rtf, m_p, m_f, m_d, m_iw, m_uw, m_qw) = hm.join().unwrap();
            let (s_hyp, s_ttft, s_fin, s_rtf, s_p, s_f, s_d, s_iw, s_uw, s_qw) = hs.join().unwrap();
            let m_wer = if cases[0].1.trim().is_empty() {
                "N/A".to_string()
            } else {
                format!("{:.2}%", compute_wer(&cases[0].1, &m_hyp) * 100.0)
            };
            let s_wer = if cases[1].1.trim().is_empty() {
                "N/A".to_string()
            } else {
                format!("{:.2}%", compute_wer(&cases[1].1, &s_hyp) * 100.0)
            };
            eprintln!(
                "HI_DUAL MIC ttft={m_ttft:?}ms fin={m_fin:?}ms rtf={m_rtf:.4} wer={m_wer} p={m_p} f={m_f} d={m_d} infer_p95={}ms upd_p50={}ms q_p95={}ms",
                m_iw.percentiles().p95_ms,
                m_uw.percentiles().p50_ms,
                m_qw.percentiles().p95_ms
            );
            eprintln!(
                "HI_DUAL SYS ttft={s_ttft:?}ms fin={s_fin:?}ms rtf={s_rtf:.4} wer={s_wer} p={s_p} f={s_f} d={s_d} infer_p95={}ms upd_p50={}ms q_p95={}ms",
                s_iw.percentiles().p95_ms,
                s_uw.percentiles().p50_ms,
                s_qw.percentiles().p95_ms
            );
        }
    }

    #[test]
    fn test_restart_streaming_session_epoch_and_timestamps_preserve_prior_entries() {
        use crate::commands::transcription::{AppState, format_session_segment_id};
        use crate::transcription::TranscriptStore;

        let state = AppState::new();
        let store = TranscriptStore::new();

        // Session 1 emits finalized utterance 1 (0..2500 ms).
        let ep1 = state.next_session_epoch();
        let base1 = store.max_end_timestamp("microphone");
        assert_eq!(base1, 0);
        let id1 = format_session_segment_id("microphone", ep1, 1);
        store.upsert_segment_detailed(
            &id1,
            "microphone",
            "First session speech".to_string(),
            base1.saturating_add(0),
            base1.saturating_add(2500),
            Some("en".to_string()),
            true,
            Some("First session speech".to_string()),
            None,
            Some("sherpa_onnx_streaming".to_string()),
        );

        // Simulated Stop -> Start: Session 2 resets utterance_id to 1 and relative ts to 0.
        let ep2 = state.next_session_epoch();
        assert!(ep2 > ep1);
        let base2 = store.max_end_timestamp("microphone");
        assert_eq!(base2, 2500);
        let id2 = format_session_segment_id("microphone", ep2, 1);
        assert_ne!(id1, id2);

        // Session 2 provisional utterance 1 must NOT be dropped.
        store.upsert_segment_detailed(
            &id2,
            "microphone",
            "Second".to_string(),
            base2.saturating_add(0),
            base2.saturating_add(900),
            Some("en".to_string()),
            false,
            Some(String::new()),
            Some("Second".to_string()),
            Some("sherpa_onnx_streaming".to_string()),
        );
        // Session 2 final utterance 1 replaces only Session 2's partial.
        store.upsert_segment_detailed(
            &id2,
            "microphone",
            "Second session speech".to_string(),
            base2.saturating_add(0),
            base2.saturating_add(2100),
            Some("en".to_string()),
            true,
            Some("Second session speech".to_string()),
            None,
            Some("sherpa_onnx_streaming".to_string()),
        );
        // Stale partial for Session 2 must NOT downgrade its finalized segment.
        store.upsert_segment_detailed(
            &id2,
            "microphone",
            "Second stale".to_string(),
            base2.saturating_add(0),
            base2.saturating_add(900),
            Some("en".to_string()),
            false,
            None,
            Some("Second stale".to_string()),
            Some("sherpa_onnx_streaming".to_string()),
        );

        let mic = store.get_segments("microphone");
        assert_eq!(mic.len(), 2);
        assert_eq!(mic[0].id, id1);
        assert_eq!(mic[0].text, "First session speech");
        assert!(mic[0].is_final);
        assert_eq!(mic[0].start_timestamp, 0);
        assert_eq!(mic[0].end_timestamp, 2500);
        assert_eq!(mic[1].id, id2);
        assert_eq!(mic[1].text, "Second session speech");
        assert!(mic[1].is_final);
        assert_eq!(mic[1].start_timestamp, 2500);
        assert_eq!(mic[1].end_timestamp, 4600);

        // Source-specific timestamp base: system audio starts independently at 0.
        assert_eq!(store.max_end_timestamp("system"), 0);
    }

    #[test]
    fn test_restart_whisper_overlap_allows_same_word_across_sessions_and_dedupes_within_session() {
        use crate::commands::transcription::{
            format_session_segment_id, is_same_session_segment, resolve_whisper_overlap_text,
        };
        use crate::transcription::TranscriptStore;

        let store = TranscriptStore::new();
        let id_s1_u1 = format_session_segment_id("microphone", 1, 1);
        store.upsert_segment(
            &id_s1_u1,
            "microphone",
            "Hello".to_string(),
            0,
            1000,
            Some("hinglish".to_string()),
            true,
        );

        // Within Session 1: exact duplicate overlapping utterance 2 is dropped,
        // and overlapping prefix is stripped cleanly.
        let id_s1_u2 = format_session_segment_id("microphone", 1, 2);
        assert!(is_same_session_segment(&id_s1_u1, "microphone", 1));
        assert_eq!(
            resolve_whisper_overlap_text(
                &store,
                "microphone",
                1,
                &id_s1_u2,
                1200,
                "Hello".to_string()
            ),
            None
        );
        assert_eq!(
            resolve_whisper_overlap_text(
                &store,
                "microphone",
                1,
                &id_s1_u2,
                1200,
                "Hello doston kaise ho".to_string()
            ),
            Some("doston kaise ho".to_string())
        );

        // Across Stop -> Start (Session 2): starting at Session 1's end_timestamp (1000 ms)
        // with the exact same word "Hello" MUST NOT be dropped or prefix-stripped!
        let id_s2_u1 = format_session_segment_id("microphone", 2, 1);
        assert!(!is_same_session_segment(&id_s1_u1, "microphone", 2));
        let base_s2 = store.max_end_timestamp("microphone");
        assert_eq!(base_s2, 1000);
        assert_eq!(
            resolve_whisper_overlap_text(
                &store,
                "microphone",
                2,
                &id_s2_u1,
                base_s2,
                "Hello".to_string()
            ),
            Some("Hello".to_string())
        );
        assert_eq!(
            resolve_whisper_overlap_text(
                &store,
                "microphone",
                2,
                &id_s2_u1,
                base_s2,
                "Hello world".to_string()
            ),
            Some("Hello world".to_string())
        );
    }

    #[test]
    fn test_repeated_start_stop_cycles_assign_unique_monotonic_epochs() {
        use crate::commands::transcription::{AppState, format_session_segment_id};

        let state = AppState::new();
        let mut seen_epochs = std::collections::HashSet::new();
        let mut seen_ids = std::collections::HashSet::new();

        for expected in 1..=5u64 {
            let epoch = state.next_session_epoch();
            assert_eq!(epoch, expected);
            assert!(seen_epochs.insert(epoch));

            let mic_id = format_session_segment_id("microphone", epoch, 1);
            let sys_id = format_session_segment_id("system", epoch, 1);
            assert!(seen_ids.insert(mic_id));
            assert!(seen_ids.insert(sys_id));

            // Diagnostics reset / stop must NEVER reset session_epoch.
            state.reset_pipeline_diagnostics();
            assert!(state.stop_pipeline_workers().is_ok());
        }
        assert_eq!(seen_epochs.len(), 5);
        assert_eq!(seen_ids.len(), 10);
    }

    #[test]
    fn test_streaming_model_readiness_and_en_hi_en_switching() {
        use crate::commands::transcription::{AppState, init_streaming_asr_with_loader};
        use crate::transcription::streaming_asr::{
            AsrEngineKind, AsrError, AsrStream, RawStreamHypothesis, StreamingAsrEngine,
        };
        use std::sync::Arc;
        use std::time::Duration;

        struct NoopStream;
        impl AsrStream for NoopStream {
            fn source(&self) -> &str {
                "noop"
            }
            fn accept_waveform(&mut self, _: u32, _: &[f32]) -> Result<(), AsrError> {
                Ok(())
            }
            fn input_finished(&mut self) {}
            fn decode_available(&mut self) -> Result<Option<RawStreamHypothesis>, AsrError> {
                Ok(None)
            }
            fn is_endpoint(&self) -> bool {
                false
            }
            fn reset(&mut self) {}
        }

        struct MockStreamingEngine {
            id: String,
            lang: String,
        }
        impl StreamingAsrEngine for MockStreamingEngine {
            fn kind(&self) -> AsrEngineKind {
                AsrEngineKind::SherpaOnnxStreaming
            }
            fn model_id(&self) -> &str {
                &self.id
            }
            fn language(&self) -> &str {
                &self.lang
            }
            fn chunk_ms(&self) -> u32 {
                320
            }
            fn chunk_samples(&self) -> usize {
                5120
            }
            fn create_stream(&self, _: &str) -> Result<Box<dyn AsrStream>, AsrError> {
                Ok(Box::new(NoopStream))
            }
        }

        let en_id = "zipformer-en-2023-06-26";
        let hi_id = "indic-lekhan-hi";
        let state = AppState::new();

        // Initially nothing is ready.
        assert!(!state.is_streaming_model_ready(en_id));
        assert!(!state.is_streaming_model_ready(hi_id));

        // 1) Initialize English: EN ready, HI NOT ready, active_language == "en".
        init_streaming_asr_with_loader(
            &state,
            en_id,
            Duration::from_secs(5),
            |_, _| {},
            || {
                Ok(Arc::new(MockStreamingEngine {
                    id: en_id.to_string(),
                    lang: "en".to_string(),
                }) as Arc<dyn StreamingAsrEngine>)
            },
        )
        .expect("EN init should succeed");
        assert!(state.is_streaming_model_ready(en_id));
        assert!(!state.is_streaming_model_ready(hi_id));
        assert_eq!(
            state.loaded_streaming_model_id.lock().unwrap().as_deref(),
            Some(en_id)
        );
        assert_eq!(state.active_language.lock().unwrap().as_deref(), Some("en"));

        // 2) Active-pipeline guard: cannot replace EN with HI while running.
        state.try_mark_pipeline_running().unwrap();
        let active_err = init_streaming_asr_with_loader(
            &state,
            hi_id,
            Duration::from_secs(5),
            |_, _| {},
            || Err("must not load while running".into()),
        );
        assert!(active_err.is_err());
        assert!(state.is_streaming_model_ready(en_id));
        assert!(!state.is_streaming_model_ready(hi_id));
        state.stop_pipeline_workers().unwrap();

        // 3) Switch EN -> HI: HI ready, EN NOT ready, active_language == "hi".
        init_streaming_asr_with_loader(
            &state,
            hi_id,
            Duration::from_secs(5),
            |_, _| {},
            || {
                Ok(Arc::new(MockStreamingEngine {
                    id: hi_id.to_string(),
                    lang: "hi".to_string(),
                }) as Arc<dyn StreamingAsrEngine>)
            },
        )
        .expect("HI init should succeed");
        assert!(state.is_streaming_model_ready(hi_id));
        assert!(!state.is_streaming_model_ready(en_id));
        assert_eq!(
            state.loaded_streaming_model_id.lock().unwrap().as_deref(),
            Some(hi_id)
        );
        assert_eq!(state.active_language.lock().unwrap().as_deref(), Some("hi"));

        // 4) Switch HI -> EN: EN ready again, HI NOT ready, active_language == "en".
        init_streaming_asr_with_loader(
            &state,
            en_id,
            Duration::from_secs(5),
            |_, _| {},
            || {
                Ok(Arc::new(MockStreamingEngine {
                    id: en_id.to_string(),
                    lang: "en".to_string(),
                }) as Arc<dyn StreamingAsrEngine>)
            },
        )
        .expect("EN reload should succeed");
        assert!(state.is_streaming_model_ready(en_id));
        assert!(!state.is_streaming_model_ready(hi_id));
        assert_eq!(state.active_language.lock().unwrap().as_deref(), Some("en"));

        // 5) Repeated init of already-loaded model re-syncs active_language without reloading.
        state.set_active_language(Some("hi".to_string()));
        init_streaming_asr_with_loader(
            &state,
            en_id,
            Duration::from_secs(5),
            |_, _| {},
            || Err("must not reload identical model".into()),
        )
        .expect("repeat init must succeed without reload");
        assert_eq!(state.active_language.lock().unwrap().as_deref(), Some("en"));
    }

    #[test]
    fn test_tray_and_widget_resolution_respects_selected_hindi_and_engine_switch() {
        use crate::commands::transcription::{
            infer_effective_request_language, resolve_language_for_engine_switch,
            resolve_target_engine_and_model,
        };
        use crate::transcription::streaming_asr::AsrEngineKind;

        let en_id = "zipformer-en-2023-06-26";
        let hi_id = "indic-lekhan-hi";

        // 1) Tray/Floating Widget passes (None, None, None): EN is still loaded,
        //    but user switched language to "hi" and persisted "indic-lekhan-hi".
        let eff_lang = infer_effective_request_language(
            None,
            None,
            None,
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            hi_id,
            "Hindi",
            Some(en_id),
            None,
            Some("hi"),
        );
        assert_eq!(eff_lang.as_deref(), Some("hi"));
        let (eng, model, lang) = resolve_target_engine_and_model(
            None,
            None,
            eff_lang.as_deref(),
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            hi_id,
            "base",
            Some(en_id),
            None,
        );
        assert_eq!(eng, AsrEngineKind::SherpaOnnxStreaming);
        assert_eq!(model, hi_id);
        assert_eq!(lang, "hi");

        // 2) Reverse: HI is still loaded, user switched back to "en" / Zipformer EN.
        let eff_en = infer_effective_request_language(
            None,
            None,
            None,
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            en_id,
            "English",
            Some(hi_id),
            None,
            Some("en"),
        );
        assert_eq!(eff_en.as_deref(), Some("en"));
        let (eng, model, lang) = resolve_target_engine_and_model(
            None,
            None,
            eff_en.as_deref(),
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            en_id,
            "base",
            Some(hi_id),
            None,
        );
        assert_eq!(eng, AsrEngineKind::SherpaOnnxStreaming);
        assert_eq!(model, en_id);
        assert_eq!(lang, "en");

        // 3) Hindi WITHOUT indic-lekhan-hi still falls back to Whisper (no English Zipformer misuse).
        let eff_hi_whisper = infer_effective_request_language(
            None,
            None,
            None,
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            en_id,
            "Hindi",
            Some(en_id),
            None,
            Some("hi"),
        );
        assert_eq!(eff_hi_whisper.as_deref(), Some("hi"));
        let (eng, model, lang) = resolve_target_engine_and_model(
            None,
            None,
            eff_hi_whisper.as_deref(),
            AsrEngineKind::SherpaOnnxStreaming,
            "sherpa_onnx_streaming",
            en_id,
            "small",
            Some(en_id),
            None,
        );
        assert_eq!(eng, AsrEngineKind::Whisper);
        assert_eq!(model, "small");
        assert_eq!(lang, "hi");

        // 4) Switching back from Whisper to Sherpa-ONNX preserves Hindi when indic-lekhan-hi is persisted.
        assert_eq!(
            resolve_language_for_engine_switch(
                AsrEngineKind::SherpaOnnxStreaming,
                Some(en_id),
                hi_id
            ),
            Some("hi")
        );
        assert_eq!(
            resolve_language_for_engine_switch(AsrEngineKind::SherpaOnnxStreaming, None, hi_id),
            Some("hi")
        );
        assert_eq!(
            resolve_language_for_engine_switch(
                AsrEngineKind::SherpaOnnxStreaming,
                Some(hi_id),
                en_id
            ),
            Some("en")
        );
        assert_eq!(
            resolve_language_for_engine_switch(AsrEngineKind::Whisper, Some(hi_id), hi_id),
            None
        );
    }

    #[test]
    fn test_risk2_language_change_immediately_syncs_streaming_model() {
        use crate::commands::transcription::{
            AppState, streaming_model_for_language_change, sync_streaming_model_on_language_change,
        };
        use crate::storage::StorageState;
        use crate::storage::credentials::{CredentialError, CredentialStore, SecretString};
        use crate::transcription::streaming_asr::AsrEngineKind;
        use crate::transcription::streaming_models::{
            DEFAULT_STREAMING_MODEL_ID, HINDI_STREAMING_MODEL_ID,
        };
        use std::sync::Arc;

        struct NoopCreds;
        impl CredentialStore for NoopCreds {
            fn backend_name(&self) -> &'static str {
                "noop"
            }
            fn is_available(&self) -> bool {
                false
            }
            fn set_target(&self, _: &str, _: &str) -> Result<(), CredentialError> {
                Err(CredentialError::Unavailable("test".into()))
            }
            fn get_target(&self, _: &str) -> Result<Option<SecretString>, CredentialError> {
                Ok(None)
            }
            fn delete_target(&self, _: &str) -> Result<bool, CredentialError> {
                Ok(false)
            }
        }

        // Pure helper checks: Hindi -> indic-lekhan-hi, English preserves custom EN model,
        // Whisper/Hinglish/auto leave streaming_model untouched.
        assert_eq!(
            streaming_model_for_language_change(
                AsrEngineKind::SherpaOnnxStreaming,
                Some("hi"),
                "zipformer-indian-en"
            ),
            Some(HINDI_STREAMING_MODEL_ID.to_string())
        );
        assert_eq!(
            streaming_model_for_language_change(
                AsrEngineKind::SherpaOnnxStreaming,
                Some("Hindi"),
                DEFAULT_STREAMING_MODEL_ID
            ),
            Some(HINDI_STREAMING_MODEL_ID.to_string())
        );
        assert_eq!(
            streaming_model_for_language_change(
                AsrEngineKind::SherpaOnnxStreaming,
                Some("en"),
                "zipformer-indian-en"
            ),
            Some("zipformer-indian-en".to_string())
        );
        assert_eq!(
            streaming_model_for_language_change(
                AsrEngineKind::SherpaOnnxStreaming,
                Some("English"),
                HINDI_STREAMING_MODEL_ID
            ),
            Some(DEFAULT_STREAMING_MODEL_ID.to_string())
        );
        assert_eq!(
            streaming_model_for_language_change(
                AsrEngineKind::Whisper,
                Some("hi"),
                "zipformer-indian-en"
            ),
            None
        );
        assert_eq!(
            streaming_model_for_language_change(
                AsrEngineKind::SherpaOnnxStreaming,
                Some("hinglish"),
                "zipformer-indian-en"
            ),
            None
        );
        assert_eq!(
            streaming_model_for_language_change(
                AsrEngineKind::SherpaOnnxStreaming,
                Some("auto"),
                "zipformer-indian-en"
            ),
            None
        );

        // Storage-backed checks using an isolated temp directory (never touches real user data).
        let temp_dir = std::env::temp_dir().join(format!(
            "vc-risk2-lang-sync-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let storage = StorageState::with_dir_and_credentials(temp_dir.clone(), Arc::new(NoopCreds));
        let stores = storage.stores().unwrap();

        let mut initial = stores.settings.load().unwrap().settings;
        initial.asr_engine = "sherpa_onnx_streaming".to_string();
        initial.streaming_model = "zipformer-indian-en".to_string();
        initial.whisper_model = "small".to_string();
        stores.settings.save(initial).unwrap();

        let state = AppState::new();
        *state.active_engine.lock().unwrap() = AsrEngineKind::SherpaOnnxStreaming;

        // 1) English selection preserves custom user-selected English model.
        sync_streaming_model_on_language_change(&state, &storage, Some("en"));
        let s = stores.settings.load().unwrap().settings;
        assert_eq!(s.streaming_model, "zipformer-indian-en");
        assert_eq!(s.whisper_model, "small");

        // 2) Hindi selection immediately persists indic-lekhan-hi (no 300ms wait).
        sync_streaming_model_on_language_change(&state, &storage, Some("hi"));
        let s = stores.settings.load().unwrap().settings;
        assert_eq!(s.streaming_model, HINDI_STREAMING_MODEL_ID);
        assert_eq!(s.asr_engine, "sherpa_onnx_streaming");
        assert_eq!(s.whisper_model, "small");

        // 3) Rapid language changes: final selection always wins with no stale model.
        sync_streaming_model_on_language_change(&state, &storage, Some("en"));
        sync_streaming_model_on_language_change(&state, &storage, Some("hi"));
        assert_eq!(
            stores.settings.load().unwrap().settings.streaming_model,
            HINDI_STREAMING_MODEL_ID
        );
        sync_streaming_model_on_language_change(&state, &storage, Some("en"));
        assert_eq!(
            stores.settings.load().unwrap().settings.streaming_model,
            DEFAULT_STREAMING_MODEL_ID
        );

        // 4) Whisper engine is completely unaffected.
        *state.active_engine.lock().unwrap() = AsrEngineKind::Whisper;
        sync_streaming_model_on_language_change(&state, &storage, Some("hi"));
        let s = stores.settings.load().unwrap().settings;
        assert_eq!(s.streaming_model, DEFAULT_STREAMING_MODEL_ID);
        assert_eq!(s.whisper_model, "small");

        // 5) Active pipeline guard: does not overwrite persisted model while running.
        *state.active_engine.lock().unwrap() = AsrEngineKind::SherpaOnnxStreaming;
        state.try_mark_pipeline_running().unwrap();
        sync_streaming_model_on_language_change(&state, &storage, Some("hi"));
        assert_eq!(
            stores.settings.load().unwrap().settings.streaming_model,
            DEFAULT_STREAMING_MODEL_ID
        );
        state.stop_pipeline_workers().unwrap();

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
