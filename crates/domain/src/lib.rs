//! Pure, deterministic business core for Zhouzhou Radio.
//!
//! This crate deliberately has no dependency on HTTP, persistence, GUI,
//! Windows APIs, wall-clock time, or operating-system randomness.

pub mod auto_start;
pub mod blindbox;
pub mod danmaku;
pub mod js;
pub mod overlay_scene;
pub mod playback;
pub mod recap;
pub mod reducer;
pub mod song_title;
pub mod state;
pub mod stats;
mod walkman_fonts;
pub mod walkman_svg;

pub use auto_start::should_auto_start;
pub use blindbox::{
    candidates, draw_with_rng, fuzzy, matches_tag, next_id, norm, parse_bulk, DrawOutcome,
    RandomSource,
};
pub use danmaku::{
    parse_command, parse_hold_command, DanmakuInput, DanmakuRouter, Decision, HoldCommand,
    ParsedCommand,
};
pub use overlay_scene::{build_walkman_scene, SceneRect, WalkmanScene};
pub use playback::{
    PlaybackCapabilities, PlaybackPosition, PlaybackPositionState, PLAYBACK_CONTRACT_VERSION,
    PLAYBACK_POSITION_TTL_MS, PLAYBACK_SEEK_TIMEOUT_MS,
};
pub use recap::recap_markdown;
pub use reducer::{
    apply_action, derive_timers, fold, ActionContext, ActionOutcome, PendingEvent, StoredEvent,
    Timers,
};
pub use state::{
    Badge, BreakState, Item, ItemKind, PlaybackConfirmation, Pool, Request, Reveal, Song,
    SongLibrary, SongTimer, State, Status, Sung, Total,
};
pub use stats::{
    compute_statistics, FanStatRow, SessionSlice, SongStatRow, Statistics, StatsWindow,
};
pub use walkman_fonts::{default_assets_dir, set_overlay_assets_dir};
pub use walkman_svg::render_walkman_svg;
