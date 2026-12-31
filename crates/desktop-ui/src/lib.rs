mod backend;
mod bridge;
mod config;
mod console;
mod error;
mod hotkeys;
mod lyrics;
mod model;
mod style;

pub use backend::{
    binding_status_rows, hotkey_label, parse_tags, unix_time_ms, ActionReceipt, ConsoleBackend,
    LibrarySongInput, SettingsInput,
};
pub use bridge::{ConsoleBridge, ConsoleCommand};
pub use config::{ConsoleConfig, ExternalUrlOpener, SystemUrlOpener};
pub use console::{run_console, ConsoleApp, ConsoleWindow, DesktopError};
pub use error::ConsoleError;
pub use hotkeys::{
    action_for_key, is_supported_key, normalize_key, HotkeyBinding, HotkeyRegistration,
    HotkeyRegistry,
};
pub use lyrics::{
    LyricsCatalogData, LyricsConfigData, LyricsImportInput, LyricsImportReceipt, LyricsPanelData,
    LyricsPresetData, LyricsPreviewMode, LyricsSnapshot, LyricsSourceMeta, LyricsSourceOption,
    LyricsSourcesData,
};
pub use model::{
    build_snapshot, format_duration, ConsoleSnapshot, CurrentItem, LibraryItemData,
    PendingItemData, QueueItemData, RestoreSummary, SettingsSnapshot, SungItemData,
};
pub use slint::ComponentHandle;
pub use style::{
    normalize_layout_style, parse_style_id, style_pack, StyleCapabilities, StylePack, StylePackId,
    BUILTIN_STYLE_PACKS,
};
