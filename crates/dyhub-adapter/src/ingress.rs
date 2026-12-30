use std::fmt;

use async_trait::async_trait;
use serde_json::Value;
use zhouzhou_danmaku_interface::{
    CollectorError, ConnectionState, EmitOutcome, EventIngress, EventSink, IngressOutcome,
    IngressRequest,
};

use crate::{
    normalize::{normalize_webhook_chat, to_domain_input, WebhookNormalizeError},
    signature::verify_signature,
    DYHUB_COLLECTOR_ID,
};

#[derive(Clone)]
pub struct DyHubWebhookIngress {
    collector_id: String,
    secret: String,
    fallback_room_id: Option<String>,
    connection_state: ConnectionState,
}

impl fmt::Debug for DyHubWebhookIngress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DyHubWebhookIngress")
            .field("collector_id", &self.collector_id)
            .field("secret", &"<redacted>")
            .field("fallback_room_id", &self.fallback_room_id)
            .field("connection_state", &self.connection_state)
            .finish()
    }
}

impl DyHubWebhookIngress {
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            collector_id: DYHUB_COLLECTOR_ID.to_string(),
            secret: secret.into(),
            fallback_room_id: None,
            connection_state: ConnectionState::Connected,
        }
    }

    pub fn with_collector_id(mut self, collector_id: impl Into<String>) -> Self {
        let collector_id = collector_id.into();
        if !collector_id.trim().is_empty() {
            self.collector_id = collector_id;
        }
        self
    }

    pub fn with_fallback_room_id(mut self, room_id: impl Into<String>) -> Self {
        let room_id = room_id.into();
        self.fallback_room_id = if room_id.trim().is_empty() {
            None
        } else {
            Some(room_id)
        };
        self
    }

    pub fn with_connection_state(mut self, connection_state: ConnectionState) -> Self {
        self.connection_state = connection_state;
        self
    }

    pub fn collector_id(&self) -> &str {
        &self.collector_id
    }

    pub fn fallback_room_id(&self) -> Option<&str> {
        self.fallback_room_id.as_deref()
    }

    pub fn project_legacy_input(
        &self,
        event: &zhouzhou_danmaku_interface::DanmakuEvent,
    ) -> Option<zhouzhou_domain::DanmakuInput> {
        to_domain_input(event, self.fallback_room_id.as_deref())
    }
}

#[async_trait]
impl EventIngress for DyHubWebhookIngress {
    fn collector_id(&self) -> &str {
        &self.collector_id
    }

    async fn accept(
        &self,
        request: IngressRequest,
        sink: &EventSink,
    ) -> Result<IngressOutcome, CollectorError> {
        let body: Value = match serde_json::from_slice(&request.raw_body) {
            Ok(body) => body,
            Err(_) => {
                return Ok(IngressOutcome::Rejected {
                    reason: "invalid-json".to_string(),
                });
            }
        };
        if !verify_signature(&request.raw_body, &request.headers, &self.secret) {
            return Ok(IngressOutcome::Rejected {
                reason: "bad-signature".to_string(),
            });
        }

        let event = match normalize_webhook_chat(
            &body,
            self.fallback_room_id.as_deref(),
            request.received_at,
            self.connection_state,
        ) {
            Ok(event) => event,
            Err(WebhookNormalizeError::Ignored(reason)) => {
                return Ok(IngressOutcome::Ignored {
                    reason: reason.as_str().to_string(),
                });
            }
            Err(WebhookNormalizeError::InvalidReceivedAt(_)) => {
                return Ok(IngressOutcome::Rejected {
                    reason: "invalid-received-at".to_string(),
                });
            }
            Err(WebhookNormalizeError::Contract(_)) => {
                return Ok(IngressOutcome::Rejected {
                    reason: "invalid-event".to_string(),
                });
            }
        };

        match sink.emit(event).await {
            EmitOutcome::Queued => Ok(IngressOutcome::Accepted {
                emitted: 1,
                dropped: 0,
            }),
            EmitOutcome::Dropped => Ok(IngressOutcome::Accepted {
                emitted: 0,
                dropped: 1,
            }),
        }
    }
}
