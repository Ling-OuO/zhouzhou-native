#![allow(dead_code)]

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;
use zhouzhou_dyhub_adapter::{DyHubTransport, HttpResponse, TransportError};

#[derive(Clone, Debug)]
pub enum Reply {
    Json(Value),
    Status(u16),
    Error(TransportError),
    Hang(Duration),
}

#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub method: &'static str,
    pub url: String,
    pub path: String,
    pub body: Option<Value>,
    pub timeout: Duration,
}

#[derive(Default)]
struct MockState {
    replies: HashMap<(String, String), VecDeque<Reply>>,
    requests: Vec<RecordedRequest>,
}

#[derive(Clone, Default)]
pub struct MockTransport {
    state: Arc<Mutex<MockState>>,
}

impl MockTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn queue_get(&self, path: &str, reply: Reply) {
        self.queue("GET", path, reply);
    }

    pub fn queue_post(&self, path: &str, reply: Reply) {
        self.queue("POST", path, reply);
    }

    fn queue(&self, method: &str, path: &str, reply: Reply) {
        let mut state = self.state.lock().expect("mock lock");
        state
            .replies
            .entry((method.to_string(), normalize_path(path)))
            .or_default()
            .push_back(reply);
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().expect("mock lock").requests.clone()
    }

    pub fn requests_for(&self, method: &str, path: &str) -> Vec<RecordedRequest> {
        let path = normalize_path(path);
        self.requests()
            .into_iter()
            .filter(|request| request.method == method && request.path == path)
            .collect()
    }

    fn next_reply(
        &self,
        method: &'static str,
        url: &str,
        path: &str,
        body: Option<Value>,
        timeout: Duration,
    ) -> Reply {
        let mut state = self.state.lock().expect("mock lock");
        state.requests.push(RecordedRequest {
            method,
            url: url.to_string(),
            path: path.to_string(),
            body,
            timeout,
        });
        state
            .replies
            .get_mut(&(method.to_string(), path.to_string()))
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| {
                Reply::Error(TransportError::Network(format!(
                    "unexpected mock request: {method} {path}"
                )))
            })
    }
}

fn normalize_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    }
}

fn path_of(url: &str) -> String {
    url.find("/api/")
        .map(|index| url[index..].to_string())
        .unwrap_or_else(|| url.to_string())
}

#[async_trait]
impl DyHubTransport for MockTransport {
    async fn get_json(&self, url: &str, timeout: Duration) -> Result<Value, TransportError> {
        let path = path_of(url);
        let reply = self.next_reply("GET", url, &path, None, timeout);
        match reply {
            Reply::Json(value) => Ok(value),
            Reply::Error(error) => Err(error),
            Reply::Hang(duration) => {
                tokio::time::sleep(duration).await;
                Err(TransportError::Network("mock hang completed".to_string()))
            }
            Reply::Status(status) => Err(TransportError::InvalidResponse(format!(
                "mock GET received status-only reply {status}"
            ))),
        }
    }

    async fn post_json(
        &self,
        url: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<HttpResponse, TransportError> {
        let path = path_of(url);
        let reply = self.next_reply("POST", url, &path, Some(body.clone()), timeout);
        match reply {
            Reply::Json(value) => Ok(HttpResponse {
                status: 200,
                body: value,
            }),
            Reply::Status(status) => Ok(HttpResponse {
                status,
                body: Value::Null,
            }),
            Reply::Error(error) => Err(error),
            Reply::Hang(duration) => {
                tokio::time::sleep(duration).await;
                Err(TransportError::Network("mock hang completed".to_string()))
            }
        }
    }
}

pub fn test_config(room_id: &str, secret: &str) -> zhouzhou_dyhub_adapter::DyHubConfig {
    zhouzhou_dyhub_adapter::DyHubConfig {
        base_url: "http://mock.dyhub.local".to_string(),
        room_id: room_id.to_string(),
        secret: secret.to_string(),
        webhook_url: "http://127.0.0.1:8787/ingest/danmaku".to_string(),
        probe_cache_ttl: Duration::from_secs(5),
        probe_timeout: Duration::from_millis(1500),
        reconnect_cooldown: Duration::from_secs(300),
        accounts_timeout: Duration::from_millis(1500),
        connect_timeout: Duration::from_millis(8000),
        webhook_check_cooldown: Duration::from_secs(15),
        webhooks_timeout: Duration::from_millis(1500),
        webhook_register_timeout: Duration::from_millis(3000),
        poll_interval: Duration::from_millis(30),
    }
}
