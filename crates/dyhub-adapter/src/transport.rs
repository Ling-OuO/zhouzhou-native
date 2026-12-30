use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum TransportError {
    #[error("request timed out")]
    Timeout,
    #[error("network error: {0}")]
    Network(String),
    #[error("invalid response: {0}")]
    InvalidResponse(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Value,
}

#[async_trait]
pub trait DyHubTransport: Send + Sync + 'static {
    async fn get_json(&self, url: &str, timeout: Duration) -> Result<Value, TransportError>;

    async fn post_json(
        &self,
        url: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<HttpResponse, TransportError>;
}

/// Plain-HTTP client used for locally hosted DyHub endpoints.
///
/// TLS and proxy support are deliberately disabled so localhost traffic never
/// gets routed through an environment proxy. Request bytes/errors are reduced
/// to safe classifications and never embed the configured webhook secret.
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new() -> Result<Self, TransportError> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .map_err(|_| TransportError::Network("failed to build HTTP client".to_string()))?;
        Ok(Self { client })
    }

    fn map_error(error: reqwest::Error) -> TransportError {
        if error.is_timeout() {
            TransportError::Timeout
        } else if error.is_connect() {
            TransportError::Network("connection failed".to_string())
        } else if error.is_builder() {
            TransportError::Network("invalid request".to_string())
        } else if error.is_decode() {
            TransportError::InvalidResponse("response could not be decoded".to_string())
        } else {
            TransportError::Network("request failed".to_string())
        }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new().expect("building a plain HTTP client without TLS or proxy cannot fail")
    }
}

#[async_trait]
impl DyHubTransport for ReqwestTransport {
    async fn get_json(&self, url: &str, timeout: Duration) -> Result<Value, TransportError> {
        let response = self
            .client
            .get(url)
            .timeout(timeout)
            .send()
            .await
            .map_err(Self::map_error)?;
        let bytes = response.bytes().await.map_err(Self::map_error)?;
        serde_json::from_slice(&bytes)
            .map_err(|_| TransportError::InvalidResponse("response was not valid JSON".to_string()))
    }

    async fn post_json(
        &self,
        url: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<HttpResponse, TransportError> {
        let response = self
            .client
            .post(url)
            .timeout(timeout)
            .json(body)
            .send()
            .await
            .map_err(Self::map_error)?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(Self::map_error)?;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        Ok(HttpResponse { status, body })
    }
}
