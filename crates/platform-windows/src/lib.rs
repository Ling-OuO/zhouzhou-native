//! Native Windows platform capabilities for Zhouzhou Radio.
//!
//! The crate intentionally stays below the GUI/business layers: it owns only
//! Win32 resources and exposes small, testable APIs.

#![cfg_attr(not(windows), allow(unused))]

#[cfg(not(windows))]
compile_error!("zhouzhou-platform-windows only supports Windows");

pub mod autostart;
pub mod credential;
pub mod dialogs;
pub mod dpi;
pub mod error;
pub mod hotkey;
pub mod process;
pub mod shutdown;
pub mod single_instance;
pub mod tray;
pub mod window;

mod handle;
mod wide;

pub use autostart::{AutoStart, AutoStartStatus};
pub use credential::{protect_credential, unprotect_credential, CredentialProtector, DpapiScope};
pub use dialogs::{choose_artwork, choose_lyrics_file};
pub use dpi::{current_thread_dpi_awareness, dpi_for_window, enable_per_monitor_v2, DpiAwareness};
pub use error::PlatformError;
pub use hotkey::{Hotkey, HotkeyError, HotkeyEvent, HotkeyId, HotkeyManager, HotkeyModifiers};
pub use process::{
    detect_obs_processes, is_obs_executable_name, is_obs_running, ObsProcessInfo,
    OBS_EXECUTABLE_NAMES,
};
pub use shutdown::ShutdownSignal;
pub use single_instance::{AcquireOutcome, SingleInstance};
pub use tray::{TrayConfig, TrayEvent, TrayIcon};
pub use window::{
    activate_existing_window, activate_window, find_window, foreground_window, is_always_on_top,
    set_always_on_top, set_foreground_window_always_on_top, toggle_always_on_top,
    ActivationOutcome, WindowHandle, WindowTarget,
};
