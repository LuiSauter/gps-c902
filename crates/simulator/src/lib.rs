//! Emulates dimax C902 trackers over TCP with the `gt06` encoders.
//!
//! Each simulated device logs in (and waits up to `ack_timeout` for the ACK, reconnecting
//! with exponential backoff otherwise), sends V3 (`0x22`) positions along a scripted route
//! (default: a loop in La Paz, Bolivia), heartbeats with ACK supervision, toggles ACC,
//! answers `0x80` commands with `0x15` replies and reflects the fuel cut in heartbeat bit 7.
//! Scenarios add scripted alarms ([`Scenario::Alarms`]) or coverage gaps with buffered
//! re-upload ([`Scenario::Offline`]). [`Scenario::Fleet`] runs the 10 vehicles of
//! [`fleet::VEHICLES`] in Santa Cruz de la Sierra (local tooling only).
#![warn(missing_docs)]

mod device;
pub mod fleet;
mod route;
mod santa_cruz_routes;

use std::time::Duration;

use gt06::Imei;
use tokio::task::JoinHandle;

pub use route::{Route, RoutePoint};

/// Simulator errors.
#[derive(Debug, thiserror::Error)]
pub enum SimError {
    /// Invalid configuration.
    #[error("invalid configuration: {0}")]
    Config(String),
    /// Socket error.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    /// No ACK from the server within the timeout.
    #[error("no ACK for protocol {0:#04x} within the timeout")]
    AckTimeout(u8),
    /// The server closed the connection.
    #[error("server closed the connection")]
    Closed,
    /// Packet could not be encoded.
    #[error("encode: {0}")]
    Encode(#[from] gt06::EncodeError),
}

/// What the devices do besides normal driving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Scenario {
    /// Positions, heartbeats, ACC on/off cycles, command replies.
    #[default]
    Normal,
    /// Normal plus a cycle of SOS → power cut → vibration alarms (`0x16`).
    Alarms,
    /// Normal plus periodic coverage gaps: the device disconnects, buffers positions and
    /// re-uploads them with `reupload = true` after logging in again.
    Offline,
    /// The 10 vehicles of [`fleet::VEHICLES`] driving in Santa Cruz de la Sierra, one
    /// behavior each (speeding, harsh driving, idling, delivery stops, long driving, 5,000 km
    /// odometer, coverage gaps, parked). Ignores `devices` and `imei_base`.
    Fleet,
}

impl Scenario {
    /// Default position interval: 5 s (the C902 minimum) for [`Scenario::Fleet`], 10 s
    /// otherwise.
    pub fn default_interval(self) -> Duration {
        match self {
            Scenario::Fleet => Duration::from_secs(5),
            Scenario::Normal | Scenario::Alarms | Scenario::Offline => Duration::from_secs(10),
        }
    }
}

/// Scenario timing, in position ticks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tuning {
    /// Ticks driving with ACC on.
    pub acc_on_ticks: u32,
    /// Ticks parked with ACC off.
    pub acc_off_ticks: u32,
    /// [`Scenario::Alarms`]: one alarm every this many ticks.
    pub alarm_every_ticks: u32,
    /// [`Scenario::Offline`]: live points sent per connection before a gap.
    pub online_ticks: u32,
    /// [`Scenario::Offline`]: points buffered during a gap.
    pub offline_ticks: u32,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            acc_on_ticks: 30,
            acc_off_ticks: 6,
            alarm_every_ticks: 10,
            online_ticks: 12,
            offline_ticks: 6,
        }
    }
}

