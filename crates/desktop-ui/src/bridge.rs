use crate::backend::{ActionReceipt, ConsoleBackend, LibrarySongInput, SettingsInput};
use crate::error::ConsoleError;
use crate::lyrics::{
    LyricsCatalogData, LyricsImportInput, LyricsImportReceipt, LyricsPanelData, LyricsPreviewMode,
    LyricsResolveRequest, LyricsSnapshot,
};
use crate::model::ConsoleSnapshot;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleCommand {
    Hotkey(String),
    Undo(String),
    StartStream,
    EndStream,
    Reconnect,
    OpenDataDir,
    AddSong(String),
    QueueLibrarySong { song_id: String, title: String },
    AddBlindbox(String),
    ApproveRequest(String),
    RejectRequest(String),
    MoveQueueItem { item_id: String, to_index: i32 },
    RenameQueueItem { item_id: String, title: String },
    RemoveQueueItem(String),
    SuspendQueueItem(String),
    ResumeQueueItem(String),
    ClearQueue,
    RestoreLastSession,
    NewSession,
    CopySession(String),
    RestoreSession(String),
    DeleteSession(String),
    ExportSession(String),
    DismissRestore,
    ToggleOverlayHidden,
    SaveLibrarySong(LibrarySongInput),
    DeleteLibrarySong(String),
    BulkImportLibrary(String),
    UpdateSettings(SettingsInput),
    UpdateOverlayLayout(serde_json::Value),
    OpenPreview,
    OpenOverlayEditor,
}

pub trait ConsoleBridge: Send + Sync + 'static {
    fn snapshot(&self, now_ms: i64) -> Result<ConsoleSnapshot, ConsoleError>;

    fn dispatch(&self, command: ConsoleCommand, now_ms: i64)
        -> Result<ActionReceipt, ConsoleError>;

    fn observe(&self, _changed: Box<dyn FnMut() + Send>) -> Option<tokio::task::JoinHandle<()>> {
        None
    }

    fn request_notices(&self) -> Option<tokio::sync::watch::Receiver<serde_json::Value>> {
        None
    }

    fn frame_dir(&self) -> Option<std::path::PathBuf> {
        None
    }
    fn pick_artwork(&self) -> Result<Option<std::path::PathBuf>, String> {
        Err("此控制台不支持选择图片".into())
    }

    fn preview_url(&self) -> String {
        crate::ConsoleConfig::default().preview_url
    }

    fn lyrics_url(&self) -> String {
        String::new()
    }

    fn lyrics_catalog(&self) -> Result<LyricsCatalogData, ConsoleError> {
        Err(ConsoleError::new(
            "lyrics-service-unavailable",
            "未连接本地歌词服务：此控制台未注入歌词服务",
        ))
    }

    fn lyrics_panel(
        &self,
        _mode: LyricsPreviewMode,
        _local_only: bool,
        _now_ms: i64,
    ) -> Result<LyricsPanelData, ConsoleError> {
        Err(ConsoleError::new(
            "lyrics-service-unavailable",
            "未连接本地歌词服务：此控制台未注入歌词服务",
        ))
    }

    fn lyrics_panel_for_candidate(
        &self,
        mode: LyricsPreviewMode,
        local_only: bool,
        _candidate_song_id: Option<&str>,
        now_ms: i64,
    ) -> Result<LyricsPanelData, ConsoleError> {
        self.lyrics_panel(mode, local_only, now_ms)
    }

    fn resolve_lyrics_candidate(
        &self,
        _request: &LyricsResolveRequest,
        _now_ms: i64,
    ) -> Result<LyricsSnapshot, ConsoleError> {
        Err(ConsoleError::new(
            "lyrics-service-unavailable",
            "未连接本地歌词服务：此控制台不支持候选写回",
        ))
    }

    fn import_lyrics(
        &self,
        _input: LyricsImportInput,
        _now_ms: i64,
    ) -> Result<LyricsImportReceipt, ConsoleError> {
        Err(ConsoleError::new(
            "lyrics-service-unavailable",
            "未连接本地歌词服务：此控制台未注入歌词服务",
        ))
    }

    fn pick_lyrics_file(&self) -> Result<Option<std::path::PathBuf>, String> {
        Err("此控制台不支持选择歌词文件".into())
    }

    fn read_lyrics_file(&self, path: &std::path::Path) -> Result<(String, String), String> {
        crate::lyrics::read_lyrics_text_file(path)
    }

    fn hotkey_warning(&self) -> Option<String> {
        None
    }
}

