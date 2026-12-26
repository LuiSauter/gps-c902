//! GT06 device gateway for the dimax C902 fleet (task T3).
//!
//! - [`Gateway`]: tokio TCP listener, one task per connection, sessions keyed by IMEI.
//!   Login, heartbeat, alarm and `0x94` frames are ACKed before anything reaches the
//!   consumer (design rule 1), for known and unknown IMEIs alike.
//! - Output: a bounded stream of [`GatewayEvent`] (connections, every raw frame in and
//!   out, frame errors). See [`Gateway`] for the backpressure contract.
//! - [`DeviceDirectory`]: the allowlist hook the server implements; unknown IMEIs are
//!   flagged `known: false`.
//! - [`GatewayHandle`]: command delivery (`0x80` → matching `0x15` / `0x21`), online state,
//!   disconnect and [`MetricsSnapshot`].
//! - Tee mode ([`GatewayConfig::tee_addr`]): copies the raw inbound byte stream of every
//!   session to a second backend.
//! - Capture mode ([`run_capture`]): field-test logger, one line per frame.
//!
//! The crate has no database: persistence, the allowlist and command queueing belong to
//! the server.
#![warn(missing_docs)]

mod capture;
mod config;
mod directory;
mod event;
mod gateway;
mod metrics;
mod registry;
mod session;
mod summary;
mod tee;
mod time;

pub use capture::{Capture, capture_line, run_capture};
pub use config::{
    ConfigError, ENV_COMMAND_TIMEOUT_SECS, ENV_GT06_ADDR, ENV_TEE_ADDR, GatewayConfig,
    MAX_WIRE_FRAME,
};
pub use directory::{AllowAll, DeviceDirectory};
pub use event::{DisconnectReason, GatewayEvent, SessionId};
pub use gateway::{CommandOutcome, Gateway, GatewayError, GatewayHandle, SendError};
pub use metrics::{LatencySnapshot, MetricsSnapshot};
pub use summary::{describe, describe_outbound};
pub use time::iso_utc;
pub use tokio_util::sync::CancellationToken;
