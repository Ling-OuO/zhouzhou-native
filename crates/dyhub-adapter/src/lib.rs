//! Compatibility adapter for DyHub's HMAC webhook ingress and local HTTP API.
//!
//! The crate keeps DyHub-specific payload and API details out of
//! `zhouzhou-danmaku-interface`; callers only see the shared event contract,
//! an injectable transport for deterministic tests, and the legacy domain
//! projection needed by the current request router.

mod collector;
mod ingress;
mod normalize;
mod probe;
mod signature;
mod transport;

pub use collector::DyHubCollector;
pub use ingress::DyHubWebhookIngress;
pub use normalize::{
    js_trim, normalize_webhook_chat, strip_emoji_placeholders, to_domain_input,
    WebhookIgnoreReason, WebhookNormalizeError,
};
pub use probe::{
    DyHubActionOutcome, DyHubClient, DyHubConfig, DyHubProbeData, DEFAULT_ACCOUNTS_TIMEOUT,
    DEFAULT_COLLECTOR_POLL_INTERVAL, DEFAULT_CONNECT_TIMEOUT, DEFAULT_DYHUB_URL,
    DEFAULT_PROBE_CACHE_TTL, DEFAULT_PROBE_TIMEOUT, DEFAULT_RECONNECT_COOLDOWN,
    DEFAULT_WEBHOOKS_TIMEOUT, DEFAULT_WEBHOOK_CHECK_COOLDOWN, DEFAULT_WEBHOOK_REGISTER_TIMEOUT,
    DEFAULT_WEBHOOK_URL,
};
pub use signature::{hmac_sha256_hex, verify_signature};
pub use transport::{DyHubTransport, HttpResponse, ReqwestTransport, TransportError};

pub const DYHUB_COLLECTOR_ID: &str = "dyhub";
pub const DYHUB_SOURCE: &str = "dyhub";

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(1)
        .max(1)
}