impl ConsoleBridge for ConsoleBackend {
    fn snapshot(&self, now_ms: i64) -> Result<ConsoleSnapshot, ConsoleError> {
        self.snapshot_at(now_ms)
    }

    fn dispatch(
        &self,
        command: ConsoleCommand,
        now_ms: i64,
    ) -> Result<ActionReceipt, ConsoleError> {
        match command {
            ConsoleCommand::Hotkey(key) if crate::normalize_key(&key) == "F9" => {
                self.toggle_overlay_hidden(now_ms)
            }
            ConsoleCommand::Hotkey(key) => self.press_hotkey(&key, None, now_ms),
            ConsoleCommand::Undo(token) => self.undo_if_current(&token, now_ms),
            ConsoleCommand::StartStream => self.start_stream(now_ms),
            ConsoleCommand::EndStream => self.end_stream(now_ms),
            ConsoleCommand::Reconnect => self.reconnect(),
            ConsoleCommand::OpenDataDir => self.open_data_dir(),
            ConsoleCommand::AddSong(value) => self.add_song(&value, now_ms),
            ConsoleCommand::QueueLibrarySong { song_id, title } => {
                self.queue_library_song(&song_id, &title, now_ms)
            }
            ConsoleCommand::AddBlindbox(value) => self.add_blindbox(&value, now_ms),
            ConsoleCommand::ApproveRequest(request_id) => self.approve_request(&request_id, now_ms),
            ConsoleCommand::RejectRequest(request_id) => self.reject_request(&request_id, now_ms),
            ConsoleCommand::MoveQueueItem { item_id, to_index } => {
                self.move_queue_item(&item_id, to_index, now_ms)
            }
            ConsoleCommand::RenameQueueItem { item_id, title } => {
                self.rename_queue_item(&item_id, &title, now_ms)
            }
            ConsoleCommand::RemoveQueueItem(item_id) => self.remove_queue_item(&item_id, now_ms),
            ConsoleCommand::SuspendQueueItem(item_id) => self.suspend_queue_item(&item_id, now_ms),
            ConsoleCommand::ResumeQueueItem(item_id) => self.resume_queue_item(&item_id, now_ms),
            ConsoleCommand::ClearQueue => self.clear_queue(now_ms),
            ConsoleCommand::RestoreLastSession => self.restore_last_session(now_ms),
            ConsoleCommand::NewSession => self.new_session(now_ms),
            ConsoleCommand::CopySession(session_id) => self.copy_session(&session_id, now_ms),
            ConsoleCommand::RestoreSession(session_id) => self.restore_session(&session_id, now_ms),
            ConsoleCommand::DeleteSession(session_id) => self.delete_session(&session_id, now_ms),
            ConsoleCommand::ExportSession(session_id) => self.export_session(&session_id, now_ms),
            ConsoleCommand::DismissRestore => self.dismiss_restore(now_ms),
            ConsoleCommand::ToggleOverlayHidden => self.toggle_overlay_hidden(now_ms),
            ConsoleCommand::SaveLibrarySong(input) => self.save_library_song(&input, now_ms),
            ConsoleCommand::DeleteLibrarySong(id) => self.delete_library_song(&id, now_ms),
            ConsoleCommand::BulkImportLibrary(text) => self.bulk_import_library(&text, now_ms),
            ConsoleCommand::UpdateSettings(input) => self.update_settings(&input, now_ms),
            ConsoleCommand::UpdateOverlayLayout(layout) => {
                self.update_overlay_layout(layout, now_ms)
            }
            ConsoleCommand::OpenPreview => self.open_preview(),
            ConsoleCommand::OpenOverlayEditor => self.open_overlay_editor(),
        }
    }

    fn observe(&self, mut changed: Box<dyn FnMut() + Send>) -> Option<tokio::task::JoinHandle<()>> {
        let handle = self.runtime_handle();
        let mut events = handle.block_on(async { self.runtime_arc().lock().await.changes() });
        Some(handle.spawn(async move {
            while events.changed().await.is_ok() {
                changed();
            }
        }))
    }

    fn request_notices(&self) -> Option<tokio::sync::watch::Receiver<serde_json::Value>> {
        Some(
            self.runtime_handle()
                .block_on(async { self.runtime_arc().lock().await.request_notices() }),
        )
    }

    fn frame_dir(&self) -> Option<std::path::PathBuf> {
        self.frame_directory()
    }
    fn pick_artwork(&self) -> Result<Option<std::path::PathBuf>, String> {
        self.select_artwork()
    }

