//! Gateway configuration and its `FLEET_*` environment variables (`docs/config.md`).

use std::time::Duration;

/// Environment variable: device TCP listen address.
pub const ENV_GT06_ADDR: &str = "FLEET_GT06_ADDR";
/// Environment variable: `host:port` of a second backend that receives a copy of the raw
/// device byte stream (tee mode).
pub const ENV_TEE_ADDR: &str = "FLEET_TEE_ADDR";
/// Environment variable: seconds to wait for a device reply to a command.
pub const ENV_COMMAND_TIMEOUT_SECS: &str = "FLEET_COMMAND_TIMEOUT_SECS";

/// Largest complete GT06 frame on the wire: `79 79`, 2-byte LEN, LEN bytes, `0D 0A`.
pub const MAX_WIRE_FRAME: usize = 4 + gt06::MAX_EXTENDED_LEN + 2;

/// Invalid configuration value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid gateway configuration: {0}")]
pub struct ConfigError(pub String);

/// Gateway settings. [`Default`] matches the documented defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayConfig {
    /// Listen address (`FLEET_GT06_ADDR`, default `0.0.0.0:5023`).
    pub listen_addr: String,
    /// Capacity of the [`GatewayEvent`](crate::GatewayEvent) channel shared by all sessions.
    pub event_capacity: usize,
    /// Events one session may hold while the consumer is slow. While below this limit the
    /// session keeps reading and ACKing; at the limit it stops reading the socket.
    pub max_pending_events: usize,
    /// A connection that sends no byte for this long is closed (default 10 min).
    pub idle_timeout: Duration,
    /// Wait for the `0x15` / `0x21` reply to a command (`FLEET_COMMAND_TIMEOUT_SECS`, default 60 s).
    pub command_timeout: Duration,
    /// A write to the device (ACK or command) that does not finish in this time closes
    /// the connection.
    pub write_timeout: Duration,
    /// Bound on one [`DeviceDirectory`](crate::DeviceDirectory) lookup. On timeout the
    /// device is reported with `known: false`.
    pub directory_timeout: Duration,
    /// Simultaneous connections accepted from one IP address (0 = unlimited, default 20).
    pub max_connections_per_ip: usize,
    /// Largest accepted frame in bytes (start marker to stop bits). Longer frames are
    /// dropped and reported as frame errors.
    pub max_frame_len: usize,
    /// Largest receive buffer per connection (unparsed bytes). Must hold one full frame
    /// plus one read; exceeding it closes the connection.
    pub max_buffer: usize,
    /// Tee mode (`FLEET_TEE_ADDR`): copy every inbound raw byte to this `host:port`.
    pub tee_addr: Option<String>,
    /// On shutdown, how long a closing session may wait to hand its last events to a
    /// slow consumer before dropping them.
    pub shutdown_grace: Duration,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        GatewayConfig {
            listen_addr: "0.0.0.0:5023".into(),
            event_capacity: 4096,
            max_pending_events: 1024,
            idle_timeout: Duration::from_secs(600),
            command_timeout: Duration::from_secs(60),
            write_timeout: Duration::from_secs(10),
            directory_timeout: Duration::from_secs(5),
            max_connections_per_ip: 20,
            max_frame_len: MAX_WIRE_FRAME,
            max_buffer: 16 * 1024,
            tee_addr: None,
            shutdown_grace: Duration::from_secs(2),
        }
    }
}

impl GatewayConfig {
    /// Defaults overridden by `FLEET_GT06_ADDR`, `FLEET_TEE_ADDR` and
    /// `FLEET_COMMAND_TIMEOUT_SECS` from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Like [`from_env`](Self::from_env) with an explicit variable lookup (testable).
    /// Empty values count as unset.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |k: &str| {
            get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let mut cfg = GatewayConfig::default();
        if let Some(addr) = get(ENV_GT06_ADDR) {
            cfg.listen_addr = addr;
        }
        cfg.tee_addr = get(ENV_TEE_ADDR);
        if let Some(secs) = get(ENV_COMMAND_TIMEOUT_SECS) {
            let secs: u64 = secs.parse().map_err(|_| {
                ConfigError(format!(
                    "{ENV_COMMAND_TIMEOUT_SECS} must be a whole number of seconds, got {secs:?}"
                ))
            })?;
            cfg.command_timeout = Duration::from_secs(secs);
        }
        cfg.validate()?;
        Ok(cfg)
    }

    /// Checks sizes and timeouts.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let err = |m: &str| Err(ConfigError(m.into()));
        if self.event_capacity == 0 || self.max_pending_events == 0 {
            return err("event_capacity and max_pending_events must be > 0");
        }
        if [
            self.idle_timeout,
            self.command_timeout,
            self.write_timeout,
            self.directory_timeout,
        ]
        .iter()
        .any(Duration::is_zero)
        {
            return err("timeouts must be > 0");
        }
        if self.max_frame_len < 10 {
            return err("max_frame_len must be at least 10 (the shortest frame)");
        }
        if self.max_buffer < MAX_WIRE_FRAME + 1 {
            return err("max_buffer must hold the largest GT06 frame plus one byte");
        }
        if self.tee_addr.as_deref().is_some_and(str::is_empty) {
            return err("tee_addr must not be empty");
        }
        Ok(())
    }
}
