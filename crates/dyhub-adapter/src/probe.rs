use std::{
    fmt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::task::JoinHandle;
use zhouzhou_domain::js;

use crate::{
    normalize::js_value_string,
    transport::{DyHubTransport, TransportError},
};

pub const DEFAULT_DYHUB_URL: &str = "http://127.0.0.1:8757";
pub const DEFAULT_WEBHOOK_URL: &str = "http://127.0.0.1:8787/ingest/danmaku";
pub const DEFAULT_PROBE_CACHE_TTL: Duration = Duration::from_secs(5);
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_millis(1_500);
pub const DEFAULT_RECONNECT_COOLDOWN: Duration = Duration::from_millis(300_000);
pub const DEFAULT_ACCOUNTS_TIMEOUT: Duration = Duration::from_millis(1_500);
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_millis(8_000);
pub const DEFAULT_WEBHOOK_CHECK_COOLDOWN: Duration = Duration::from_millis(15_000);
pub const DEFAULT_WEBHOOKS_TIMEOUT: Duration = Duration::from_millis(1_500);
pub const DEFAULT_WEBHOOK_REGISTER_TIMEOUT: Duration = Duration::from_millis(3_000);
pub const DEFAULT_COLLECTOR_POLL_INTERVAL: Duration = Duration::from_millis(5_000);

#[derive(Clone)]
pub struct DyHubConfig {
    pub base_url: String,
    pub room_id: String,
    pub secret: String,
    pub webhook_url: String,
    pub probe_cache_ttl: Duration,
    pub probe_timeout: Duration,
    pub reconnect_cooldown: Duration,
    pub accounts_timeout: Duration,
    pub connect_timeout: Duration,
    pub webhook_check_cooldown: Duration,
    pub webhooks_timeout: Duration,
    pub webhook_register_timeout: Duration,
    pub poll_interval: Duration,
}

impl fmt::Debug for DyHubConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DyHubConfig")
            .field("base_url", &self.base_url)
            .field("room_id", &self.room_id)
            .field("secret", &"<redacted>")
            .field("webhook_url", &self.webhook_url)
            .field("probe_cache_ttl", &self.probe_cache_ttl)
            .field("probe_timeout", &self.probe_timeout)
            .field("reconnect_cooldown", &self.reconnect_cooldown)
            .field("accounts_timeout", &self.accounts_timeout)
            .field("connect_timeout", &self.connect_timeout)
            .field("webhook_check_cooldown", &self.webhook_check_cooldown)
            .field("webhooks_timeout", &self.webhooks_timeout)
            .field("webhook_register_timeout", &self.webhook_register_timeout)
            .field("poll_interval", &self.poll_interval)
            .finish()
    }
}

impl Default for DyHubConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_DYHUB_URL.to_string(),
            room_id: String::new(),
            secret: String::new(),
            webhook_url: DEFAULT_WEBHOOK_URL.to_string(),
            probe_cache_ttl: DEFAULT_PROBE_CACHE_TTL,
            probe_timeout: DEFAULT_PROBE_TIMEOUT,
            reconnect_cooldown: DEFAULT_RECONNECT_COOLDOWN,
            accounts_timeout: DEFAULT_ACCOUNTS_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            webhook_check_cooldown: DEFAULT_WEBHOOK_CHECK_COOLDOWN,
            webhooks_timeout: DEFAULT_WEBHOOKS_TIMEOUT,
            webhook_register_timeout: DEFAULT_WEBHOOK_REGISTER_TIMEOUT,
            poll_interval: DEFAULT_COLLECTOR_POLL_INTERVAL,
        }
    }
}

