use super::{set_notice, ConsoleWindow};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
use zhouzhou_platform_windows::{
    activate_window, find_window, is_always_on_top, set_always_on_top, tray::TrayCommand,
    TrayConfig, TrayEvent, TrayIcon, WindowHandle, WindowTarget,
};

fn handle(ui: &ConsoleWindow) -> Option<WindowHandle> {
    find_window(
        &WindowTarget::by_process(std::process::id())
            .title(ui.get_window_title().as_str())
            .include_hidden(),
    )
    .ok()
    .flatten()
}

fn show(ui: &ConsoleWindow) {
    if !ui.window().is_visible() {
        let _ = ui.show();
    }
    ui.window().set_minimized(false);
    if let Some(window) = handle(ui) {
        let _ = activate_window(window);
        if ui.get_tray_pinned() {
            let _ = set_always_on_top(window, true);
        }
    }
}

fn dispatch(ui: &ConsoleWindow, cmd: TrayCommand) {
    use TrayCommand::*;
    match cmd {
        Show => show(ui),
        Hide => ui.invoke_hide_to_tray(),
        Pin => {
            show(ui);
            if let Some(window) = handle(ui) {
                let pin = !ui.get_tray_pinned();
                match set_always_on_top(window, pin) {
                    Ok(_) => ui.set_tray_pinned(pin),
                    Err(e) => set_notice(ui, &e.to_string(), true),
                }
            }
        }
        Review | Queue | Editor | Settings => {
            ui.set_tab(match cmd {
                Review => 12,
                Queue => 2,
                Editor => 7,
                _ => 4,
            });
            show(ui);
        }
        Overlay => ui.invoke_toggle_overlay_requested(),
        Preview => ui.invoke_open_preview_requested(),
        Data => ui.invoke_open_data_requested(),
        Quit => {
            ui.invoke_save_settings_requested();
            ui.invoke_quit_requested();
        }
    }
}

fn register(ui: &ConsoleWindow) -> Option<TrayIcon> {
    let title = ui.get_window_title();
    let config =
        TrayConfig::new(format!("{title} · 左键打开，右键菜单")).with_window_title(title.as_str());
    let icon = TrayIcon::new(config);
    ui.set_tray_ready(icon.is_ok());
    match icon {
        Ok(icon) => Some(icon),
        Err(e) => {
            show(ui);
            set_notice(ui, &format!("无法创建通知区图标，将自动重试 · {e}"), true);
            None
        }
    }
}

/// Keep the owner and menu on Slint's UI thread, including while the window is hidden.
pub(super) fn install(ui: &ConsoleWindow) -> slint::Timer {
    let weak = ui.as_weak();
    ui.on_hide_to_tray(move || {
        if let Some(ui) = weak.upgrade() {
            if ui.get_tray_ready() {
                ui.invoke_save_settings_requested();
                let _ = ui.hide();
            } else {
                ui.window().set_minimized(true);
            }
        }
    });
    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_save_settings_requested();
            if !ui.get_tray_ready() {
                ui.invoke_quit_requested();
            }
        }
        slint::CloseRequestResponse::HideWindow
    });
    let owner = RefCell::new((register(ui), Instant::now()));
    let timer = slint::Timer::default();
    let weak = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let Ok(mut state) = owner.try_borrow_mut() else {
                return;
            };
            let (icon, last_attempt) = &mut *state;
            if icon.is_none() && last_attempt.elapsed() >= Duration::from_secs(5) {
                *last_attempt = Instant::now();
                *icon = register(&ui);
            }
            let Some(tray) = icon.as_mut() else {
                return;
            };
            for event in tray.pump_messages() {
                match event {
                    TrayEvent::LeftClick | TrayEvent::DoubleClick => show(&ui),
                    TrayEvent::RightClick => {
                        let visible = ui.window().is_visible() && !ui.window().is_minimized();
                        if visible {
                            if let Some(pin) = handle(&ui).and_then(|w| is_always_on_top(w).ok()) {
                                ui.set_tray_pinned(pin);
                            }
                        }
                        match tray.menu(
                            visible,
                            ui.get_tray_pinned(),
                            ui.get_overlay_hidden(),
                            ui.get_pending_count(),
                        ) {
                            Ok(Some(cmd)) => dispatch(&ui, cmd),
                            Ok(None) => {}
                            Err(e) => {
                                show(&ui);
                                set_notice(&ui, &e.to_string(), true);
                            }
                        }
                    }
                    TrayEvent::TaskbarRestarted { re_added: false } => {
                        ui.set_tray_ready(false);
                        show(&ui);
                        *icon = None;
                        break;
                    }
                    TrayEvent::CloseRequested => dispatch(&ui, TrayCommand::Quit),
                    _ => {}
                }
            }
        },
    );
    timer
}
