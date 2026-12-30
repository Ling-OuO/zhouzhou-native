use std::time::Duration;

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, Utf8Bytes},
    MaybeTlsStream, WebSocketStream,
};

use crate::{ObsClientConfig, ObsError};

const PROTOCOL_VERSION: u64 = 1;
const RPC_VERSION: u64 = 1;

#[async_trait]
pub trait ObsRpc: Send + Sync {
    async fn request(
        &self,
        request_type: &str,
        request_data: Value,
        timeout: Duration,
    ) -> Result<Value, ObsError>;
}

pub struct WebSocketObsRpc {
    config: ObsClientConfig,
}

impl WebSocketObsRpc {
    pub fn new(config: ObsClientConfig) -> Self {
        Self { config }
    }

    fn endpoint(&self) -> String {
        let host = self.config.host.trim();
        if host.contains(':') && !host.starts_with('[') {
            format!("ws://[{host}]:{}", self.config.port)
        } else {
            format!("ws://{host}:{}", self.config.port)
        }
    }
}

#[async_trait]
impl ObsRpc for WebSocketObsRpc {
    async fn request(
        &self,
        request_type: &str,
        request_data: Value,
        timeout: Duration,
    ) -> Result<Value, ObsError> {
        tokio::time::timeout(
            timeout,
            request_once(&self.endpoint(), &self.config, request_type, request_data),
        )
        .await
        .map_err(|_| ObsError::Timeout)?
    }
}

type ObsSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn request_once(
    endpoint: &str,
    config: &ObsClientConfig,
    request_type: &str,
    request_data: Value,
) -> Result<Value, ObsError> {
    let (mut socket, _) = connect_async(endpoint)
        .await
        .map_err(|_| ObsError::Connection)?;
    let hello = read_json(&mut socket).await?;
    identify(&mut socket, &hello, config.password.as_deref()).await?;

    let request_id = "zhouzhou-native-1";
    let request = build_request(request_type, request_id, request_data)?;
    send_json(&mut socket, &request).await?;

    loop {
        let message = read_json(&mut socket).await?;
        match message.get("op").and_then(Value::as_u64) {
            Some(5) => continue,
            Some(7) => {
                let response = parse_response(&message, request_id)?;
                let _ = socket.send(Message::Close(None)).await;
                return Ok(response);
            }
            _ => {
                return Err(ObsError::Protocol(
                    "unexpected message while waiting for request response".to_string(),
                ));
            }
        }
    }
}

async fn read_json(socket: &mut ObsSocket) -> Result<Value, ObsError> {
    loop {
        let message = socket
            .next()
            .await
            .ok_or_else(|| ObsError::Protocol("OBS closed the connection".to_string()))?
            .map_err(|_| ObsError::Connection)?;
        match message {
            Message::Text(text) => {
                return serde_json::from_str(&text)
                    .map_err(|_| ObsError::Protocol("OBS sent invalid JSON".to_string()));
            }
            Message::Binary(bytes) => {
                return serde_json::from_slice(&bytes)
                    .map_err(|_| ObsError::Protocol("OBS sent invalid JSON".to_string()));
            }
            Message::Ping(payload) => {
                let _ = socket.send(Message::Pong(payload)).await;
            }
            Message::Pong(_) => {}
            Message::Close(_) => {
                return Err(ObsError::Protocol("OBS closed the connection".to_string()));
            }
            Message::Frame(_) => {}
        }
    }
}

async fn send_json(socket: &mut ObsSocket, value: &Value) -> Result<(), ObsError> {
    let text = serde_json::to_string(value)
        .map_err(|_| ObsError::Protocol("could not encode OBS request".to_string()))?;
    socket
        .send(Message::Text(Utf8Bytes::from(text)))
        .await
        .map_err(|_| ObsError::Connection)
}

