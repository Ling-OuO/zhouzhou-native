use thiserror::Error;

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ObsError {
    #[error("OBS configuration error: {0}")]
    Configuration(String),
    #[error("OBS WebSocket connection failed")]
    Connection,
    #[error("OBS WebSocket authentication failed: {0}")]
    Authentication(String),
    #[error("OBS WebSocket protocol error: {0}")]
    Protocol(String),
    #[error("OBS request timed out")]
    Timeout,
    #[error("OBS request failed ({code}): {comment}")]
    RequestFailed { code: i64, comment: String },
}
