use std::{
    cell::Cell,
    fmt,
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use chrono::{Local, TimeZone};
#[cfg(windows)]
mod tray;

use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};
mod artwork;
mod editor;
mod lyrics;

use crate::{
    backend::{unix_time_ms, LibrarySongInput, SettingsInput},
    bridge::{ConsoleBridge, ConsoleCommand},
    error::ConsoleError,
    model::ConsoleSnapshot,
};

mod generated {
    include!("ui.rs");
}

pub use generated::ConsoleWindow;
use generated::{
    DanmakuEventRow, FanStatRow, LibraryRow, PendingRow, QueueRow, SessionRow, StatRow, SungRow,
    WorkflowRow,
};

type QuitHandler = Box<dyn Fn() + Send + Sync + 'static>;

#[derive(Debug)]
pub enum DesktopError {
    Platform(slint::PlatformError),
    Ui(String),
}

impl fmt::Display for DesktopError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Platform(error) => write!(formatter, "无法启动桌面界面：{error}"),
            Self::Ui(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for DesktopError {}

impl From<slint::PlatformError> for DesktopError {
    fn from(error: slint::PlatformError) -> Self {
        Self::Platform(error)
    }
}

pub struct ConsoleApp {
    observer: Option<tokio::task::JoinHandle<()>>,
    timer: Rc<slint::Timer>,
    bridge: Arc<dyn ConsoleBridge>,
    quit_handler: Arc<Mutex<Option<QuitHandler>>>,
    ui: ConsoleWindow,
}

impl Drop for ConsoleApp {
    fn drop(&mut self) {
        if let Some(observer) = self.observer.take() {
            observer.abort();
        }
        self.timer.stop();
    }
}

fn window_active(ui: &ConsoleWindow) -> bool {
    if !ui.window().is_visible() {
        return false;
    }
    // Windows can minimize from the taskbar without a Slint property update.
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use zhouzhou_platform_windows::WindowHandle;
        let owner = ui.window().window_handle();
        if let Ok(handle) = owner.window_handle() {
            if let RawWindowHandle::Win32(win) = handle.as_raw() {
                if let Some(hwnd) = WindowHandle::from_raw(win.hwnd.get()) {
                    return !hwnd.is_minimized();
                }
            }
        }
    }
    !ui.window().is_minimized()
}

fn preview_selected(ui: &ConsoleWindow) -> bool {
    ui.get_tab() == 7 || (ui.get_tab() == 0 && ui.get_dock_tab() == 2)
}

/// Keep the small preview static unless the visible queue needs to scroll.
fn preview_animating(ui: &ConsoleWindow) -> bool {
    if ui.get_tab() == 7 {
        return true;
    }
    if !preview_selected(ui) || !ui.get_is_live() || ui.get_overlay_hidden() {
        return false;
    }
    let draft = ui.global::<generated::OverlayDraft>();
    let rows = draft.get_list_count().parse::<i32>().unwrap_or(5);
    let limit = if rows == 0 { 5 } else { rows.clamp(3, 5) };
    draft.get_show_list() && ui.get_queue_count() > limit
}

fn update_progress(ui: &ConsoleWindow, ms: i64) {
    let duration = ui.get_duration_ms();
    ui.set_song_progress(if duration > 0. {
        (ms as f32 / duration).clamp(0., 1.)
    } else {
        0.
    });
}

fn paint_clock(ui: &ConsoleWindow, base: [i32; 4], elapsed: i64) {
    use crate::model::format_duration;
    let update = |old: slint::SharedString, ms: i32, set: &dyn Fn(slint::SharedString)| {
        let text = format_duration(i64::from(ms) + elapsed);
        if old != text {
            set(text.into());
        }
    };
    if ui.get_is_live() {
        update(ui.get_wall_text(), base[0], &|s| ui.set_wall_text(s));
    }
    if ui.get_is_singing() {
        update(ui.get_song_text(), base[1], &|s| {
            ui.global::<generated::OverlayDraft>().set_timer(s.clone());
            ui.set_song_text(s);
            update_progress(ui, i64::from(base[1]) + elapsed);
        });
        update(ui.get_total_text(), base[2], &|s| ui.set_total_text(s));
    }
    if ui.get_is_break() {
        update(ui.get_break_text(), base[3], &|s| ui.set_break_text(s));
    }
}

impl ConsoleApp {
    pub fn new(bridge: Arc<dyn ConsoleBridge>) -> Result<Self, DesktopError> {
        let ui = ConsoleWindow::new()?;
        ui.set_app_version(env!("CARGO_PKG_VERSION").into());
        if let Some((width, height)) = requested_window_size() {
            ui.window().set_size(slint::LogicalSize::new(width, height));
        }
        let quit_handler: Arc<Mutex<Option<QuitHandler>>> = Arc::new(Mutex::new(None));

        // Subscribe before the initial read. Collapse bursts to one pending UI task.
        let listening_ui = ui.as_weak();
        let state_bridge = Arc::clone(&bridge);
        let queued = Arc::new(AtomicBool::new(false));
        let observer = bridge.observe(Box::new(move || {
            if queued.swap(true, Ordering::AcqRel) {
                return;
            }
            let done = Arc::clone(&queued);
            let bridge = Arc::clone(&state_bridge);
            if listening_ui
                .upgrade_in_event_loop(move |ui| {
                    done.store(false, Ordering::Release);
                    refresh_window(&ui, bridge.as_ref(), false);
                })
                .is_err()
            {
                queued.store(false, Ordering::Release);
            }
        }));
        let has_observer = observer.is_some();
        let time_base = Rc::new(Cell::new((Instant::now(), [0; 4])));
        let capture = Rc::clone(&time_base);
        ui.on_anchor_clock(move |wall, song, total, rest| {
            capture.set((Instant::now(), [wall, song, total, rest]))
        });
        install_callbacks(
            &ui,
            Arc::clone(&bridge),
            Arc::clone(&quit_handler),
            has_observer,
        );
        refresh_window(&ui, bridge.as_ref(), true);

        let timer = Rc::new(slint::Timer::default());
        let weak_timer = Rc::downgrade(&timer);
        let timer_ui = ui.as_weak();
        let timer_bridge = Arc::clone(&bridge);
        let preview_shown = Rc::new(Cell::new(false));
        let timer_preview_shown = Rc::clone(&preview_shown);
        let poll = !has_observer;
        let mut notices = bridge.request_notices();
        let last_poll = Rc::new(Cell::new(None::<Instant>));
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                if let Some(ui) = timer_ui.upgrade() {
                    lyrics::pump(&ui);
                    let active = window_active(&ui);
                    if let Some(rx) = notices
                        .as_mut()
                        .filter(|rx| rx.has_changed().unwrap_or(false))
                    {
                        let notice = rx.borrow_and_update();
                        if active && ui.get_tab() == 0 && !ui.get_overlay_hidden() {
                            let text =
                                |field: &str| notice[field].as_str().unwrap_or_default().into();
                            ui.invoke_request_result(
                                text("status"),
                                text("nick"),
                                text("title"),
                                text("reason"),
                                notice["position"].as_i64().unwrap_or(0) as i32,
                            );
                        }
                    }
                    let animating = active && preview_animating(&ui);
                    let interval = Duration::from_millis(if animating { 16 } else { 100 });
                    if let Some(timer) = weak_timer.upgrade() {
                        if timer.interval() != interval {
                            timer.set_interval(interval);
                        }
                    }
                    // Time is anchored to Instant, so restoring needs no catch-up frames.
                    if !active {
                        timer_preview_shown.set(false);
                        return;
                    }
                    if poll {
                        let due = last_poll.get().is_none_or(|last: Instant| {
                            last.elapsed() >= Duration::from_millis(250)
                        });
                        if due {
                            last_poll.set(Some(Instant::now()));
                            refresh_window(&ui, timer_bridge.as_ref(), false);
                        }
                    }
                    let (anchor, base) = time_base.get();
                    let elapsed = anchor.elapsed().as_millis().min(i32::MAX as u128) as i32;
                    if !ui.get_is_ended()
                        && (ui.get_is_live() || ui.get_is_break() || ui.get_is_singing())
                    {
                        paint_clock(&ui, base, i64::from(elapsed));
                    }
                    let preview = preview_selected(&ui);
                    if !poll && (animating || (preview && !timer_preview_shown.get())) {
                        ui.global::<generated::OverlayDraft>()
                            .invoke_tick_preview(elapsed);
                        lyrics::tick(&ui, elapsed);
                    }
                    timer_preview_shown.set(preview);
                    let warning = timer_bridge.hotkey_warning().unwrap_or_default();
                    if ui.get_hotkey_warning() != warning {
                        ui.set_hotkey_warning(warning.into());
                    }
                }
            },
        );

        Ok(Self {
            observer,
            timer,
            bridge,
            quit_handler,
            ui,
        })
    }

    pub fn set_quit_handler(&self, handler: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut target) = self.quit_handler.lock() {
            *target = Some(Box::new(handler));
        }
    }

    pub fn window(&self) -> &ConsoleWindow {
        &self.ui
    }

    pub fn bridge(&self) -> &Arc<dyn ConsoleBridge> {
        &self.bridge
    }

    pub fn refresh(&self) {
        refresh_window(&self.ui, self.bridge.as_ref(), true);
    }

    pub fn show(&self) -> Result<(), DesktopError> {
        self.ui
            .show()
            .map_err(|error| DesktopError::Ui(error.to_string()))
    }

    pub fn run(self) -> Result<(), DesktopError> {
        self.show()?;
        #[cfg(windows)]
        let _tray = tray::install(&self.ui);
        slint::run_event_loop_until_quit().map_err(DesktopError::Platform)?;
        Ok(())
    }
}