impl DyHubConfig {
    pub fn new(room_id: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            room_id: room_id.into(),
            secret: secret.into(),
            ..Self::default()
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn with_webhook_url(mut self, webhook_url: impl Into<String>) -> Self {
        self.webhook_url = webhook_url.into();
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DyHubActionOutcome {
    HttpStatus(u16),
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DyHubProbeData {
    pub reachable: bool,
    pub status: String,
    pub step: String,
    pub msgs: u64,
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reconnect_result: Option<DyHubActionOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_re_registered: Option<u16>,
}

impl DyHubProbeData {
    pub fn unreachable() -> Self {
        Self {
            reachable: false,
            status: "unknown".to_string(),
            step: String::new(),
            msgs: 0,
            started_at: None,
            last_reconnect_result: None,
            webhook: None,
            webhook_re_registered: None,
        }
    }
}

struct ProbeState {
    data: DyHubProbeData,
    last_probe_at: Option<Instant>,
    last_reconnect: Option<Instant>,
    last_webhook_check: Option<Instant>,
    generation: u64,
}

pub struct DyHubClient<T: DyHubTransport> {
    config: DyHubConfig,
    transport: T,
    state: Mutex<ProbeState>,
    background: Mutex<Vec<JoinHandle<()>>>,
}

impl<T: DyHubTransport> DyHubClient<T> {
    pub fn new(config: DyHubConfig, transport: T) -> Self {
        Self {
            config,
            transport,
            state: Mutex::new(ProbeState {
                data: DyHubProbeData::unreachable(),
                last_probe_at: None,
                last_reconnect: None,
                last_webhook_check: None,
                generation: 0,
            }),
            background: Mutex::new(Vec::new()),
        }
    }

    pub fn config(&self) -> &DyHubConfig {
        &self.config
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn cached_probe(&self) -> DyHubProbeData {
        self.lock_state().data.clone()
    }

    pub fn reset_background_throttles(&self) {
        let mut state = self.lock_state();
        state.last_reconnect = None;
        state.last_webhook_check = None;
        state.last_probe_at = None;
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, ProbeState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_background(&self) -> std::sync::MutexGuard<'_, Vec<JoinHandle<()>>> {
        self.background
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn spawn_tracked(&self, future: impl std::future::Future<Output = ()> + Send + 'static) {
        let mut background = self.lock_background();
        background.retain(|handle| !handle.is_finished());
        background.push(tokio::spawn(future));
    }

    /// Waits for every self-healing task spawned so far. Intended for graceful
    /// shutdown and deterministic tests; `probe` never waits on these tasks.
    pub async fn drain_background(&self) {
        loop {
            let handles = {
                let mut background = self.lock_background();
                std::mem::take(&mut *background)
            };
            if handles.is_empty() {
                break;
            }
            for handle in handles {
                if let Err(error) = handle.await {
                    tracing::warn!(%error, "DyHub background maintenance task failed");
                }
            }
        }
    }

    async fn get_with_timeout(
        &self,
        url: &str,
        timeout: Duration,
    ) -> Result<Value, TransportError> {
        match tokio::time::timeout(timeout, self.transport.get_json(url, timeout)).await {
            Ok(result) => result,
            Err(_) => Err(TransportError::Timeout),
        }
    }

    async fn post_with_timeout(
        &self,
        url: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<crate::transport::HttpResponse, TransportError> {
        match tokio::time::timeout(timeout, self.transport.post_json(url, body, timeout)).await {
            Ok(result) => result,
            Err(_) => Err(TransportError::Timeout),
        }
    }

    fn endpoint(&self, path: &str) -> String {
        format!(
            "{}/{}",
            self.config.base_url.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    }

    async fn fetch_probe(&self) -> Result<DyHubProbeData, TransportError> {
        let value = self
            .get_with_timeout(&self.endpoint("/api/rooms"), self.config.probe_timeout)
            .await?;
        parse_rooms_probe(&value, &self.config.room_id)
    }

    /// Probes DyHub's room list, using a short cache and spawning non-blocking
    /// reconnect/webhook maintenance work when the legacy conditions are met.
    pub async fn probe(self: &Arc<Self>) -> DyHubProbeData {
        let now = Instant::now();
        let generation = {
            let mut state = self.lock_state();
            if state.last_probe_at.is_some_and(|last| {
                now.saturating_duration_since(last) < self.config.probe_cache_ttl
            }) {
                return state.data.clone();
            }
            state.last_probe_at = Some(now);
            state.generation = state.generation.wrapping_add(1);
            state.generation
        };

        let fetched = match self.fetch_probe().await {
            Ok(data) => data,
            Err(_) => DyHubProbeData::unreachable(),
        };

        let (data, spawn_reconnect, spawn_webhook) = {
            let mut state = self.lock_state();
            if state.generation != generation {
                return state.data.clone();
            }
            state.data = fetched.clone();
            let observed_at = Instant::now();
            let room_configured = !self.config.room_id.trim().is_empty();
            let reconnect_due = room_configured
                && fetched.reachable
                && matches!(fetched.status.as_str(), "closed" | "error")
                && fetched.step != "listening"
                && state.last_reconnect.is_none_or(|last| {
                    observed_at.saturating_duration_since(last) > self.config.reconnect_cooldown
                });
            if reconnect_due {
                state.last_reconnect = Some(observed_at);
            }
            let webhook_due = room_configured
                && fetched.reachable
                && state.last_webhook_check.is_none_or(|last| {
                    observed_at.saturating_duration_since(last) > self.config.webhook_check_cooldown
                });
            if webhook_due {
                state.last_webhook_check = Some(observed_at);
            }
            (fetched, reconnect_due, webhook_due)
        };

        if spawn_reconnect {
            let client = Arc::clone(self);
            self.spawn_tracked(async move {
                client.run_reconnect(generation).await;
            });
        }
        if spawn_webhook {
            let client = Arc::clone(self);
            self.spawn_tracked(async move {
                client.run_webhook_check(generation).await;
            });
        }
        data
    }

    async fn run_reconnect(&self, generation: u64) {
        let accounts_url = self.endpoint("/api/accounts");
        let account_id = match self
            .get_with_timeout(&accounts_url, self.config.accounts_timeout)
            .await
        {
            Ok(accounts) => select_account_id(&accounts),
            Err(_) => None,
        };
        let mut request = serde_json::Map::new();
        request.insert(
            "roomId".to_string(),
            Value::String(self.config.room_id.clone()),
        );
        if let Some(account_id) = account_id {
            request.insert("accountId".to_string(), account_id);
        }
        let body = Value::Object(request);
        let outcome = match self
            .post_with_timeout(
                &self.endpoint("/api/rooms/connect"),
                &body,
                self.config.connect_timeout,
            )
            .await
        {
            Ok(response) => DyHubActionOutcome::HttpStatus(response.status),
            Err(error) => DyHubActionOutcome::Error(error_text("ERR ", &error.to_string(), 40)),
        };
        let mut state = self.lock_state();
        if state.generation == generation {
            state.data.last_reconnect_result = Some(outcome);
        }
    }

    async fn run_webhook_check(&self, generation: u64) {
        let url = self.endpoint("/api/webhooks");
        match self
            .get_with_timeout(&url, self.config.webhooks_timeout)
            .await
        {
            Ok(webhooks) if webhook_is_registered(&webhooks, &self.config.room_id) => {
                let mut state = self.lock_state();
                if state.generation == generation {
                    state.data.webhook = Some("ok".to_string());
                }
            }
            Ok(_) => {
                let body = json!({
                    "roomId": self.config.room_id,
                    "url": self.config.webhook_url,
                    "secret": self.config.secret,
                });
                match self
                    .post_with_timeout(&url, &body, self.config.webhook_register_timeout)
                    .await
                {
                    Ok(response) => {
                        let mut state = self.lock_state();
                        if state.generation == generation {
                            state.data.webhook_re_registered = Some(response.status);
                        }
                    }
                    Err(error) => {
                        let mut state = self.lock_state();
                        if state.generation == generation {
                            state.data.webhook = Some(error_text("ERR ", &error.to_string(), 30));
                        }
                    }
                }
            }
            Err(error) => {
                let mut state = self.lock_state();
                if state.generation == generation {
                    state.data.webhook = Some(error_text("ERR ", &error.to_string(), 30));
                }
            }
        }
    }
}

fn error_text(prefix: &str, message: &str, limit: usize) -> String {
    format!("{prefix}{}", js::slice_utf16(message, limit))
}

fn parse_rooms_probe(value: &Value, anchor_room: &str) -> Result<DyHubProbeData, TransportError> {
    let object = value.as_object().ok_or_else(|| {
        TransportError::InvalidResponse("rooms response must be a JSON object".to_string())
    })?;
    let rooms: &[Value] = match object.get("rooms") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(rooms)) => rooms,
        Some(other) if !js::truthy(Some(other)) => &[],
        Some(_) => {
            return Err(TransportError::InvalidResponse(
                "rooms field must be an array".to_string(),
            ));
        }
    };
    let room = rooms
        .iter()
        .find(|room| js_exact_string(room.get("roomId")) == anchor_room);
    let Some(room) = room else {
        return Ok(DyHubProbeData {
            reachable: true,
            status: "not-connected".to_string(),
            step: String::new(),
            msgs: 0,
            started_at: None,
            last_reconnect_result: None,
            webhook: None,
            webhook_re_registered: None,
        });
    };
    let status = room
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let step = room
        .pointer("/progress/step")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let msgs = room
        .pointer("/stats/msgCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let started_at = room.get("startedAt").and_then(js_positive_i64);
    Ok(DyHubProbeData {
        reachable: true,
        status,
        step,
        msgs,
        started_at,
        last_reconnect_result: None,
        webhook: None,
        webhook_re_registered: None,
    })
}

fn js_positive_i64(value: &Value) -> Option<i64> {
    let number = if value.is_null() {
        0.0
    } else {
        js::number(Some(value))
    };
    if number.is_finite() && number > 0.0 && number <= i64::MAX as f64 {
        Some(number as i64)
    } else {
        None
    }
}

fn js_exact_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(value) => js_value_string(Some(value)),
    }
}

fn select_account_id(value: &Value) -> Option<Value> {
    let list: &[Value] = match value {
        Value::Array(items) => items,
        Value::Object(object) => object
            .get("accounts")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        _ => &[],
    };
    let chosen = list
        .iter()
        .find(|account| account.get("name").and_then(Value::as_str) == Some("主播账号"))
        .or_else(|| {
            list.iter()
                .find(|account| account.get("hasLogin").and_then(Value::as_bool) == Some(true))
        })
        .or_else(|| list.first())?;
    let id = chosen.get("id")?;
    Some(id.clone())
}

fn webhook_is_registered(value: &Value, room_id: &str) -> bool {
    let list_value = match value.get("webhooks") {
        Some(webhooks) if js::truthy(Some(webhooks)) => webhooks,
        _ => value,
    };
    let Some(items) = list_value.as_array() else {
        return false;
    };
    items.iter().any(|item| {
        let url = match item.get("url") {
            Some(url) if js::truthy(Some(url)) => js_value_string(Some(url)),
            _ => String::new(),
        };
        url.contains("/ingest/danmaku") && js_exact_string(item.get("roomId")) == room_id
    })
}