    fn preview_url(&self) -> String {
        self.config().preview_url
    }

    fn lyrics_url(&self) -> String {
        ConsoleBackend::lyrics_url(self)
    }

    fn lyrics_catalog(&self) -> Result<LyricsCatalogData, ConsoleError> {
        ConsoleBackend::lyrics_catalog(self)
    }

    fn lyrics_panel(
        &self,
        mode: LyricsPreviewMode,
        local_only: bool,
        now_ms: i64,
    ) -> Result<LyricsPanelData, ConsoleError> {
        ConsoleBackend::lyrics_panel(self, mode, local_only, now_ms)
    }

    fn lyrics_panel_for_candidate(
        &self,
        mode: LyricsPreviewMode,
        local_only: bool,
        candidate_song_id: Option<&str>,
        now_ms: i64,
    ) -> Result<LyricsPanelData, ConsoleError> {
        ConsoleBackend::lyrics_panel_for_candidate(
            self,
            mode,
            local_only,
            candidate_song_id,
            now_ms,
        )
    }

    fn resolve_lyrics_candidate(
        &self,
        request: &LyricsResolveRequest,
        now_ms: i64,
    ) -> Result<LyricsSnapshot, ConsoleError> {
        ConsoleBackend::resolve_lyrics_candidate(self, request, now_ms)
    }

    fn import_lyrics(
        &self,
        input: LyricsImportInput,
        now_ms: i64,
    ) -> Result<LyricsImportReceipt, ConsoleError> {
        ConsoleBackend::import_lyrics(self, input, now_ms)
    }

    fn pick_lyrics_file(&self) -> Result<Option<std::path::PathBuf>, String> {
        ConsoleBackend::pick_lyrics_file(self)
    }

    fn read_lyrics_file(&self, path: &std::path::Path) -> Result<(String, String), String> {
        ConsoleBackend::read_lyrics_file(self, path)
    }

    fn hotkey_warning(&self) -> Option<String> {
        ConsoleBackend::hotkey_warning(self)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use tokio::sync::Mutex;
    use zhouzhou_application::CoreRuntime;
    use zhouzhou_domain::SongLibrary;

    use super::*;

    fn backend() -> (tokio::runtime::Runtime, ConsoleBackend) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let core = CoreRuntime::fresh(json!({}), SongLibrary::default(), 1_000);
        let backend = ConsoleBackend::new(Arc::new(Mutex::new(core)), runtime.handle().clone());
        (runtime, backend)
    }

    #[test]
    fn external_settings_and_actions_signal_the_console_without_manual_refresh() {
        let (runtime, backend) = backend();
        let (notify, changes) = std::sync::mpsc::channel();
        let listener = backend
            .observe(Box::new(move || {
                let _ = notify.send(());
            }))
            .unwrap();
        runtime.block_on(async {
            backend
                .runtime_arc()
                .lock()
                .await
                .update_settings(json!({"layout":{"panel":{"theme":"lavender"}}}), 1100)
                .unwrap();
        });
        changes
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        assert_eq!(backend.snapshot_at(1200).unwrap().overlay.theme, "lavender");
        backend.add_song("外部点歌", 1300).unwrap();
        changes
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        assert_eq!(backend.snapshot_at(1400).unwrap().queue_count, 1);
        listener.abort();
    }

    #[test]
    fn bridge_dispatches_actions_and_returns_updated_snapshot() {
        let (_runtime, backend) = backend();
        let command = ConsoleCommand::AddSong("晴天".to_string());
        assert_eq!(bridge_dispatch(&backend, command), "已添加歌曲：晴天");
        let snapshot = ConsoleBridge::snapshot(&backend, 1_100).unwrap();
        assert_eq!(snapshot.queue_count, 1);
        assert_eq!(snapshot.queue[0].title, "晴天");
    }

    #[test]
    fn undo_rejects_a_changed_target_and_respects_the_undo_limit() {
        let (_runtime, backend) = backend();
        assert!(backend.snapshot_at(1_000).unwrap().undo_token.is_empty());
        backend.add_song("晴天", 1_100).unwrap();
        let first = backend.snapshot_at(1_110).unwrap();
        assert_eq!(first.undo_label, "撤销加歌");
        backend.add_song("青花瓷", 1_200).unwrap();
        let error = backend
            .dispatch(ConsoleCommand::Undo(first.undo_token), 1_210)
            .unwrap_err();
        assert_eq!(error.code, "undo-changed");
        let next = backend.snapshot_at(1_220).unwrap();
        assert_eq!(next.queue_count, 2);
        backend
            .dispatch(ConsoleCommand::Undo(next.undo_token), 1_230)
            .unwrap();
        let result = backend.snapshot_at(1_240).unwrap();
        assert_eq!(result.queue_count, 1);
        assert_eq!(result.queue[0].title, "晴天");
        assert!(result.undo_token.is_empty());
    }

