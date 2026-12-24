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

        state.stop_pipeline_workers();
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

        // 1s speech + 600ms silence finalizes promptly on pause (retains <= 200ms = 3200 samples).
        assert!(
            scheduler
                .ingest_audio("microphone", vec![0.1f32; 16000], 16000)
                .is_none()
        );
        let sil_chunk = scheduler
            .ingest_audio("microphone", vec![0.0f32; 9600], 16000)
            .expect("should finalize on natural 550ms+ pause");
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

        // Upstream authoritative checksums are not bundled, so catalog reports false honestly.
        let catalog = mgr.list_catalog();
        assert!(!catalog.is_empty());
        assert!(catalog.iter().all(|item| !item.checksum_available));

        let _ = std::fs::remove_dir_all(&dir_path);
    }
}
