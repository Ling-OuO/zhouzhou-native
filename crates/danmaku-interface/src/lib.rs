//! Shared, transport-neutral danmaku event contract and collector boundary.
//!
//! This crate deliberately contains no DyHub, Douyin WebSocket, HTTP server, or
//! UI-specific data structures.

mod collector;
mod event;
mod mock;
mod sink;

pub use collector::{
    default_stop_timeout, Collector, CollectorError, CollectorStatus, EventIngress, IngressOutcome,
    IngressRequest, RoomTarget,
};
pub use event::CollectorLifecycle;
pub use event::{
    event_types, ChatPayload, ConnectionState, ConnectionStatusPayload, ContractError,
    DanmakuEvent, EnterPayload, EventBody, FansClub, FansClubAction, FansClubPayload,
    FollowPayload, GiftPayload, LikePayload, LiveEndedPayload, LiveStartedPayload, Platform,
    RoomStatsPayload, RoomStatusPayload, User, UserAction, UserEventPayload, PLATFORM_DOUYIN,
    SCHEMA_VERSION_V1,
};
pub use mock::MockCollector;
pub use sink::{
    CollectorMetrics, EmitOutcome, EventMetrics, EventQueue, EventSink, DEFAULT_DROP_LOG_INTERVAL,
    DEFAULT_QUEUE_CAPACITY, DEFAULT_SEND_TIMEOUT,
};
