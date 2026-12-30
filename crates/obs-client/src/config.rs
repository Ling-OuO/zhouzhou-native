use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::ObsError;

pub const OVERLAY_SOURCE: &str = "舟粥电台叠层";
pub const DEFAULT_OBS_PORT: u16 = 4455;
pub const DEFAULT_OVERLAY_URL: &str = "http://127.0.0.1:8787/overlay";
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_millis(4_000);

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct ObsConfigFile {
    #[serde(default, rename = "server_enabled")]
    pub server_enabled: bool,
    #[serde(default, rename = "auth_required")]
    pub auth_required: bool,
    #[serde(default, rename = "server_port")]
    pub server_port: Option<u16>,
    #[serde(default, rename = "server_password")]
    pub server_password: Option<String>,
}

#[derive(Clone)]
pub struct ObsClientConfig {
    pub host: String,
    pub port: u16,
    pub password: Option<String>,
    pub request_timeout: Duration,
    pub overlay_url: String,
}

impl fmt::Debug for ObsClientConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObsClientConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("request_timeout", &self.request_timeout)
            .field("overlay_url", &self.overlay_url)
            .finish()
    }
}

impl ObsClientConfig {
    pub fn new(port: u16) -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port,
            password: None,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            overlay_url: DEFAULT_OVERLAY_URL.to_string(),
        }
    }

    pub fn with_password(mut self, password: impl Into<String>) -> Self {
        let password = password.into();
        self.password = (!password.is_empty()).then_some(password);
        self
    }

    pub fn with_overlay_url(mut self, overlay_url: impl Into<String>) -> Self {
        self.overlay_url = overlay_url.into();
        self
    }

    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    pub fn from_file(file: ObsConfigFile, overlay_url: impl Into<String>) -> Self {
        let password = file.server_password.filter(|password| !password.is_empty());
        Self {
            host: "127.0.0.1".to_string(),
            port: file
                .server_port
                .filter(|port| *port != 0)
                .unwrap_or(DEFAULT_OBS_PORT),
            password,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            overlay_url: overlay_url.into(),
        }
    }
}

pub fn default_obs_config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    if appdata.is_empty() {
        return None;
    }
    Some(
        PathBuf::from(appdata)
            .join("obs-studio")
            .join("plugin_config")
            .join("obs-websocket")
            .join("config.json"),
    )
}

pub fn load_obs_config(path: &Path) -> Result<ObsConfigFile, ObsError> {
    let bytes = std::fs::read(path).map_err(|error| {
        ObsError::Configuration(format!("cannot read websocket configuration: {error}"))
    })?;
    serde_json::from_slice(&bytes).map_err(|_| {
        ObsError::Configuration("websocket configuration is not valid JSON".to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_zero_falls_back_to_obs_default_and_debug_redacts_password() {
        let config = ObsClientConfig::from_file(
            ObsConfigFile {
                server_enabled: true,
                auth_required: true,
                server_port: Some(0),
                server_password: Some("do-not-print-this".to_string()),
            },
            DEFAULT_OVERLAY_URL,
        );
        assert_eq!(config.port, DEFAULT_OBS_PORT);
        let debug = format!("{config:?}");
        assert!(!debug.contains("do-not-print-this"));
        assert!(debug.contains("<redacted>"));
    }
}