fn requested_window_size() -> Option<(f32, f32)> {
    let value = std::env::var("ZHOUZHOU_WINDOW_SIZE").ok()?;
    let (width, height) = value.split_once('x')?;
    let width = width.trim().parse::<f32>().ok()?;
    let height = height.trim().parse::<f32>().ok()?;
    (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
        .then_some((width, height))
}

pub fn run_console(bridge: Arc<dyn ConsoleBridge>) -> Result<(), DesktopError> {
    ConsoleApp::new(bridge)?.run()
}

fn install_callbacks(
    ui: &ConsoleWindow,
    bridge: Arc<dyn ConsoleBridge>,
    quit_handler: Arc<Mutex<Option<QuitHandler>>>,
    has_observer: bool,
) {
    let refresh_after_dispatch = !has_observer;
    let song_names = ui.global::<generated::SongNames>();
    song_names.set_limit(zhouzhou_domain::song_title::LIMIT as i32);
    song_names.on_length(|value| zhouzhou_domain::song_title::length(&value) as i32);
    let weak = ui.as_weak();
    song_names.on_copy_title(move |title| {
        let Some(ui) = weak.upgrade() else { return };
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        if clipboard_copy(title) {
            set_notice(&ui, &format!("已复制歌名《{title}》"), false);
        } else {
            set_notice(&ui, "歌名复制失败，请重试", true);
        }
    });
    let weak = ui.as_weak();
    ui.on_trimmed(|value| value.trim().into());
    ui.on_preview_danmaku(|text| {
        use zhouzhou_domain::{
            danmaku::ItemKindWire, parse_command, parse_hold_command, HoldCommand,
        };
        if let Some(hold) = parse_hold_command(&text) {
            return match hold {
                HoldCommand::Suspend => "挂起自己的歌曲".into(),
                HoldCommand::Resume => "恢复到队尾".into(),
            };
        }
        let Some(command) = parse_command(&text) else {
            return "普通弹幕".into();
        };
        let kind = match command.kind {
            ItemKindWire::Song => "歌曲",
            ItemKindWire::Blindbox => "盲盒",
        };
        format!("{kind} · {}", command.value).into()
    });
    ui.on_filter_library(|rows, query, tag| {
        let q = query.trim().to_lowercase();
        if q.is_empty() && tag.is_empty() {
            return rows;
        }
        ModelRc::new(VecModel::from(
            rows.iter()
                .filter(|song| {
                    (tag.is_empty() || song.tags.split(" / ").any(|t| t == tag.as_str()))
                        && (q.is_empty()
                            || [
                                &song.title,
                                &song.artist,
                                &song.aliases,
                                &song.tags,
                                &song.credit,
                            ]
                            .iter()
                            .any(|v| v.to_lowercase().contains(&q)))
                })
                .collect::<Vec<_>>(),
        ))
    });
    ui.on_filter_workflow(|rows, status| {
        if status == "all" {
            return rows;
        }
        ModelRc::new(VecModel::from(
            rows.iter()
                .filter(|row| row.status_key == status)
                .collect::<Vec<_>>(),
        ))
    });
    ui.on_filter_danmaku_event(|rows, only| {
        if !only {
            return rows;
        }
        ModelRc::new(VecModel::from(
            rows.iter()
                .filter(|row| row.song_request)
                .collect::<Vec<_>>(),
        ))
    });
    ui.on_feedback(move |message, error| {
        if let Some(ui) = weak.upgrade() {
            set_notice(&ui, &message, error);
        }
    });
    let weak = ui.as_weak();
    let handler = Arc::clone(&bridge);
    ui.on_reconnect_requested(move || {
        execute(
            &weak,
            handler.as_ref(),
            ConsoleCommand::Reconnect,
            refresh_after_dispatch,
        );
    });
    let weak = ui.as_weak();
    let handler = Arc::clone(&bridge);
    ui.on_open_data_requested(move || {
        execute(
            &weak,
            handler.as_ref(),
            ConsoleCommand::OpenDataDir,
            refresh_after_dispatch,
        );
    });
    let weak = ui.as_weak();
    let handler = Arc::clone(&bridge);
    ui.on_clear_requested(move || {
        execute(
            &weak,
            handler.as_ref(),
            ConsoleCommand::ClearQueue,
            refresh_after_dispatch,
        );
    });
    let weak = ui.as_weak();
    let handler = Arc::clone(&bridge);
    ui.on_restore_session_requested(move |id| {
        execute(
            &weak,
            handler.as_ref(),
            ConsoleCommand::RestoreSession(id.to_string()),
            refresh_after_dispatch,
        );
    });
    let weak = ui.as_weak();
    let handler = Arc::clone(&bridge);
    ui.on_switches_requested(move |accept_requests, review_enabled| {
        execute(
            &weak,
            handler.as_ref(),
            ConsoleCommand::UpdateSettings(SettingsInput::Switches {
                accept_requests,
                review_enabled,
            }),
            refresh_after_dispatch,
        );
    });
    let weak = ui.as_weak();
    let bridge_for_hotkey = Arc::clone(&bridge);
    ui.on_hotkey_requested(move |key| {
        execute(
            &weak,
            bridge_for_hotkey.as_ref(),
            ConsoleCommand::Hotkey(key.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_undo = Arc::clone(&bridge);
    ui.on_undo_requested(move |token| {
        execute(
            &weak,
            bridge_for_undo.as_ref(),
            ConsoleCommand::Undo(token.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_start = Arc::clone(&bridge);
    ui.on_start_requested(move || {
        execute(
            &weak,
            bridge_for_start.as_ref(),
            ConsoleCommand::StartStream,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_end = Arc::clone(&bridge);
    ui.on_end_requested(move || {
        execute(
            &weak,
            bridge_for_end.as_ref(),
            ConsoleCommand::EndStream,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_song = Arc::clone(&bridge);
    ui.on_add_song_requested(move |value| {
        execute(
            &weak,
            bridge_for_song.as_ref(),
            ConsoleCommand::AddSong(value.to_string()),
            refresh_after_dispatch,
        )
    });

    let weak = ui.as_weak();
    let bridge_for_pick = Arc::clone(&bridge);
    ui.on_queue_library_requested(move |song_id, title| {
        execute(
            &weak,
            bridge_for_pick.as_ref(),
            ConsoleCommand::QueueLibrarySong {
                song_id: song_id.to_string(),
                title: title.to_string(),
            },
            refresh_after_dispatch,
        )
    });

    let weak = ui.as_weak();
    let bridge_for_blindbox = Arc::clone(&bridge);
    ui.on_add_blindbox_requested(move |value| {
        execute(
            &weak,
            bridge_for_blindbox.as_ref(),
            ConsoleCommand::AddBlindbox(value.to_string()),
            refresh_after_dispatch,
        )
    });

    let weak = ui.as_weak();
    let bridge_for_approve = Arc::clone(&bridge);
    ui.on_approve_requested(move |request_id| {
        execute(
            &weak,
            bridge_for_approve.as_ref(),
            ConsoleCommand::ApproveRequest(request_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_reject = Arc::clone(&bridge);
    ui.on_reject_requested(move |request_id| {
        execute(
            &weak,
            bridge_for_reject.as_ref(),
            ConsoleCommand::RejectRequest(request_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_move = Arc::clone(&bridge);
    ui.on_move_queue_requested(move |item_id, to_index| {
        execute(
            &weak,
            bridge_for_move.as_ref(),
            ConsoleCommand::MoveQueueItem {
                item_id: item_id.to_string(),
                to_index,
            },
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_remove = Arc::clone(&bridge);
    ui.on_remove_queue_requested(move |item_id| {
        execute(
            &weak,
            bridge_for_remove.as_ref(),
            ConsoleCommand::RemoveQueueItem(item_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_suspend = Arc::clone(&bridge);
    ui.on_suspend_queue_requested(move |item_id| {
        execute(
            &weak,
            bridge_for_suspend.as_ref(),
            ConsoleCommand::SuspendQueueItem(item_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_resume = Arc::clone(&bridge);
    ui.on_resume_queue_requested(move |item_id| {
        execute(
            &weak,
            bridge_for_resume.as_ref(),
            ConsoleCommand::ResumeQueueItem(item_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_rename = Arc::clone(&bridge);
    ui.on_rename_queue_requested(move |item_id, title| {
        let title = title.trim().to_string();
        if title.is_empty() {
            if let Some(ui) = weak.upgrade() {
                set_notice(&ui, "歌曲名不能为空", true);
            }
            return false;
        }
        execute(
            &weak,
            bridge_for_rename.as_ref(),
            ConsoleCommand::RenameQueueItem {
                item_id: item_id.to_string(),
                title,
            },
            refresh_after_dispatch,
        )
    });

    let weak = ui.as_weak();
    let bridge_for_restore = Arc::clone(&bridge);
    ui.on_restore_requested(move || {
        execute(
            &weak,
            bridge_for_restore.as_ref(),
            ConsoleCommand::RestoreLastSession,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_new_session = Arc::clone(&bridge);
    ui.on_new_session_requested(move || {
        execute(
            &weak,
            bridge_for_new_session.as_ref(),
            ConsoleCommand::NewSession,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_export_session = Arc::clone(&bridge);
    ui.on_export_session_requested(move |session_id| {
        execute(
            &weak,
            bridge_for_export_session.as_ref(),
            ConsoleCommand::ExportSession(session_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_copy_session = Arc::clone(&bridge);
    ui.on_copy_session_requested(move |session_id| {
        execute(
            &weak,
            bridge_for_copy_session.as_ref(),
            ConsoleCommand::CopySession(session_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_delete_session = Arc::clone(&bridge);
    ui.on_delete_session_requested(move |session_id| {
        execute(
            &weak,
            bridge_for_delete_session.as_ref(),
            ConsoleCommand::DeleteSession(session_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_dismiss = Arc::clone(&bridge);
    ui.on_dismiss_restore_requested(move || {
        execute(
            &weak,
            bridge_for_dismiss.as_ref(),
            ConsoleCommand::DismissRestore,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_overlay = Arc::clone(&bridge);
    ui.on_toggle_overlay_requested(move || {
        execute(
            &weak,
            bridge_for_overlay.as_ref(),
            ConsoleCommand::ToggleOverlayHidden,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_preview = Arc::clone(&bridge);
    ui.on_open_preview_requested(move || {
        execute(
            &weak,
            bridge_for_preview.as_ref(),
            ConsoleCommand::OpenPreview,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_editor = Arc::clone(&bridge);
    ui.on_open_editor_requested(move || {
        execute(
            &weak,
            bridge_for_editor.as_ref(),
            ConsoleCommand::OpenOverlayEditor,
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_edit = Arc::clone(&bridge);
    ui.on_edit_library_requested(move |song_id| {
        fill_library_form(&weak, bridge_for_edit.as_ref(), song_id.as_str());
    });

    let weak = ui.as_weak();
    let bridge_for_save = Arc::clone(&bridge);
    ui.on_save_library_requested(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let input = LibrarySongInput {
            aliases: ui.get_library_aliases().to_string(),
            duration: ui.get_library_duration().to_string(),
            allow_blindbox: ui.get_library_blindbox(),
            id: ui.get_library_song_id().to_string(),
            title: ui.get_library_title().to_string(),
            tags: ui.get_library_tags().to_string(),
            artist: ui.get_library_artist().to_string(),
            lyricist: ui.get_library_lyricist().to_string(),
            composer: ui.get_library_composer().to_string(),
            cue: ui.get_library_cue().to_string(),
        };
        execute(
            &weak,
            bridge_for_save.as_ref(),
            ConsoleCommand::SaveLibrarySong(input),
            refresh_after_dispatch,
        );
    });

    ui.on_reset_library_form_requested({
        let weak = ui.as_weak();
        let bridge_for_reset = Arc::clone(&bridge);
        move || {
            if let Some(ui) = weak.upgrade() {
                clear_library_form(&ui);
                refresh_window(&ui, bridge_for_reset.as_ref(), true);
            }
        }
    });

    let weak = ui.as_weak();
    let bridge_for_delete = Arc::clone(&bridge);
    ui.on_delete_library_requested(move |song_id| {
        execute(
            &weak,
            bridge_for_delete.as_ref(),
            ConsoleCommand::DeleteLibrarySong(song_id.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_bulk = Arc::clone(&bridge);
    ui.on_bulk_import_requested(move |text| {
        execute(
            &weak,
            bridge_for_bulk.as_ref(),
            ConsoleCommand::BulkImportLibrary(text.to_string()),
            refresh_after_dispatch,
        );
    });

    let weak = ui.as_weak();
    let bridge_for_settings = Arc::clone(&bridge);
    ui.on_save_settings_requested(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        for (page, dirty) in [
            (4, ui.get_live_dirty()),
            (5, ui.get_rules_dirty()),
            (6, ui.get_keys_dirty()),
        ] {
            if !dirty {
                continue;
            }
            let input = match page {
                4 => SettingsInput::Live {
                    room_id: ui.get_setting_room_id().to_string(),
                    auto_start_on_live: ui.get_setting_auto_start(),
                },
                5 => SettingsInput::Rules {
                    auto_approve_enabled: ui.get_setting_auto_approve_enabled(),
                    auto_approve_level: ui.get_setting_auto_approve_level().to_string(),
                    auto_approve_fan_club_only: ui.get_setting_fan_club_only(),
                    queue_max: ui.get_setting_queue_max().to_string(),
                    per_user_queue_max: ui.get_setting_per_user_max().to_string(),
                    duplicate_policy: ui.get_setting_duplicate_policy().to_string(),
                    undo_levels: ui.get_setting_undo_levels().to_string(),
                },
                6 => SettingsInput::Keys([
                    ui.get_setting_hotkey_start_next().to_string(),
                    ui.get_setting_hotkey_break().to_string(),
                    ui.get_setting_hotkey_draw().to_string(),
                    ui.get_setting_hotkey_undo().to_string(),
                    ui.get_setting_hotkey_resing_or_skip().to_string(),
                    ui.get_setting_hotkey_approve().to_string(),
                    ui.get_setting_hotkey_reject().to_string(),
                    ui.get_setting_hotkey_toggle_hidden().to_string(),
                ]),
                _ => return,
            };
            execute(
                &weak,
                bridge_for_settings.as_ref(),
                ConsoleCommand::UpdateSettings(input),
                refresh_after_dispatch,
            );
        }
    });

    editor::install(ui, Arc::clone(&bridge), refresh_after_dispatch);
    lyrics::install(ui, Arc::clone(&bridge), refresh_after_dispatch);
    let weak = ui.as_weak();
    let revert_bridge = Arc::clone(&bridge);
    ui.on_revert_settings_requested(move || {
        if let Some(ui) = weak.upgrade() {
            clear_page_dirty(&ui);
            refresh_window(&ui, revert_bridge.as_ref(), false);
            set_notice(&ui, "已恢复本页保存的设置", false);
        }
    });

    let weak = ui.as_weak();
    let bridge_for_refresh = Arc::clone(&bridge);
    ui.on_refresh_requested(move || {
        if let Some(ui) = weak.upgrade() {
            refresh_window(&ui, bridge_for_refresh.as_ref(), true);
            set_notice(&ui, "状态已刷新", false);
        }
    });

    let quitter = ui.as_weak();
    ui.on_quit_requested(move || {
        if let Ok(handler) = quit_handler.lock() {
            if let Some(handler) = handler.as_ref() {
                handler();
            }
        }
        if let Some(ui) = quitter.upgrade() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    });

    let _ = &bridge;
}

fn clear_page_dirty(ui: &ConsoleWindow) {
    match ui.get_tab() {
        4 => ui.set_live_dirty(false),
        5 => ui.set_rules_dirty(false),
        6 => ui.set_keys_dirty(false),
        _ => {}
    }
}

fn execute(
    weak: &Weak<ConsoleWindow>,
    bridge: &dyn ConsoleBridge,
    command: ConsoleCommand,
    refresh_after_dispatch: bool,
) -> bool {
    let now = unix_time_ms();
    let settings = match &command {
        ConsoleCommand::UpdateSettings(input) => Some(match input {
            SettingsInput::Live { .. } => 4,
            SettingsInput::Rules { .. } => 5,
            SettingsInput::Keys(_) => 6,
            SettingsInput::Switches { .. } => 0,
        }),
        _ => None,
    };
    let library_save = matches!(
        &command,
        ConsoleCommand::SaveLibrarySong(_) | ConsoleCommand::BulkImportLibrary(_)
    );
    match bridge.dispatch(command, now) {
        Ok(receipt) => {
            if let Some(ui) = weak.upgrade() {
                match settings {
                    Some(4) => ui.set_live_dirty(false),
                    Some(5) => ui.set_rules_dirty(false),
                    Some(6) => ui.set_keys_dirty(false),
                    _ => {}
                }
                if library_save {
                    ui.set_library_dialog("".into());
                    clear_library_form(&ui);
                    ui.set_bulk_import_text("".into());
                }
                set_notice(&ui, &receipt.message, false);
                if refresh_after_dispatch {
                    refresh_window(&ui, bridge, false);
                }
            }
            true
        }
        Err(error) => {
            if let Some(ui) = weak.upgrade() {
                set_notice(&ui, &error.message, true);
            }
            false
        }
    }
}

fn clipboard_copy(text: &str) -> bool {
    use slint::platform::Clipboard::DefaultClipboard;

    // Slint 1.19 exposes the active platform through its generated-code API.
    slint::private_unstable_api::ensure_context().is_ok_and(|context| {
        let platform = context.platform();
        platform.set_clipboard_text(text, DefaultClipboard);
        platform.clipboard_text(DefaultClipboard).as_deref() == Some(text)
    })
}

fn set_notice(ui: &ConsoleWindow, message: &str, is_error: bool) {
    ui.set_notice(message.into());
    ui.set_notice_error(is_error);
    ui.invoke_restart_toast();
}

fn refresh_window(ui: &ConsoleWindow, bridge: &dyn ConsoleBridge, _force_forms: bool) {
    match bridge.snapshot(unix_time_ms()) {
        Ok(snapshot) => {
            let warning = bridge.hotkey_warning().unwrap_or_default();
            apply_snapshot(ui, &snapshot, &warning);
        }
        Err(error) => {
            set_notice(ui, &ConsoleError::diagnostic_text(&error), true);
        }
    }
}

fn apply_snapshot(ui: &ConsoleWindow, snapshot: &ConsoleSnapshot, hotkey_warning: &str) {
    ui.set_status_key(snapshot.status_key.clone().into());
    ui.set_status_label(snapshot.status_label.clone().into());
    ui.set_status_detail(snapshot.status_detail.clone().into());
    ui.set_session_id(snapshot.session_id.clone().into());
    ui.set_has_started(snapshot.has_started);
    ui.set_is_live(snapshot.is_live);
    ui.set_is_ended(snapshot.is_ended);
    ui.set_is_singing(snapshot.is_singing);
    ui.set_paused_song(snapshot.paused_song);
    ui.set_is_break(snapshot.is_break);
    ui.set_undo_token(snapshot.undo_token.clone().into());
    ui.set_undo_label(snapshot.undo_label.clone().into());
    ui.set_overlay_hidden(snapshot.overlay_hidden);
    ui.set_locked(snapshot.locked);
    ui.set_pending_count(snapshot.pending_count);
    ui.set_queue_count(snapshot.queue_count);
    ui.set_sung_count(snapshot.sung_count);
    ui.set_workflow_pending_count(snapshot.workflow.pending_count.min(i32::MAX as u64) as i32);
    ui.set_workflow_accepted_count(snapshot.workflow.accepted_count.min(i32::MAX as u64) as i32);
    ui.set_workflow_playing_count(snapshot.workflow.playing_count.min(i32::MAX as u64) as i32);
    ui.set_workflow_completed_count(snapshot.workflow.completed_count.min(i32::MAX as u64) as i32);
    ui.set_workflow_failed_count(snapshot.workflow.failed_count.min(i32::MAX as u64) as i32);
    ui.set_workflow_skipped_count(snapshot.workflow.skipped_count.min(i32::MAX as u64) as i32);
    ui.set_library_count(snapshot.library_count);
    let [wall, song, total, rest] = [
        snapshot.wall_ms,
        snapshot.song_ms,
        snapshot.total_ms,
        snapshot.break_ms,
    ]
    .map(|v| v.clamp(0, i64::from(i32::MAX)) as i32);
    ui.invoke_anchor_clock(wall, song, total, rest);
    ui.set_wall_text(snapshot.wall_text.clone().into());
    ui.set_song_text(snapshot.song_text.clone().into());
    ui.set_total_text(snapshot.total_text.clone().into());
    ui.set_break_text(snapshot.break_text.clone().into());
    ui.set_start_button_label(snapshot.start_button_label.clone().into());
    ui.set_f1_label(snapshot.f1_label.clone().into());
    ui.set_f2_label(snapshot.f2_label.clone().into());
    ui.set_f5_label(snapshot.f5_label.clone().into());
    ui.set_overlay_button_label(snapshot.overlay_button_label.clone().into());
    ui.set_danmaku_status_label(snapshot.danmaku_status_label.clone().into());
    ui.set_danmaku_status_detail(snapshot.danmaku_status_detail.clone().into());
    ui.set_danmaku_room_id(snapshot.danmaku_room_id.clone().into());
    ui.set_danmaku_accepted(snapshot.danmaku_accepted);
    ui.set_danmaku_pending(snapshot.danmaku_pending);
    ui.set_danmaku_last_message(snapshot.danmaku_last_message.clone().into());
    ui.set_danmaku_recent(snapshot.danmaku_recent.clone().into());
    ui.set_danmaku_event_count(snapshot.danmaku_events.len().min(i32::MAX as usize) as i32);
    let statistics = &snapshot.statistics;
    ui.set_stats_total_requests(statistics.total_requests.min(i32::MAX as u64) as i32);
    let week_label = if statistics.week_label.trim().is_empty() {
        "本周".to_string()
    } else {
        statistics.week_label.clone()
    };
    ui.set_stats_week_label(week_label.into());
    ui.set_stats_week_range(week_range_text(statistics).into());
    ui.set_stats_weekly_requests(statistics.weekly_requests.to_string().into());
    ui.set_stats_weekly_sung(statistics.weekly_sung.to_string().into());
    ui.set_stats_total_requests_text(statistics.total_requests.to_string().into());
    ui.set_stats_total_sung(statistics.total_sung.to_string().into());
    ui.set_stats_session_count(statistics.session_count.to_string().into());
    let mut review_completed = 0_u64;
    let mut review_open = 0_u64;
    let mut review_rejected = 0_u64;
    let mut review_failed = 0_u64;
    let mut review_skipped = 0_u64;
    for item in &snapshot.workflow.items {
        // 手动 queue_add 事件可能同时缺少来源和请求 ID。
        if item.is_manual() {
            continue;
        }
        match item.status_key.as_str() {
            "completed" => review_completed += 1,
            "failed" if item.reason.contains("拒绝") => review_rejected += 1,
            "failed" => review_failed += 1,
            "skipped" => review_skipped += 1,
            _ => review_open += 1,
        }
    }
    let terminal_total = review_completed + review_rejected + review_failed + review_skipped;
    let review_total = terminal_total + review_open;
    let completion_rate = review_completed
        .saturating_mul(100)
        .checked_div(terminal_total)
        .map(|rate| format!("{rate}%"))
        .unwrap_or_else(|| "—".to_string());
    ui.set_stats_review_total(review_total.to_string().into());
    ui.set_stats_review_completed(review_completed.to_string().into());
    ui.set_stats_review_open(review_open.to_string().into());
    ui.set_stats_review_completion(completion_rate.into());
    ui.set_stats_review_rejected(review_rejected.to_string().into());
    ui.set_stats_review_failed(review_failed.to_string().into());
    ui.set_stats_review_skipped(review_skipped.to_string().into());

    ui.set_danmaku_connected(snapshot.danmaku_connected);
    ui.set_accepting(snapshot.settings.accept_requests);
    ui.set_setting_review_enabled(snapshot.settings.review_enabled);
    ui.set_duration_ms(snapshot.duration_sec.unwrap_or_default() as f32 * 1000.);
    ui.set_song_duration_text(
        snapshot
            .duration_sec
            .map(|sec| format!("{:02}:{:02}", sec / 60, sec % 60))
            .unwrap_or_else(|| "未知".into())
            .into(),
    );
    update_progress(ui, snapshot.song_ms);
    ui.set_session_count(snapshot.sessions.len().min(i32::MAX as usize) as i32);

    if let Some(current) = &snapshot.current {
        ui.set_has_current(true);
        ui.set_current_id(current.id.clone().into());
        ui.set_current_song_id(current.song_id.clone().unwrap_or_default().into());
        ui.set_current_kind(current.kind_label.clone().into());
        ui.set_current_title(current.title.clone().into());
        ui.set_current_artist(current.artist.as_deref().unwrap_or_default().into());
        ui.set_current_meta(current.meta.clone().into());
        ui.set_current_credit(current.credit.clone().into());
        ui.set_current_cue(current.cue.clone().into());
        ui.set_current_blindbox(current.is_blindbox);
        ui.set_current_drawn(current.is_drawn);
        ui.global::<generated::SongNames>()
            .set_current_copyable(current.has_song_title);
    } else {
        ui.set_has_current(false);
        ui.set_current_id("".into());
        ui.set_current_song_id("".into());
        ui.set_current_kind("".into());
        ui.set_current_title("队列还是空的".into());
        ui.set_current_artist("".into());
        ui.set_current_meta("添加歌曲或等待观众点歌".into());
        ui.set_current_credit("".into());
        ui.set_current_cue("".into());
        ui.set_current_blindbox(false);
        ui.set_current_drawn(false);
        ui.global::<generated::SongNames>()
            .set_current_copyable(false);
    }

    if let Some(restore) = &snapshot.restore {
        ui.set_has_restore(true);
        ui.set_restore_summary(restore.summary.clone().into());
    } else {
        ui.set_has_restore(false);
        ui.set_restore_summary("".into());
    }

    let mut selected_id = ui.get_library_song_id().to_string();
    if !selected_id.is_empty() && !snapshot.library.iter().any(|song| song.id == selected_id) {
        clear_library_form(ui);
        selected_id.clear();
    }

    let ModelSignatures {
        queue,
        suspended,
        pending,
        workflow,
        sung,
        library,
        library_tags,
        danmaku,
        stats,
        sessions,
    } = model_signatures(snapshot, &selected_id);
    if ui.get_queue_signature() != queue {
        ui.set_queue_model(queue_rows(snapshot));
        ui.set_queue_signature(queue.into());
    }
    if ui.get_suspended_signature() != suspended {
        ui.set_suspended_model(suspended_rows(snapshot));
        ui.set_suspended_signature(suspended.into());
    }
    if ui.get_pending_signature() != pending {
        ui.set_pending_model(pending_rows(snapshot));
        ui.set_pending_signature(pending.into());
    }
    if ui.get_workflow_signature() != workflow {
        ui.set_all_workflow(workflow_rows(snapshot));
        ui.set_workflow_signature(workflow.into());
    }
    if ui.get_sung_signature() != sung {
        ui.set_sung_model(sung_rows(snapshot));
        ui.set_sung_signature(sung.into());
    }
    if ui.get_library_tags_signature() != library_tags {
        let tags = snapshot
            .library
            .iter()
            .flat_map(|s| s.tags.split(" / "))
            .collect::<std::collections::BTreeSet<_>>();
        ui.set_library_tag_options(ModelRc::new(VecModel::from(
            tags.into_iter()
                .map(slint::SharedString::from)
                .collect::<Vec<_>>(),
        )));
        let blindbox_tags = snapshot
            .library
            .iter()
            .filter(|song| song.allow_blindbox)
            .flat_map(|song| song.tags.split(" / "))
            .map(str::trim)
            .filter(|tag| !tag.is_empty() && *tag != "未分类")
            .collect::<std::collections::BTreeSet<_>>();
        ui.set_blindbox_tags(ModelRc::new(VecModel::from(
            blindbox_tags
                .into_iter()
                .map(slint::SharedString::from)
                .collect::<Vec<_>>(),
        )));
        ui.set_library_tags_signature(library_tags.into());
    }
    if ui.get_library_signature() != library {
        ui.set_all_library(library_rows(snapshot, &selected_id));
        ui.set_library_signature(library.into());
    }
    if ui.get_danmaku_signature() != danmaku {
        ui.set_all_danmaku_event(danmaku_event_rows(snapshot));
        ui.set_danmaku_signature(danmaku.into());
    }
    if ui.get_stats_signature() != stats {
        ui.set_stats_weekly_hottest_model(weekly_hottest_rows(snapshot));
        ui.set_stats_songs_model(song_stat_rows(snapshot));
        ui.set_stats_fans_model(fan_stat_rows(snapshot));
        ui.set_stats_signature(stats.into());
    }
    if ui.get_sessions_signature() != sessions {
        ui.set_session_model(session_rows(snapshot));
        ui.set_sessions_signature(sessions.into());
    }

    if !ui.get_rules_dirty() {
        ui.set_setting_auto_approve_enabled(snapshot.settings.auto_approve_enabled);
        ui.set_setting_auto_approve_level(snapshot.settings.auto_approve_level.clone().into());
        ui.set_setting_fan_club_only(snapshot.settings.auto_approve_fan_club_only);
        ui.set_setting_queue_max(snapshot.settings.queue_max.clone().into());
        ui.set_setting_per_user_max(snapshot.settings.per_user_queue_max.clone().into());
        ui.set_setting_duplicate_policy(snapshot.settings.duplicate_policy.clone().into());
        ui.set_setting_undo_levels(snapshot.settings.undo_levels.clone().into());
    }
    if !ui.get_live_dirty() {
        ui.set_setting_room_id(snapshot.settings.room_id.clone().into());
        ui.set_setting_auto_start(snapshot.settings.auto_start_on_live);
    }
    ui.set_active_key_f1(snapshot.settings.hotkey_start_next.clone().into());
    ui.set_active_key_f2(snapshot.settings.hotkey_break.clone().into());
    ui.set_active_key_f3(snapshot.settings.hotkey_draw.clone().into());
    ui.set_active_key_f4(snapshot.settings.hotkey_undo.clone().into());
    ui.set_active_key_f5(snapshot.settings.hotkey_resing_or_skip.clone().into());
    ui.set_active_key_f6(snapshot.settings.hotkey_approve.clone().into());
    ui.set_active_key_f7(snapshot.settings.hotkey_reject.clone().into());
    ui.set_active_key_f9(snapshot.settings.hotkey_toggle_hidden.clone().into());
    if !ui.get_keys_dirty() {
        ui.set_setting_hotkey_start_next(snapshot.settings.hotkey_start_next.clone().into());
        ui.set_setting_hotkey_break(snapshot.settings.hotkey_break.clone().into());
        ui.set_setting_hotkey_draw(snapshot.settings.hotkey_draw.clone().into());
        ui.set_setting_hotkey_undo(snapshot.settings.hotkey_undo.clone().into());
        ui.set_setting_hotkey_resing_or_skip(
            snapshot.settings.hotkey_resing_or_skip.clone().into(),
        );
        ui.set_setting_hotkey_approve(snapshot.settings.hotkey_approve.clone().into());
        ui.set_setting_hotkey_reject(snapshot.settings.hotkey_reject.clone().into());
        ui.set_setting_hotkey_toggle_hidden(snapshot.settings.hotkey_toggle_hidden.clone().into());
    }

    editor::sync(ui, snapshot);
    lyrics::sync(ui, snapshot);

    ui.set_hotkey_warning(hotkey_warning.into());
}

fn queue_rows(snapshot: &ConsoleSnapshot) -> ModelRc<QueueRow> {
    let rows = snapshot
        .queue
        .iter()
        .map(|item| QueueRow {
            id: item.id.clone().into(),
            index: item.index_label.clone().into(),
            title: item.title.clone().into(),
            artist: item.artist.clone().into(),
            meta: item.meta.clone().into(),
            detail: item.detail.clone().into(),
            position: item.position,
            can_up: item.can_move_up,
            can_down: item.can_move_down,
            current: item.is_current,
            status: item.status_label.clone().into(),
            status_key: item.status_key.clone().into(),
            duration: item.duration_text.clone().into(),
            editable: item.editable,
            blindbox: item.kind_key == "blindbox",
            drawn: item.kind_key == "blindbox" && item.editable,
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn suspended_rows(snapshot: &ConsoleSnapshot) -> ModelRc<QueueRow> {
    let rows = snapshot
        .suspended
        .iter()
        .map(|item| QueueRow {
            id: item.id.clone().into(),
            index: item.index_label.clone().into(),
            title: item.title.clone().into(),
            artist: item.artist.clone().into(),
            meta: item.meta.clone().into(),
            detail: item.detail.clone().into(),
            position: item.position,
            can_up: false,
            can_down: false,
            current: false,
            status: item.status_label.clone().into(),
            status_key: item.status_key.clone().into(),
            duration: item.duration_text.clone().into(),
            editable: item.editable,
            blindbox: item.kind_key == "blindbox",
            drawn: item.kind_key == "blindbox" && item.editable,
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn pending_rows(snapshot: &ConsoleSnapshot) -> ModelRc<PendingRow> {
    let rows = snapshot
        .pending
        .iter()
        .map(|item| PendingRow {
            request_id: item.request_id.clone().into(),
            is_song: item.kind_key == "song",
            kind: item.kind_label.clone().into(),
            title: item.title.clone().into(),
            nick: item.nick.clone().into(),
            badge: item.badge.clone().into(),
            meta: item.meta.clone().into(),
            flags: item.flags.clone().into(),
            first: item.is_first,
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn workflow_rows(snapshot: &ConsoleSnapshot) -> ModelRc<WorkflowRow> {
    let mut items = snapshot.workflow.items.clone();
    items.sort_by_key(|item| std::cmp::Reverse(item.updated_at.max(item.requested_at)));
    let current_id = snapshot
        .queue
        .iter()
        .find(|item| item.is_current)
        .map(|item| item.id.as_str());
    let rows = items
        .into_iter()
        .map(|item| {
            let title = if item.title.is_empty() {
                &item.value
            } else {
                &item.title
            };
            let unopened = item.kind_key == "blindbox" && title == &item.value;
            let manual = item.is_manual();
            WorkflowRow {
                item_id: item.item_id.clone().into(),
                has_title: !unopened && !title.is_empty(),
                title: if unopened {
                    format!("盲盒 · {title}").into()
                } else if title.is_empty() {
                    "未命名点歌".into()
                } else {
                    title.as_str().into()
                },
                nick: if !manual && item.nick.is_empty() {
                    "匿名观众".into()
                } else {
                    item.nick.into()
                },
                source: if manual {
                    "手动添加".into()
                } else if item.source.is_empty() {
                    "弹幕点歌".into()
                } else {
                    crate::model::source_label(&item.source).into()
                },
                status: item.status_label.into(),
                status_key: item.status_key.into(),
                reason: item.reason.into(),
                requested: format_event_time(item.requested_at).into(),
                updated: format_event_time(item.updated_at.max(item.requested_at)).into(),
                current: current_id == Some(item.item_id.as_str()),
            }
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn sung_rows(snapshot: &ConsoleSnapshot) -> ModelRc<SungRow> {
    if snapshot.sung.is_empty() {
        return ModelRc::default();
    }
    let by_id: std::collections::HashMap<_, _> = snapshot
        .library
        .iter()
        .map(|song| (song.id.as_str(), song))
        .collect();
    let rows = snapshot
        .sung
        .iter()
        .map(|item| {
            // A queue-only rename or a deleted recording can still be re-added by title.
            let recording = by_id.get(item.song_id.as_str()).filter(|song| {
                !item.song_id.is_empty()
                    && (song.title == item.title
                        || zhouzhou_domain::song_title::clip(&song.title) == item.title)
            });
            let artist = recording
                .map(|song| song.artist.as_str())
                .unwrap_or_default();
            SungRow {
                index: item.index_label.clone().into(),
                song_id: recording
                    .map(|song| song.id.as_str())
                    .unwrap_or_default()
                    .into(),
                title: item.title.clone().into(),
                meta: if artist.is_empty() {
                    item.meta.clone().into()
                } else {
                    format!("{artist}  ·  {}", item.meta).into()
                },
                duration: item.duration_text.clone().into(),
            }
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn library_rows(snapshot: &ConsoleSnapshot, selected_id: &str) -> ModelRc<LibraryRow> {
    let sung_by_title = snapshot
        .statistics
        .songs
        .iter()
        .map(|entry| (entry.title.trim(), entry.sung))
        .collect::<std::collections::HashMap<_, _>>();
    let rows = snapshot
        .library
        .iter()
        .map(|item| LibraryRow {
            id: item.id.clone().into(),
            title: item.title.clone().into(),
            tags: item.tags.clone().into(),
            duration: item.duration.clone().into(),
            aliases: item.aliases.clone().into(),
            artist: item.artist.clone().into(),
            sung: sung_by_title
                .get(item.title.trim())
                .copied()
                .unwrap_or_default()
                .to_string()
                .into(),
            credit: item.credit.clone().into(),
            cue: item.cue.clone().into(),
            selected: item.id == selected_id,
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn danmaku_final_action(
    snapshot: &ConsoleSnapshot,
    event: &crate::model::DanmakuEventData,
) -> String {
    let request_id = event.request_id.trim();
    let item_id = event.item_id.trim();
    if request_id.is_empty() && item_id.is_empty() {
        return event.final_action.clone();
    }
    let latest = snapshot
        .workflow
        .items
        .iter()
        .filter(|item| {
            (!request_id.is_empty() && item.request_id == request_id)
                || (!item_id.is_empty() && item.item_id == item_id)
        })
        .max_by_key(|item| item.updated_at.max(item.requested_at));
    match latest {
        Some(item) if !item.reason.trim().is_empty() => {
            format!("{} · {}", item.status_label, item.reason)
        }
        Some(item) => item.status_label.clone(),
        None => event.final_action.clone(),
    }
}

fn danmaku_event_rows(snapshot: &ConsoleSnapshot) -> ModelRc<DanmakuEventRow> {
    let rows = snapshot
        .danmaku_events
        .iter()
        .rev()
        .map(|event| DanmakuEventRow {
            label: event.label.clone().into(),
            text: event.text.clone().into(),
            decision: event.decision.clone().into(),
            time: format_event_time(event.at).into(),
            song_request: event.kind != "chat",
            raw: event.raw_text.clone().into(),
            recognition: event.recognition.clone().into(),
            rule_hit: event.rule_hit.clone().into(),
            final_action: danmaku_final_action(snapshot, event).into(),
            meta: [
                (!event.nick.trim().is_empty()).then(|| event.nick.clone()),
                (!event.source.trim().is_empty()).then(|| event.source.clone()),
                (!event.request_id.trim().is_empty()).then(|| format!("请求 {}", event.request_id)),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
            .into(),
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn rank_label(index: usize) -> String {
    format!("#{:02}", index + 1)
}

fn weekly_hottest_rows(snapshot: &ConsoleSnapshot) -> ModelRc<StatRow> {
    let entries = &snapshot.statistics.weekly_hottest;
    let peak = entries
        .iter()
        .map(|entry| entry.weekly_requests)
        .max()
        .unwrap_or_default()
        .max(1);
    let rows = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| StatRow {
            index: rank_label(index).into(),
            title: entry.title.clone().into(),
            value: format!("本周被点 {} 次", entry.weekly_requests).into(),
            meta: format!("本周已唱 {} 次", entry.weekly_sung).into(),
            ratio: entry.weekly_requests as f32 / peak as f32,
            accent: index == 0,
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn song_stat_rows(snapshot: &ConsoleSnapshot) -> ModelRc<StatRow> {
    let entries = &snapshot.statistics.songs;
    let peak = entries
        .iter()
        .map(|entry| entry.requests)
        .max()
        .unwrap_or_default()
        .max(1);
    let rows = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| StatRow {
            index: rank_label(index).into(),
            title: entry.title.clone().into(),
            value: format!("总被点 {} 次 · 已唱 {} 次", entry.requests, entry.sung).into(),
            ratio: entry.requests as f32 / peak as f32,
            meta: format!("本周 {} 次", entry.weekly_requests).into(),
            accent: index == 0,
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn fan_stat_rows(snapshot: &ConsoleSnapshot) -> ModelRc<FanStatRow> {
    let rows = snapshot
        .statistics
        .fans
        .iter()
        .enumerate()
        .map(|(index, entry)| FanStatRow {
            index: rank_label(index).into(),
            nick: entry.nick.clone().into(),
            value: format!("总点歌 {} 次 · 已唱 {} 次", entry.requests, entry.sung).into(),
            meta: format!("本周 {} 次", entry.weekly_requests).into(),
            accent: index == 0,
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn format_session_time(ms: i64) -> String {
    if ms <= 0 {
        return "时间未知".to_string();
    }
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|value| value.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "时间未知".to_string())
}

fn session_rows(snapshot: &ConsoleSnapshot) -> ModelRc<SessionRow> {
    let rows = snapshot
        .sessions
        .iter()
        .map(|session| {
            let ended = session.ended_at.is_some() || session.status == "ended";
            let status = if session.current {
                if ended {
                    "当前场次 · 已结束"
                } else {
                    "当前场次"
                }
            } else if session.status == "ended" {
                "已结束"
            } else {
                "已归档"
            };
            let mut detail = vec![
                format!("场次 {}", session.session_id),
                format!("{} 条记录", session.event_count),
            ];
            if let Some(origin) = session
                .restored_from
                .as_deref()
                .filter(|origin| !origin.trim().is_empty())
            {
                detail.push(format!("恢复自 {origin}"));
            }
            SessionRow {
                id: session.session_id.clone().into(),
                created: format_session_time(session.created_at).into(),
                status: status.into(),
                summary: format!(
                    "已唱 {} 首 · 直播 {} · 纯唱 {}",
                    session.sung_count,
                    crate::model::format_duration(session.wall_ms),
                    crate::model::format_duration(session.total_ms)
                )
                .into(),
                detail: detail.join(" · ").into(),
                current: session.current,
                ended,
                can_restore: session.can_restore,
                can_delete: session.can_delete,
            }
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn week_range_text(statistics: &crate::model::StatisticsSnapshot) -> String {
    if statistics.week_start_ms <= 0 || statistics.week_end_ms <= 0 {
        return String::new();
    }
    let label = statistics.week_label.trim();
    if !label.is_empty() && label != "本周" {
        return String::new();
    }
    format!(
        "{} ~ {}",
        format_calendar_date(statistics.week_start_ms),
        format_calendar_date(statistics.week_end_ms)
    )
}

fn format_calendar_date(ms: i64) -> String {
    let local_ms = ms.saturating_add(8 * 60 * 60 * 1000);
    let days = local_ms.div_euclid(86_400_000);
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

fn format_event_time(at: i64) -> String {
    if at <= 0 {
        return String::new();
    }
    Local
        .timestamp_millis_opt(at)
        .single()
        .map(|v| v.format("%H:%M:%S").to_string())
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ModelSignatures {
    queue: String,
    suspended: String,
    pending: String,
    workflow: String,
    sung: String,
    library: String,
    library_tags: String,
    danmaku: String,
    stats: String,
    sessions: String,
}

fn model_signatures(snapshot: &ConsoleSnapshot, selected_id: &str) -> ModelSignatures {
    ModelSignatures {
        queue: queue_signature(snapshot),
        suspended: suspended_signature(snapshot),
        pending: pending_signature(snapshot),
        workflow: workflow_signature(snapshot),
        sung: sung_signature(snapshot),
        library: library_signature(snapshot, selected_id),
        library_tags: library_tags_signature(snapshot),
        danmaku: danmaku_signature(snapshot),
        stats: stats_signature(snapshot),
        sessions: sessions_signature(snapshot),
    }
}

fn content_signature(prefix: &str, write: impl FnOnce(&mut DefaultHasher)) -> String {
    let mut hasher = DefaultHasher::new();
    prefix.hash(&mut hasher);
    write(&mut hasher);
    format!("{prefix}:{:016x}", hasher.finish())
}

fn revision_signature(prefix: &str, revision: u64) -> String {
    format!("{prefix}:r{revision}")
}

fn queue_signature(snapshot: &ConsoleSnapshot) -> String {
    content_signature("q", |hasher| {
        snapshot.queue.len().hash(hasher);
        for item in &snapshot.queue {
            item.hash(hasher);
        }
    })
}

fn suspended_signature(snapshot: &ConsoleSnapshot) -> String {
    content_signature("h", |hasher| {
        snapshot.suspended.len().hash(hasher);
        for item in &snapshot.suspended {
            item.hash(hasher);
        }
    })
}

fn pending_signature(snapshot: &ConsoleSnapshot) -> String {
    content_signature("p", |hasher| {
        snapshot.pending.len().hash(hasher);
        for item in &snapshot.pending {
            item.hash(hasher);
        }
    })
}

fn workflow_signature(snapshot: &ConsoleSnapshot) -> String {
    let current_id = snapshot
        .queue
        .iter()
        .find(|item| item.is_current)
        .map(|item| item.id.as_str())
        .unwrap_or("");
    content_signature("w", |hasher| {
        snapshot.workflow.total_count.hash(hasher);
        snapshot.workflow.pending_count.hash(hasher);
        snapshot.workflow.accepted_count.hash(hasher);
        snapshot.workflow.playing_count.hash(hasher);
        snapshot.workflow.completed_count.hash(hasher);
        snapshot.workflow.failed_count.hash(hasher);
        snapshot.workflow.skipped_count.hash(hasher);
        snapshot.workflow.items.len().hash(hasher);
        for item in &snapshot.workflow.items {
            item.hash(hasher);
        }
        current_id.hash(hasher);
    })
}

fn sung_signature(snapshot: &ConsoleSnapshot) -> String {
    content_signature("s", |hasher| {
        if snapshot.sung.iter().any(|item| !item.song_id.is_empty()) {
            snapshot.library_revision.hash(hasher);
        }
        snapshot.sung.len().hash(hasher);
        for item in &snapshot.sung {
            item.hash(hasher);
        }
    })
}

fn library_sung_hash(snapshot: &ConsoleSnapshot) -> u64 {
    let mut hasher = DefaultHasher::new();
    snapshot.statistics.songs.len().hash(&mut hasher);
    for entry in &snapshot.statistics.songs {
        entry.title.trim().hash(&mut hasher);
        entry.sung.hash(&mut hasher);
    }
    hasher.finish()
}

fn library_signature(snapshot: &ConsoleSnapshot, selected_id: &str) -> String {
    let mut selected = DefaultHasher::new();
    selected_id.hash(&mut selected);
    let selected_hash = selected.finish();
    let sung_hash = library_sung_hash(snapshot);
    if snapshot.library_revision != 0 {
        return format!(
            "l:r{}:{selected_hash:016x}:{sung_hash:016x}",
            snapshot.library_revision
        );
    }
    content_signature("l", |hasher| {
        snapshot.library.len().hash(hasher);
        for item in snapshot.library.iter() {
            item.hash(hasher);
        }
        selected_hash.hash(hasher);
        sung_hash.hash(hasher);
    })
}

fn library_tags_signature(snapshot: &ConsoleSnapshot) -> String {
    if snapshot.library_revision != 0 {
        return revision_signature("lt", snapshot.library_revision);
    }
    content_signature("lt", |hasher| {
        snapshot.library.len().hash(hasher);
        for item in snapshot.library.iter() {
            item.tags.hash(hasher);
            item.allow_blindbox.hash(hasher);
        }
    })
}

fn danmaku_signature(snapshot: &ConsoleSnapshot) -> String {
    content_signature("d", |hasher| {
        snapshot.danmaku_events.len().hash(hasher);
        for event in &snapshot.danmaku_events {
            event.hash(hasher);
        }
        snapshot.workflow.items.len().hash(hasher);
        for item in &snapshot.workflow.items {
            item.hash(hasher);
        }
    })
}

fn stats_signature(snapshot: &ConsoleSnapshot) -> String {
    let statistics = &snapshot.statistics;
    content_signature("st", |hasher| {
        statistics.week_start_ms.hash(hasher);
        statistics.week_end_ms.hash(hasher);
        statistics.week_label.hash(hasher);
        statistics.session_count.hash(hasher);
        statistics.total_requests.hash(hasher);
        statistics.total_sung.hash(hasher);
        statistics.weekly_requests.hash(hasher);
        statistics.weekly_sung.hash(hasher);
        statistics.weekly_hottest.len().hash(hasher);
        for entry in &statistics.weekly_hottest {
            entry.hash(hasher);
        }
        statistics.songs.len().hash(hasher);
        for entry in &statistics.songs {
            entry.hash(hasher);
        }
        statistics.fans.len().hash(hasher);
        for entry in &statistics.fans {
            entry.hash(hasher);
        }
    })
}

fn sessions_signature(snapshot: &ConsoleSnapshot) -> String {
    content_signature("ss", |hasher| {
        snapshot.sessions.len().hash(hasher);
        for session in &snapshot.sessions {
            session.hash(hasher);
        }
    })
}

fn fill_library_form(weak: &Weak<ConsoleWindow>, bridge: &dyn ConsoleBridge, song_id: &str) {
    let Some(ui) = weak.upgrade() else {
        return;
    };
    match bridge.snapshot(unix_time_ms()) {
        Ok(snapshot) => {
            let Some(song) = snapshot.library.iter().find(|song| song.id == song_id) else {
                set_notice(&ui, "曲目已不存在，列表将刷新", true);
                apply_snapshot(&ui, &snapshot, &bridge.hotkey_warning().unwrap_or_default());
                return;
            };
            ui.set_library_song_id(song.id.clone().into());
            ui.set_library_title(song.title.clone().into());
            ui.set_original_library_title(song.title.clone().into());
            ui.set_library_duration(song.duration.clone().into());
            ui.set_library_aliases(song.aliases.clone().into());
            ui.set_library_blindbox(song.allow_blindbox);
            ui.set_library_tags(song.tags.clone().into());
            ui.set_library_artist(song.artist.clone().into());
            ui.set_library_lyricist(song.lyricist.clone().into());
            ui.set_library_composer(song.composer.clone().into());
            ui.set_library_cue(song.raw_cue.clone().into());
            set_notice(&ui, "已载入曲目，可直接编辑", false);
            ui.set_all_library(library_rows(&snapshot, song_id));
            ui.set_library_signature(library_signature(&snapshot, song_id).into());
        }
        Err(error) => set_notice(&ui, &error.diagnostic_text(), true),
    }
}

fn clear_library_form(ui: &ConsoleWindow) {
    ui.set_library_song_id("".into());
    ui.set_library_duration("".into());
    ui.set_library_aliases("".into());
    ui.set_library_blindbox(true);
    ui.set_library_title("".into());
    ui.set_original_library_title("".into());
    ui.set_library_tags("".into());
    ui.set_library_artist("".into());
    ui.set_library_lyricist("".into());
    ui.set_library_composer("".into());
    ui.set_library_cue("".into());
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use slint::Model;
    use zhouzhou_domain::SongLibrary;

    use crate::model::{build_snapshot, parse_sessions, parse_statistics};

    use super::*;

    #[test]
    fn model_rows_preserve_order_flags_and_selection() {
        let view = json!({
            "state": {
                "queue": [
                    {"itemId": "q1", "kind": "song", "value": "第一首", "title": "第一首"},
                    {"itemId": "q2", "kind": "song", "value": "第二首", "title": "第二首"}
                ],
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let snapshot = build_snapshot(&view, &SongLibrary::default());
        let rows = queue_rows(&snapshot);
        assert_eq!(rows.row_count(), 2);
        let first = rows.row_data(0).unwrap();
        assert!(!first.current);
        assert_eq!(first.status, "已入队");
        assert_eq!(first.status_key, "queued");
        assert_eq!(first.duration, "未知");
        assert!(first.can_down);
        assert!(!first.can_up);
        let second = rows.row_data(1).unwrap();
        assert!(!second.current);
        assert!(second.can_up);
        assert!(!second.can_down);
    }

    #[test]
    fn replay_keeps_the_recording_when_a_legacy_title_was_shortened() {
        let short = "晚".repeat(20);
        let original = format!("{short}风");
        let library: SongLibrary = serde_json::from_value(json!({
            "songs": [
                {"id":"old", "title":original, "artist":"原唱"},
                {"id":"other", "title":short, "artist":"翻唱"}
            ]
        }))
        .unwrap();
        let view = json!({"state":{"sung":[
            {"songId":"old", "title":original},
            {"songId":"old", "title":short},
            {"songId":"old", "title":"手动改名"},
            {"title":short}
        ]}});
        let snapshot = build_snapshot(&view, &library);
        let rows = sung_rows(&snapshot);
        assert!(rows.row_data(0).unwrap().song_id.is_empty());
        assert!(rows.row_data(1).unwrap().song_id.is_empty());
        let clipped = rows.row_data(2).unwrap();
        assert_eq!(clipped.song_id, "old");
        assert!(clipped.meta.contains("原唱"));
        assert_eq!(clipped.title.as_str(), short);
        assert_eq!(rows.row_data(3).unwrap().title.as_str(), original);
    }

    #[test]
    fn queue_and_workflow_rows_follow_real_playback_state() {
        let mut view = json!({
            "state": {
                "status": "idle",
                "queue": [
                    {"itemId": "q1", "kind": "song", "value": "第一首", "title": "第一首", "durationSec": 269},
                    {"itemId": "q2", "kind": "song", "value": "第二首", "title": "第二首"}
                ],
                "current": {"itemId": "q1", "kind": "song", "value": "第一首", "title": "第一首", "durationSec": 269},
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "workflow": {
                "items": [
                    {"itemId": "q1", "title": "第一首", "status": "accepted"},
                    {"itemId": "q2", "title": "第二首", "status": "accepted"}
                ]
            },
            "last": null,
            "serverTime": 1
        });
        let idle = build_snapshot(&view, &SongLibrary::default());
        let idle_rows = queue_rows(&idle);
        let idle_first = idle_rows.row_data(0).unwrap();
        assert!(!idle_first.current);
        assert_eq!(idle_first.status, "已入队");
        assert_eq!(idle_first.duration, "04:29");
        let idle_workflow = workflow_rows(&idle);
        assert!(!idle_workflow.row_data(0).unwrap().current);
        assert_eq!(idle_workflow.row_data(0).unwrap().status, "已入队");
        let idle_signatures = model_signatures(&idle, "");

        view["state"]["status"] = json!("singing");
        let singing = build_snapshot(&view, &SongLibrary::default());
        let singing_rows = queue_rows(&singing);
        let singing_first = singing_rows.row_data(0).unwrap();
        assert!(singing_first.current);
        assert_eq!(singing_first.status, "播放中");
        assert_eq!(singing_first.status_key, "playing");
        assert!(!singing_rows.row_data(1).unwrap().current);
        assert_eq!(singing_rows.row_data(1).unwrap().status, "已入队");
        let singing_workflow = workflow_rows(&singing);
        assert!(singing_workflow.row_data(0).unwrap().current);
        assert_eq!(singing_workflow.row_data(0).unwrap().status, "播放中");
        assert_eq!(singing_workflow.row_data(0).unwrap().status_key, "playing");
        assert!(!singing_workflow.row_data(1).unwrap().current);
        assert_eq!(singing.workflow.playing_count, 1);
        let singing_signatures = model_signatures(&singing, "");
        assert_ne!(idle_signatures.queue, singing_signatures.queue);
        assert_ne!(idle_signatures.workflow, singing_signatures.workflow);

        view["state"]["status"] = json!("break");
        view["state"]["break"] = json!({"resumeTo": "singing"});
        let paused = build_snapshot(&view, &SongLibrary::default());
        let paused_rows = queue_rows(&paused);
        let paused_first = paused_rows.row_data(0).unwrap();
        assert!(paused_first.current);
        assert_eq!(paused_first.status, "已暂停");
        assert_eq!(paused_first.status_key, "paused");
        let paused_workflow = workflow_rows(&paused);
        let paused_item = paused_workflow.row_data(0).unwrap();
        assert!(paused_item.current);
        assert_eq!(paused_item.status, "已暂停");
        assert_eq!(paused_item.status_key, "accepted");
        assert_eq!(paused.workflow.playing_count, 0);
        assert_eq!(paused.workflow.accepted_count, 2);
        assert_ne!(
            singing_signatures.queue,
            model_signatures(&paused, "").queue
        );
        assert_ne!(
            singing_signatures.workflow,
            model_signatures(&paused, "").workflow
        );
    }

    #[test]
    fn timer_ticks_do_not_rebuild_models_but_content_changes_do() {
        let mut view = json!({
            "state": {
                "startedAt": 1_000,
                "status": "singing",
                "queue": [{
                    "itemId": "q1",
                    "kind": "song",
                    "value": "晴天",
                    "title": "晴天"
                }],
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {
                "wallMs": 1_000,
                "songMs": 700,
                "totalMs": 700,
                "breakMs": 0
            },
            "last": null,
            "serverTime": 2_000
        });
        let first = build_snapshot(&view, &SongLibrary::default());
        view["timers"]["wallMs"] = json!(2_000);
        view["timers"]["songMs"] = json!(1_700);
        view["serverTime"] = json!(3_000);
        let ticked = build_snapshot(&view, &SongLibrary::default());
        let first_signatures = model_signatures(&first, "");
        let ticked_signatures = model_signatures(&ticked, "");
        assert_eq!(first_signatures, ticked_signatures);

        view["state"]["queue"][0]["title"] = json!("青花瓷");
        let changed = build_snapshot(&view, &SongLibrary::default());
        let changed_signatures = model_signatures(&changed, "");
        assert_ne!(ticked_signatures.queue, changed_signatures.queue);
        assert_eq!(ticked_signatures.pending, changed_signatures.pending);
        assert_eq!(ticked_signatures.workflow, changed_signatures.workflow);
        assert_eq!(ticked_signatures.sung, changed_signatures.sung);
        assert_eq!(ticked_signatures.library, changed_signatures.library);
        assert_eq!(ticked_signatures.danmaku, changed_signatures.danmaku);
        assert_eq!(ticked_signatures.stats, changed_signatures.stats);
        assert_eq!(ticked_signatures.sessions, changed_signatures.sessions);

        view["state"]["suspended"] = json!([{
            "itemId": "q9",
            "kind": "song",
            "value": "稻香",
            "title": "稻香"
        }]);
        let held = build_snapshot(&view, &SongLibrary::default());
        let held_signatures = model_signatures(&held, "");
        assert_ne!(changed_signatures.suspended, held_signatures.suspended);
        assert_eq!(changed_signatures.queue, held_signatures.queue);
        let rows = suspended_rows(&held);
        assert_eq!(rows.row_count(), 1);
        assert_eq!(rows.row_data(0).unwrap().title, "稻香");
        assert!(!rows.row_data(0).unwrap().current);
        assert_eq!(rows.row_data(0).unwrap().status, "已挂起");
        assert_eq!(rows.row_data(0).unwrap().status_key, "suspended");
        assert_eq!(rows.row_data(0).unwrap().duration, "未知");
        assert!(!rows.row_data(0).unwrap().can_up);
        assert!(!rows.row_data(0).unwrap().can_down);
    }

    #[test]
    fn statistics_rows_render_rank_counts_and_empty_state() {
        let view = json!({
            "state": {"queue": [], "pending": [], "sung": [], "settings": {}},
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let mut snapshot = build_snapshot(&view, &SongLibrary::default());
        assert_eq!(weekly_hottest_rows(&snapshot).row_count(), 0);
        assert_eq!(song_stat_rows(&snapshot).row_count(), 0);
        assert_eq!(fan_stat_rows(&snapshot).row_count(), 0);
        let empty_signature = stats_signature(&snapshot);

        snapshot.statistics = parse_statistics(&json!({
            "generatedAt": 1_800_000_000_000i64,
            "weekStartMs": 1_798_848_000_000i64,
            "weekEndMs": 1_799_452_800_000i64,
            "weekLabel": "2026-12-29 ~ 2027-01-04",
            "sessionCount": 2,
            "totalRequests": 9,
            "totalSung": 6,
            "weeklyRequests": 5,
            "weeklySung": 4,
            "weeklyHottest": [
                {"title": "晴天", "requests": 3, "sung": 2, "weeklyRequests": 3, "weeklySung": 2},
                {"title": "青花瓷", "requests": 2, "sung": 2, "weeklyRequests": 2, "weeklySung": 2}
            ],
            "songs": [
                {"title": "晴天", "requests": 6, "sung": 4, "weeklyRequests": 3, "weeklySung": 2}
            ],
            "fans": [
                {"nick": "小舟", "requests": 5, "sung": 3, "weeklyRequests": 4, "weeklySung": 2}
            ]
        }));

        let hottest = weekly_hottest_rows(&snapshot);
        assert_eq!(hottest.row_count(), 2);
        let first = hottest.row_data(0).unwrap();
        assert_eq!(first.index, "#01");
        assert_eq!(first.title, "晴天");
        assert_eq!(first.value, "本周被点 3 次");
        assert_eq!(first.meta, "本周已唱 2 次");
        assert!(first.accent);
        assert!(!hottest.row_data(1).unwrap().accent);

        let songs = song_stat_rows(&snapshot);
        assert_eq!(songs.row_count(), 1);
        let song = songs.row_data(0).unwrap();
        assert_eq!(song.index, "#01");
        assert_eq!(song.title, "晴天");
        assert_eq!(song.value, "总被点 6 次 · 已唱 4 次");
        assert_eq!(song.meta, "本周 3 次");

        let fans = fan_stat_rows(&snapshot);
        assert_eq!(fans.row_count(), 1);
        let fan = fans.row_data(0).unwrap();
        assert_eq!(fan.index, "#01");
        assert_eq!(fan.nick, "小舟");
        assert_eq!(fan.value, "总点歌 5 次 · 已唱 3 次");
        assert_eq!(fan.meta, "本周 4 次");

        assert_ne!(empty_signature, stats_signature(&snapshot));
        assert_eq!(week_range_text(&snapshot.statistics), "");

        let filled_signature = stats_signature(&snapshot);
        snapshot.statistics.generated_at += 5_000;
        assert_eq!(filled_signature, stats_signature(&snapshot));

        snapshot.statistics.fans[0].weekly_requests += 1;
        assert_ne!(filled_signature, stats_signature(&snapshot));
    }

    #[test]
    fn session_rows_render_status_summary_and_action_permissions() {
        let view = json!({
            "state": {"queue": [], "pending": [], "sung": [], "settings": {}},
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let mut snapshot = build_snapshot(&view, &SongLibrary::default());
        snapshot.sessions = parse_sessions(&json!([
            {
                "sessionId": "current",
                "createdAt": 1_800_000_000_000i64,
                "status": "active",
                "current": true,
                "canRestore": false,
                "canDelete": false,
                "eventCount": 2,
                "summary": {"sung": 0, "totalMs": 0, "wallMs": 0}
            },
            {
                "sessionId": "old",
                "createdAt": 1_799_900_000_000i64,
                "status": "archived",
                "restoredFrom": "older",
                "current": false,
                "canRestore": true,
                "canDelete": true,
                "eventCount": 7,
                "summary": {"sung": 3, "totalMs": 125000, "wallMs": 3661000}
            }
        ]));
        let rows = session_rows(&snapshot);
        assert_eq!(rows.row_count(), 2);
        let current = rows.row_data(0).unwrap();
        assert!(current.current);
        assert_eq!(current.status, "当前场次");
        assert!(!current.can_restore && !current.can_delete);
        let old = rows.row_data(1).unwrap();
        assert_eq!(old.status, "已归档");
        assert!(old.summary.contains("已唱 3 首"));
        assert!(old.detail.contains("恢复自 older"));
        assert!(old.can_restore && old.can_delete);
    }

    #[test]
    fn content_signatures_ignore_revision_and_isolate_domains() {
        let view = json!({
            "revision": 7,
            "libraryRevision": 3,
            "state": {
                "queue": [{"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"}],
                "pending": [],
                "sung": [],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let snapshot = build_snapshot(&view, &SongLibrary::default());
        let base = model_signatures(&snapshot, "");
        assert!(base.queue.starts_with("q:"));
        assert_eq!(base.library_tags, "lt:r3");

        let mut same_revision_view = view.clone();
        same_revision_view["state"]["queue"][0]["title"] = json!("另一首");
        let same_revision = model_signatures(
            &build_snapshot(&same_revision_view, &SongLibrary::default()),
            "",
        );
        assert_ne!(base.queue, same_revision.queue);
        assert_eq!(base.pending, same_revision.pending);
        assert_eq!(base.workflow, same_revision.workflow);
        assert_eq!(base.sung, same_revision.sung);
        assert_eq!(base.danmaku, same_revision.danmaku);
        assert_eq!(base.stats, same_revision.stats);
        assert_eq!(base.sessions, same_revision.sessions);
        assert_eq!(base.library, same_revision.library);
        assert_eq!(base.library_tags, same_revision.library_tags);

        let mut next_revision_view = view.clone();
        next_revision_view["revision"] = json!(8);
        let next_revision = model_signatures(
            &build_snapshot(&next_revision_view, &SongLibrary::default()),
            "",
        );
        assert_eq!(base, next_revision);

        let mut next_library_view = view.clone();
        next_library_view["libraryRevision"] = json!(4);
        let next_library = model_signatures(
            &build_snapshot(&next_library_view, &SongLibrary::default()),
            "",
        );
        assert_ne!(base.library, next_library.library);
        assert_ne!(base.library_tags, next_library.library_tags);
        assert_eq!(base.queue, next_library.queue);
        assert_eq!(base.pending, next_library.pending);
        assert_eq!(base.workflow, next_library.workflow);
        assert_eq!(base.sung, next_library.sung);
        assert_eq!(base.danmaku, next_library.danmaku);
        assert_eq!(base.stats, next_library.stats);
        assert_eq!(base.sessions, next_library.sessions);

        let selected = model_signatures(&snapshot, "song-1");
        assert_ne!(base.library, selected.library);
        assert_eq!(base.library_tags, selected.library_tags);
    }

    #[test]
    fn content_fallback_isolates_each_model_domain() {
        let view = json!({
            "state": {
                "queue": [{"itemId": "q1", "kind": "song", "value": "晴天", "title": "晴天"}],
                "pending": [{"requestId": "r1", "kind": "song", "value": "夜曲", "nick": "小舟"}],
                "sung": [{"itemId": "q0", "title": "稻香", "ms": 1_000}],
                "settings": {}
            },
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "workflow": {
                "items": [{
                    "itemId": "q1",
                    "requestId": "r1",
                    "title": "晴天",
                    "status": "accepted"
                }]
            },
            "danmaku": {
                "recentEvents": [{
                    "at": 1,
                    "kind": "song",
                    "text": "点歌",
                    "requestId": "r1"
                }]
            },
            "last": null,
            "serverTime": 1
        });
        let mut base = build_snapshot(&view, &SongLibrary::default());
        base.statistics = parse_statistics(&json!({
            "fans": [{"nick": "小舟", "requests": 1, "sung": 0, "weeklyRequests": 1, "weeklySung": 0}]
        }));
        base.sessions = parse_sessions(&json!([{
            "sessionId": "current",
            "createdAt": 1,
            "status": "active",
            "current": true,
            "eventCount": 1,
            "summary": {"sung": 0, "totalMs": 0, "wallMs": 0}
        }]));
        let signatures = model_signatures(&base, "");

        let mut queue_changed = base.clone();
        queue_changed.queue[0].editable = !queue_changed.queue[0].editable;
        let queue_signatures = model_signatures(&queue_changed, "");
        assert_ne!(signatures.queue, queue_signatures.queue);
        assert_eq!(signatures.pending, queue_signatures.pending);
        assert_eq!(signatures.workflow, queue_signatures.workflow);
        assert_eq!(signatures.library, queue_signatures.library);

        let mut pending_changed = base.clone();
        pending_changed.pending[0].title = "夜曲（现场）".into();
        let pending_signatures = model_signatures(&pending_changed, "");
        assert_ne!(signatures.pending, pending_signatures.pending);
        assert_eq!(signatures.queue, pending_signatures.queue);

        let mut sung_changed = base.clone();
        sung_changed.sung[0].title = "稻香（现场）".into();
        let sung_signatures = model_signatures(&sung_changed, "");
        assert_ne!(signatures.sung, sung_signatures.sung);
        assert_eq!(signatures.queue, sung_signatures.queue);

        let mut workflow_changed = base.clone();
        workflow_changed.workflow.items[0].status_key = "completed".into();
        let workflow_signatures = model_signatures(&workflow_changed, "");
        assert_ne!(signatures.workflow, workflow_signatures.workflow);
        assert_ne!(signatures.danmaku, workflow_signatures.danmaku);
        assert_eq!(signatures.queue, workflow_signatures.queue);

        let mut danmaku_changed = base.clone();
        danmaku_changed.danmaku_events[0].text = "点歌：晴天".into();
        let danmaku_signatures = model_signatures(&danmaku_changed, "");
        assert_ne!(signatures.danmaku, danmaku_signatures.danmaku);
        assert_eq!(signatures.workflow, danmaku_signatures.workflow);

        let mut stats_changed = base.clone();
        stats_changed.statistics.fans[0].weekly_requests += 1;
        let stats_signatures = model_signatures(&stats_changed, "");
        assert_ne!(signatures.stats, stats_signatures.stats);
        assert_eq!(signatures.library, stats_signatures.library);

        let mut songs_changed = base.clone();
        songs_changed.statistics = parse_statistics(&json!({
            "songs": [{"title": "晴天", "requests": 1, "sung": 1, "weeklyRequests": 1, "weeklySung": 1}]
        }));
        let songs_signatures = model_signatures(&songs_changed, "");
        assert_ne!(signatures.stats, songs_signatures.stats);
        assert_ne!(signatures.library, songs_signatures.library);

        let mut sessions_changed = base.clone();
        sessions_changed.sessions[0].event_count += 1;
        let sessions_signatures = model_signatures(&sessions_changed, "");
        assert_ne!(signatures.sessions, sessions_signatures.sessions);
        assert_eq!(signatures.stats, sessions_signatures.stats);

        let library: SongLibrary = serde_json::from_value(json!({
            "songs": [{
                "id": "song-1",
                "title": "晴天",
                "tags": ["流行"],
                "artist": "周杰伦"
            }]
        }))
        .unwrap();
        let plain = build_snapshot(&view, &SongLibrary::default());
        let with_library = build_snapshot(&view, &library);
        let plain_signatures = model_signatures(&plain, "");
        let library_signatures = model_signatures(&with_library, "");
        assert_ne!(plain_signatures.library, library_signatures.library);
        assert_ne!(
            plain_signatures.library_tags,
            library_signatures.library_tags
        );
        assert_eq!(plain_signatures.queue, library_signatures.queue);
        assert_eq!(plain_signatures.pending, library_signatures.pending);
        assert_eq!(plain_signatures.workflow, library_signatures.workflow);
        assert_eq!(plain_signatures.sung, library_signatures.sung);
        assert_eq!(plain_signatures.danmaku, library_signatures.danmaku);
        assert_eq!(plain_signatures.stats, library_signatures.stats);
        assert_eq!(plain_signatures.sessions, library_signatures.sessions);

        let selected = model_signatures(&with_library, "song-1");
        assert_ne!(library_signatures.library, selected.library);
        assert_eq!(library_signatures.library_tags, selected.library_tags);
    }

    #[test]
    fn initial_signatures_rebuild_every_domain() {
        let view = json!({
            "state": {"queue": [], "pending": [], "sung": [], "settings": {}},
            "timers": {"wallMs": 0, "songMs": 0, "totalMs": 0, "breakMs": 0},
            "last": null,
            "serverTime": 1
        });
        let snapshot = build_snapshot(&view, &SongLibrary::default());
        let signatures = model_signatures(&snapshot, "");
        let initial = ModelSignatures::default();
        assert_ne!(signatures.queue, initial.queue);
        assert_ne!(signatures.pending, initial.pending);
        assert_ne!(signatures.workflow, initial.workflow);
        assert_ne!(signatures.sung, initial.sung);
        assert_ne!(signatures.library, initial.library);
        assert_ne!(signatures.library_tags, initial.library_tags);
        assert_ne!(signatures.danmaku, initial.danmaku);
        assert_ne!(signatures.stats, initial.stats);
        assert_ne!(signatures.sessions, initial.sessions);
    }
}