async fn identify(
    socket: &mut ObsSocket,
    hello: &Value,
    password: Option<&str>,
) -> Result<(), ObsError> {
    if hello.get("op").and_then(Value::as_u64) != Some(0) {
        return Err(ObsError::Protocol("expected OBS Hello message".to_string()));
    }
    let data = hello
        .get("d")
        .and_then(Value::as_object)
        .ok_or_else(|| ObsError::Protocol("OBS Hello payload is missing".to_string()))?;
    let rpc_version = data
        .get("rpcVersion")
        .and_then(Value::as_u64)
        .ok_or_else(|| ObsError::Protocol("OBS RPC version is missing".to_string()))?;
    if rpc_version < RPC_VERSION {
        return Err(ObsError::Protocol(
            "OBS WebSocket protocol is too old".to_string(),
        ));
    }
    let authentication = data.get("authentication");
    let response = match authentication {
        Some(challenge) if challenge.is_object() => {
            let password = password
                .filter(|value| !value.is_empty())
                .ok_or_else(|| ObsError::Authentication("a password is required".to_string()))?;
            Some(authentication_response(password, challenge)?)
        }
        _ => None,
    };

    let identify = build_identify_payload(response)?;
    send_json(socket, &identify).await?;
    let identified = read_json(socket).await?;
    if identified.get("op").and_then(Value::as_u64) != Some(2) {
        return Err(ObsError::Authentication(
            "OBS rejected the Identify request".to_string(),
        ));
    }
    Ok(())
}

pub fn build_identify_payload(authentication: Option<String>) -> Result<Value, ObsError> {
    let mut data = serde_json::Map::new();
    data.insert(
        "rpcVersion".to_string(),
        Value::Number(PROTOCOL_VERSION.into()),
    );
    if let Some(authentication) = authentication {
        data.insert("authentication".to_string(), Value::String(authentication));
    }
    Ok(json!({ "op": 1, "d": Value::Object(data) }))
}

pub fn authentication_response(password: &str, authentication: &Value) -> Result<String, ObsError> {
    let challenge = authentication
        .get("challenge")
        .and_then(Value::as_str)
        .ok_or_else(|| ObsError::Protocol("OBS authentication challenge is missing".to_string()))?;
    let salt = authentication
        .get("salt")
        .and_then(Value::as_str)
        .ok_or_else(|| ObsError::Protocol("OBS authentication salt is missing".to_string()))?;
    let secret = base64_sha256(format!("{password}{salt}").as_bytes());
    Ok(base64_sha256(format!("{secret}{challenge}").as_bytes()))
}

fn base64_sha256(value: &[u8]) -> String {
    let digest = Sha256::digest(value);
    STANDARD.encode(digest)
}

fn build_request(
    request_type: &str,
    request_id: &str,
    request_data: Value,
) -> Result<Value, ObsError> {
    if request_type.trim().is_empty() || request_id.is_empty() {
        return Err(ObsError::Protocol(
            "OBS request type and ID must not be empty".to_string(),
        ));
    }
    Ok(json!({
        "op": 6,
        "d": {
            "requestType": request_type,
            "requestId": request_id,
            "requestData": request_data,
        }
    }))
}

fn parse_response(message: &Value, request_id: &str) -> Result<Value, ObsError> {
    let data = message
        .get("d")
        .and_then(Value::as_object)
        .ok_or_else(|| ObsError::Protocol("OBS response payload is missing".to_string()))?;
    let returned_id = data
        .get("requestId")
        .and_then(Value::as_str)
        .ok_or_else(|| ObsError::Protocol("OBS response ID is missing".to_string()))?;
    if returned_id != request_id {
        return Err(ObsError::Protocol(
            "OBS response ID did not match the request".to_string(),
        ));
    }
    let status = data
        .get("requestStatus")
        .and_then(Value::as_object)
        .ok_or_else(|| ObsError::Protocol("OBS request status is missing".to_string()))?;
    if status.get("result").and_then(Value::as_bool) != Some(true) {
        let code = status.get("code").and_then(Value::as_i64).unwrap_or(0);
        let comment = sanitize_comment(status.get("comment"));
        return Err(ObsError::RequestFailed { code, comment });
    }
    Ok(data
        .get("responseData")
        .cloned()
        .unwrap_or_else(|| json!({})))
}

fn sanitize_comment(value: Option<&Value>) -> String {
    let raw = value
        .and_then(Value::as_str)
        .unwrap_or("OBS request failed");
    raw.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(160)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authentication_matches_obs_websocket_v5_formula() {
        let challenge = json!({
            "challenge": "p+3N0M1c2W9Yw2mBw==",
            "salt": "test-salt"
        });
        assert_eq!(
            authentication_response("test-password", &challenge).unwrap(),
            "fb3CVH25bWg9HSQIwotkrvXFZfL+mABJ/dnlbOgwEdQ="
        );
    }
}