    #[test]
    fn waiting_list_edits_protect_the_live_or_paused_song() {
        let (_runtime, backend) = backend();
        backend.add_song("晴天", 1_100).unwrap();
        backend.add_song("夜曲", 1_200).unwrap();
        backend.add_song("后来", 1_300).unwrap();
        let rows = backend.snapshot_at(1_350).unwrap().queue;
        backend.dispatch_hotkey_at("F1", 1_400).unwrap();
        for now in [1_500, 1_700] {
            assert!(backend.move_queue_item(&rows[1].id, 0, now).is_err());
            assert!(backend.remove_queue_item(&rows[0].id, now).is_err());
            assert!(backend.suspend_queue_item(&rows[0].id, now).is_err());
            assert!(backend.move_queue_item("stale", 1, now).is_err());
            backend.dispatch_hotkey_at("F2", now + 100).unwrap();
        }
        backend.move_queue_item(&rows[2].id, 1, 1_900).unwrap();
        let result = backend.snapshot_at(2_000).unwrap();
        assert!(result.is_singing);
        assert_eq!(result.current.unwrap().title, "晴天");
        assert_eq!(result.queue[1].title, "后来");
    }

    #[test]
    fn an_unopened_blindbox_cannot_start_a_performance() {
        let (_runtime, backend) = backend();
        backend.add_blindbox("古风", 1_100).unwrap();
        let error = backend.dispatch_hotkey_at("F1", 1_200).unwrap_err();
        assert_eq!(error.code, "draw-first");
        let snapshot = backend.snapshot_at(1_300).unwrap();
        assert!(!snapshot.is_singing);
        assert!(!snapshot.has_started);
        assert_eq!(snapshot.queue_count, 1);
    }

    #[test]
    fn bridge_suspends_and_resumes_queue_items() {
        let (_runtime, backend) = backend();
        bridge_dispatch(&backend, ConsoleCommand::AddSong("晴天".into()));
        let snapshot = ConsoleBridge::snapshot(&backend, 1_100).unwrap();
        let item_id = snapshot.queue[0].id.clone();
        assert_eq!(
            bridge_dispatch(&backend, ConsoleCommand::SuspendQueueItem(item_id.clone())),
            "已挂起，等待恢复"
        );
        let snapshot = ConsoleBridge::snapshot(&backend, 1_200).unwrap();
        assert_eq!(snapshot.queue_count, 0);
        assert_eq!(snapshot.suspended.len(), 1);
        assert_eq!(snapshot.suspended[0].id, item_id);
        assert_eq!(
            bridge_dispatch(&backend, ConsoleCommand::ResumeQueueItem(item_id)),
            "已恢复到队列末尾"
        );
        let snapshot = ConsoleBridge::snapshot(&backend, 1_300).unwrap();
        assert_eq!(snapshot.queue_count, 1);
        assert!(snapshot.suspended.is_empty());
    }

    #[test]
    fn legacy_hotkeys_skip_waiting_song_and_toggle_overlay() {
        let (_runtime, backend) = backend();
        bridge_dispatch(&backend, ConsoleCommand::AddSong("晴天".into()));
        bridge_dispatch(&backend, ConsoleCommand::Hotkey("F5".into()));
        let snapshot = backend.snapshot_at(1_200).unwrap();
        assert_eq!(snapshot.queue_count, 0);

        bridge_dispatch(&backend, ConsoleCommand::Hotkey("F9".into()));
        let updated = backend.snapshot_at(1_300).unwrap();
        assert_ne!(updated.overlay_hidden, snapshot.overlay_hidden);
    }

    #[test]
    fn bridge_surfaces_domain_errors_without_panicking() {
        let (_runtime, backend) = backend();
        let error =
            ConsoleBridge::dispatch(&backend, ConsoleCommand::Hotkey("F1".to_string()), 1_100)
                .unwrap_err();
        assert_eq!(error.code, "queue-empty");
    }

    fn bridge_dispatch(backend: &ConsoleBackend, command: ConsoleCommand) -> String {
        ConsoleBridge::dispatch(backend, command, 1_100)
            .unwrap()
            .message
    }
}