/// Fleet configuration.
#[derive(Debug, Clone)]
pub struct SimConfig {
    /// Server host name or IP.
    pub host: String,
    /// Server TCP port.
    pub port: u16,
    /// Number of devices.
    pub devices: u32,
    /// IMEI of device 0; device `i` uses `imei_base + i` (15 digits).
    pub imei_base: u64,
    /// Position interval.
    pub interval: Duration,
    /// Heartbeat interval.
    pub heartbeat: Duration,
    /// Scenario.
    pub scenario: Scenario,
    /// Scenario timing.
    pub tuning: Tuning,
    /// Login/heartbeat ACK timeout (the real device waits 5 s).
    pub ack_timeout: Duration,
    /// First reconnect delay.
    pub backoff_initial: Duration,
    /// Maximum reconnect delay.
    pub backoff_max: Duration,
    /// Route every device follows (each starts at a different offset).
    pub route: Route,
}

impl Default for SimConfig {
    fn default() -> Self {
        SimConfig {
            host: "127.0.0.1".into(),
            port: 5023,
            devices: 1,
            imei_base: 860_000_000_000_000,
            interval: Duration::from_secs(10),
            heartbeat: Duration::from_secs(180),
            scenario: Scenario::Normal,
            tuning: Tuning::default(),
            ack_timeout: Duration::from_secs(5),
            backoff_initial: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            route: Route::la_paz(),
        }
    }
}

const MAX_IMEI: u64 = 999_999_999_999_999;

impl SimConfig {
    /// Checks device count, IMEI range and intervals.
    pub fn validate(&self) -> Result<(), SimError> {
        if self.devices == 0 {
            return Err(SimError::Config("devices must be at least 1".into()));
        }
        let last = self
            .imei_base
            .checked_add(u64::from(self.devices) - 1)
            .filter(|l| *l <= MAX_IMEI);
        if last.is_none() {
            return Err(SimError::Config(format!(
                "imei_base {} + {} devices exceeds 15 digits",
                self.imei_base, self.devices
            )));
        }
        if self.interval.is_zero() || self.heartbeat.is_zero() || self.ack_timeout.is_zero() {
            return Err(SimError::Config(
                "interval, heartbeat and ack_timeout must be > 0".into(),
            ));
        }
        if self.scenario == Scenario::Offline
            && (self.tuning.online_ticks == 0 || self.tuning.offline_ticks == 0)
        {
            return Err(SimError::Config(
                "offline scenario needs online_ticks and offline_ticks > 0".into(),
            ));
        }
        Ok(())
    }

    /// IMEI of device `index`.
    pub fn imei(&self, index: u32) -> Result<Imei, SimError> {
        let n = self.imei_base + u64::from(index);
        Imei::new(&format!("{n:015}")).map_err(|e| SimError::Config(e.to_string()))
    }
}

/// Validates the configuration and spawns one tokio task per device. The tasks run until
/// aborted. Must be called inside a tokio runtime.
pub fn spawn(cfg: SimConfig) -> Result<Vec<JoinHandle<()>>, SimError> {
    cfg.validate()?;
    let cfg = std::sync::Arc::new(cfg);
    if cfg.scenario == Scenario::Fleet {
        let report_secs = fleet::report_secs(cfg.interval);
        // The first tick (immediately) reports the interval that ends now, never the future.
        let start = device::now_unix() - i64::from(report_secs);
        return fleet::VEHICLES
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let imei = Imei::new(v.imei).map_err(|e| SimError::Config(e.to_string()))?;
                let seed = v.imei.parse::<u64>().unwrap_or(1);
                let sim = fleet::VehicleSim::new(i, seed, report_secs, start)?;
                let index = u32::try_from(i).unwrap_or(u32::MAX);
                let dev = device::Device::new(cfg.clone(), index, imei).with_fleet(sim);
                Ok(tokio::spawn(dev.run()))
            })
            .collect();
    }
    (0..cfg.devices)
        .map(|i| {
            let dev = device::Device::new(cfg.clone(), i, cfg.imei(i)?);
            Ok(tokio::spawn(dev.run()))
        })
        .collect()
}

/// Spawns the fleet and waits for it (forever, unless a task panics).
pub async fn run(cfg: SimConfig) -> Result<(), SimError> {
    for handle in spawn(cfg)? {
        if let Err(e) = handle.await {
            tracing::error!("device task failed: {e}");
        }
    }
    Ok(())
}
