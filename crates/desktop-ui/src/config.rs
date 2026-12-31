use std::process::Command;
use std::time::Duration;

use crate::error::ConsoleError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleConfig {
    pub preview_url: String,
    pub editor_url: String,
    pub lyrics_url: String,
    pub lyrics_api_url: String,
    pub refresh_interval: Duration,
}

impl Default for ConsoleConfig {
    fn default() -> Self {
        Self {
            preview_url: "http://127.0.0.1:8787/overlay".to_string(),
            editor_url: "http://127.0.0.1:8787/overlay?edit=1".to_string(),
            lyrics_url: "http://127.0.0.1:8787/lyrics-overlay".to_string(),
            lyrics_api_url: "http://127.0.0.1:8787".to_string(),
            refresh_interval: Duration::from_millis(500),
        }
    }
}

impl ConsoleConfig {
    pub fn validate(&self) -> Result<(), ConsoleError> {
        validate_local_url("preview_url", &self.preview_url)?;
        validate_local_url("editor_url", &self.editor_url)?;
        validate_local_url("lyrics_url", &self.lyrics_url)?;
        validate_local_url("lyrics_api_url", &self.lyrics_api_url)?;
        if self.refresh_interval < Duration::from_millis(100) {
            return Err(ConsoleError::new(
                "invalid-config",
                "刷新间隔不能小于 100 毫秒",
            ));
        }
        if self.refresh_interval > Duration::from_secs(10) {
            return Err(ConsoleError::new(
                "invalid-config",
                "刷新间隔不能大于 10 秒",
            ));
        }
        Ok(())
    }
}

fn validate_local_url(field: &str, url: &str) -> Result<(), ConsoleError> {
    let parsed = url.trim();
    if parsed.is_empty() {
        return Err(ConsoleError::new(
            "invalid-config",
            format!("{field} 不能为空"),
        ));
    }
    let host = parsed
        .strip_prefix("http://")
        .or_else(|| parsed.strip_prefix("https://"));
    let Some(host) = host else {
        return Err(ConsoleError::new(
            "invalid-config",
            format!("{field} 必须以 http:// 或 https:// 开头"),
        ));
    };
    if host.is_empty() || host.starts_with('/') || host.contains(char::is_whitespace) {
        return Err(ConsoleError::new(
            "invalid-config",
            format!("{field} 不是有效的网址"),
        ));
    }
    Ok(())
}

pub trait ExternalUrlOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), ConsoleError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemUrlOpener;

impl ExternalUrlOpener for SystemUrlOpener {
    fn open(&self, url: &str) -> Result<(), ConsoleError> {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(ConsoleError::new(
                "invalid-url",
                "只允许打开 HTTP 或 HTTPS 地址",
            ));
        }

        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = Command::new("rundll32");
            command.args(["url.dll,FileProtocolHandler", url]);
            command
        };

        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = Command::new("open");
            command.arg(url);
            command
        };

        #[cfg(all(unix, not(target_os = "macos")))]
        let mut command = {
            let mut command = Command::new("xdg-open");
            command.arg(url);
            command
        };

        command.spawn().map(|_| ()).map_err(|error| {
            ConsoleError::new("open-url-failed", format!("无法打开浏览器：{error}"))
                .with_detail(error.to_string())
        })
    }
}
