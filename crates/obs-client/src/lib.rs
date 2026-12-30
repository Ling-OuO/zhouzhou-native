//! Native localhost OBS WebSocket v5 client and overlay fitting logic.
//!
//! This crate is a direct Rust port of the legacy `使用/server/lib/obs.mjs`
//! behavior. It speaks the OBS WebSocket protocol directly and does not launch
//! a browser, Node.js, PowerShell, or any other runtime.

mod client;
mod config;
mod error;
mod overlay;
mod protocol;

pub use client::{probe_obs, ObsClient};
pub use config::{
    default_obs_config_path, load_obs_config, ObsClientConfig, ObsConfigFile, OVERLAY_SOURCE,
};
pub use error::ObsError;
pub use overlay::{
    compute_fit_geometry, compute_fit_transform, FitOverlayResult, OverlayBounds, OverlayFit,
    OverlayFitError, OverlayFitSkipped, OverlayGeometry,
};
pub use protocol::{authentication_response, build_identify_payload, ObsRpc, WebSocketObsRpc};
