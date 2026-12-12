#[allow(clippy::unwrap_used, clippy::expect_used)]
mod suite {
    use crate::store::{AppStore, DEFAULT_CLIP_LIMIT, MAX_CLIP_LIMIT, UpdateStatus, UpdaterState};
    use apaste_core::CoreEngine;
    use apaste_core::model::ClipboardSnapshot;
    use apaste_core::updater::UpdateCheckResult;
    use apaste_platform::PlatformService;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tempfile::TempDir;

    fn make_store() -> (TempDir, Arc<CoreEngine>, AppStore) {
        let tmp = TempDir::new().unwrap();
        let engine = CoreEngine::open(Some(tmp.path().to_path_buf())).unwrap();
        let platform = Arc::new(PlatformService::new());
        let store = AppStore::new(Arc::clone(&engine), platform);
        (tmp, engine, store)
    }

    #[test]
    fn initial_query_params_and_pagination_bounds() {
        let (_tmp, engine, mut store) = make_store();
        assert_eq!(store.active_pinboard_id(), "all");
        assert_eq!(store.selected_type(), "all");
        assert!(!store.has_more_clips());

        let params = store.current_query_params();
        assert_eq!(params.search, None);
        assert_eq!(params.item_type, None);
        assert_eq!(params.pinboard_id, None);
        assert_eq!(params.limit, Some(DEFAULT_CLIP_LIMIT as u32));

        store.total_clips = 250;
        assert_eq!(store.total_clips(), 250);
        assert!(store.has_more_clips());
        store.loaded_limit = MAX_CLIP_LIMIT;
        assert!(!store.has_more_clips());

        store.search_query = "   ".to_owned();
        assert_eq!(store.current_query_params().search, None);
        store.search_query = "rust".to_owned();
        store.selected_type = "code".to_owned();
        store.active_pinboard_id = "board-1".to_owned();
        let filtered = store.current_query_params();
        assert_eq!(filtered.search.as_deref(), Some("rust"));
        assert_eq!(filtered.item_type.as_deref(), Some("code"));
        assert_eq!(filtered.pinboard_id.as_deref(), Some("board-1"));
        let _ = engine;
    }

    #[test]
    fn pinboard_cycling_and_reordering_respect_boundaries() {
        let (_tmp, engine, _) = make_store();
        let b1 = engine.create_pinboard("Work", Some("#2563EB")).unwrap();
        let b2 = engine.create_pinboard("Personal", Some("#059669")).unwrap();
        let platform = Arc::new(PlatformService::new());
        let mut store = AppStore::new(Arc::clone(&engine), platform);

        assert_eq!(store.next_pinboard_id(1), Some(b1.id.clone()));
        assert_eq!(store.next_pinboard_id(-1), Some(b2.id.clone()));

        store.active_pinboard_id = b1.id.clone();
        assert_eq!(store.next_pinboard_id(1), Some(b2.id.clone()));
        assert_eq!(store.next_pinboard_id(-1), Some("all".to_owned()));

        // Reordering out of bounds returns None; valid swaps return the new order.
        assert_eq!(store.compute_reordered_pinboards(&b1.id, -1), None);
        assert_eq!(store.compute_reordered_pinboards(&b2.id, 1), None);
        assert_eq!(
            store.compute_reordered_pinboards(&b1.id, 1),
            Some(vec![b2.id.clone(), b1.id.clone()])
        );
    }

    #[test]
    fn clamp_selected_index_handles_empty_and_shrunk_lists() {
        let (_tmp, engine, _) = make_store();
        engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("alpha".to_owned()),
                ..Default::default()
            })
            .unwrap();
        engine
            .ingest_snapshot(ClipboardSnapshot {
                plain_text: Some("beta".to_owned()),
                ..Default::default()
            })
            .unwrap();
        let platform = Arc::new(PlatformService::new());
        let mut store = AppStore::new(engine, platform);

        store.selected_index = 99;
        store.clamp_selected_index();
        assert_eq!(store.selected_index(), 1);

        store.clips.clear();
        store.clamp_selected_index();
        assert_eq!(store.selected_index(), 0);
    }

    #[test]
    fn updater_state_transitions_and_guards() {
        let mut state = UpdaterState::default();
        assert!(!state.should_skip_check());

        state.apply_available(
            UpdateCheckResult {
                current_version: "0.2.0".to_owned(),
                available_version: Some("0.3.0".to_owned()),
                notes: Some("Release notes".to_owned()),
                download_url: Some("https://example.com/apaste.zip".to_owned()),
                sha256: Some("abc".to_owned()),
                size: Some(1024),
                release_page_url: "https://example.com/releases/v0.3.0".to_owned(),
                can_install: true,
            },
            false,
        );
        assert_eq!(state.status, UpdateStatus::Available);
        assert!(
            !state.can_install,
            "non-replaceable install folder disables in-place install"
        );

        state.status = UpdateStatus::Ready;
        state.staged_exe = Some(PathBuf::from("staged.exe"));
        state.install_on_quit = true;
        assert!(state.should_skip_check());

        state.reset_after_install();
        assert_eq!(state.status, UpdateStatus::Idle);
        assert!(state.staged_exe.is_none());
        assert!(!state.install_on_quit);
        assert!(state.available_version.is_none());
    }
}
