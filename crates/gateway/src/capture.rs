//! Capture mode (task T1, `fleet-server capture`): ACK every device and log every frame,
//! no database.
//!
//! Line format, one line per frame in each direction:
//!
//! ```text
//! <UTC ISO time> <remote addr> <in|out> <IMEI or -> <hex> <decoded summary>
//! 2026-12-11T14:03:22.123Z 203.0.113.7:40211 in 353413532150362 78780D01…0D0A LOGIN imei=353413532150362
//! 2026-12-11T14:03:22.124Z 203.0.113.7:40211 out 353413532150362 787805010002EB470D0A ACK proto=0x01 serial=2
//! ```
//!
//! Bytes that do not form a valid frame are logged as `in` lines whose summary starts
//! with `ERROR`. Connections and disconnections go to the `tracing` log only.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::PathBuf;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::config::GatewayConfig;
use crate::directory::AllowAll;
use crate::event::GatewayEvent;
use crate::gateway::{Gateway, GatewayError};
use crate::summary::{describe, describe_outbound, hex};
use crate::time::iso_utc;

/// A bound capture-mode gateway.
pub struct Capture {
    gateway: Gateway,
    events: mpsc::Receiver<GatewayEvent>,
    out: Option<File>,
}

/// The capture line for an event, or `None` for connection events.
pub fn capture_line(event: &GatewayEvent) -> Option<String> {
    let imei = |i: &Option<gt06::Imei>| i.as_ref().map_or("-".to_string(), |i| i.to_string());
    let line = match event {
        GatewayEvent::Packet {
            imei: i,
            remote_addr,
            received_at,
            raw,
            proto,
            packet,
            ..
        } => {
            let summary = match packet {
                Ok(p) => describe(p),
                Err(e) => format!("DECODE-ERROR proto={proto:#04x} {e}"),
            };
            format!(
                "{} {remote_addr} in {} {} {summary}",
                iso_utc(*received_at),
                imei(i),
                hex(raw)
            )
        }
        GatewayEvent::RawOut {
            imei: i,
            remote_addr,
            at,
            raw,
        } => format!(
            "{} {remote_addr} out {} {} {}",
            iso_utc(*at),
            imei(i),
            hex(raw),
            describe_outbound(raw)
        ),
        GatewayEvent::FrameError {
            imei: i,
            remote_addr,
            at,
            raw,
            error,
        } => format!(
            "{} {remote_addr} in {} {} ERROR {error}",
            iso_utc(*at),
            imei(i),
            hex(raw)
        ),
        GatewayEvent::Connected { .. } | GatewayEvent::Disconnected { .. } => return None,
    };
    Some(line)
}

impl Capture {
    /// Binds `addr` with the default gateway limits and opens `out` for appending.
    pub async fn bind(addr: &str, out: Option<PathBuf>) -> Result<Self, GatewayError> {
        let cfg = GatewayConfig {
            listen_addr: addr.to_string(),
            ..GatewayConfig::default()
        };
        Self::bind_with(cfg, out).await
    }

    /// Like [`bind`](Self::bind) with explicit settings (`tee_addr` works here too).
    pub async fn bind_with(cfg: GatewayConfig, out: Option<PathBuf>) -> Result<Self, GatewayError> {
        let out = match out {
            Some(path) => Some(OpenOptions::new().create(true).append(true).open(path)?),
            None => None,
        };
        let (gateway, events) = Gateway::bind(cfg, AllowAll).await?;
        Ok(Capture {
            gateway,
            events,
            out,
        })
    }

    /// Bound address.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.gateway.local_addr()
    }

    /// Serves devices and writes capture lines to stdout and the file until `shutdown`;
    /// returns after the last line is written.
    pub async fn run(self, shutdown: CancellationToken) -> Result<(), GatewayError> {
        let Capture {
            gateway,
            mut events,
            mut out,
        } = self;
        info!(addr = ?gateway.local_addr().ok(), "capture mode: ACKing every IMEI, no database");
        let server = tokio::spawn(gateway.run(shutdown));
        let stdout = io::stdout();
        while let Some(event) = events.recv().await {
            match &event {
                GatewayEvent::Connected {
                    imei, remote_addr, ..
                } => {
                    info!(%imei, %remote_addr, "device logged in");
                }
                GatewayEvent::Disconnected { imei, reason, .. } => {
                    info!(%imei, %reason, "device disconnected");
                }
                _ => {}
            }
            let Some(line) = capture_line(&event) else {
                continue;
            };
            writeln!(stdout.lock(), "{line}")?;
            if let Some(f) = out.as_mut() {
                writeln!(f, "{line}")?;
                f.flush()?;
            }
        }
        let _ = server.await;
        Ok(())
    }
}

/// `fleet-server capture`: binds `addr` (e.g. `0.0.0.0:5023`), ACKs login, heartbeat,
/// alarm and `0x94` for any IMEI, and writes one line per frame to stdout and `out`
/// until `shutdown` is cancelled.
pub async fn run_capture(
    addr: &str,
    out: Option<PathBuf>,
    shutdown: CancellationToken,
) -> Result<(), GatewayError> {
    Capture::bind(addr, out).await?.run(shutdown).await
}
