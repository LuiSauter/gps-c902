//! Listener, accept loop and the cloneable [`GatewayHandle`].

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gt06::Imei;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tracing::{info, warn};

use crate::config::{ConfigError, GatewayConfig};
use crate::directory::{DeviceDirectory, DynDirectory};
use crate::event::{DisconnectReason, GatewayEvent};
use crate::metrics::{Metrics, MetricsSnapshot, inc};
use crate::registry::{Registry, SessionCmd};
use crate::session;

/// Gateway start-up errors.
#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    /// Invalid configuration.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Socket or file error.
    #[error("i/o: {0}")]
    Io(#[from] io::Error),
}

/// Result of [`GatewayHandle::send_command`] once the command was written to the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    /// The device answered with a `0x15` or `0x21` carrying the same server flag.
    Replied {
        /// Server flag of the command.
        server_flag: u32,
        /// Reply text, e.g. `DYD=Success!`.
        text: String,
    },
    /// No reply within the command timeout. The command was delivered to the socket;
    /// whether the device executed it is unknown.
    TimedOut {
        /// Server flag of the command.
        server_flag: u32,
    },
}

/// Why a command was not delivered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// No live session for this IMEI.
    #[error("device not connected")]
    NotConnected,
    /// The session closed before the command was written.
    #[error("session closed before the command was written")]
    SessionClosed,
    /// The text does not fit a `0x80` frame.
    #[error("command cannot be encoded: {0}")]
    Encode(#[from] gt06::EncodeError),
}

pub(crate) struct Shared {
    pub(crate) cfg: GatewayConfig,
    pub(crate) directory: Arc<dyn DynDirectory>,
    pub(crate) registry: Registry,
    pub(crate) metrics: Metrics,
    per_ip: Mutex<HashMap<IpAddr, usize>>,
}

/// Holds one slot of the per-IP connection limit; released on drop.
pub(crate) struct IpSlot {
    shared: Arc<Shared>,
    ip: IpAddr,
}

impl Shared {
    fn acquire_ip(self: &Arc<Self>, ip: IpAddr) -> Option<IpSlot> {
        let mut map = self.per_ip.lock().unwrap_or_else(PoisonError::into_inner);
        let n = map.entry(ip).or_insert(0);
        let limit = self.cfg.max_connections_per_ip;
        if limit != 0 && *n >= limit {
            return None;
        }
        *n += 1;
        Some(IpSlot {
            shared: self.clone(),
            ip,
        })
    }
}

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut map = self
            .shared
            .per_ip
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = map.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&self.ip);
            }
        }
    }
}

/// The GT06 device gateway: a bound TCP listener plus its configuration.
///
/// ```no_run
/// # async fn demo() -> Result<(), gateway::GatewayError> {
/// use gateway::{AllowAll, CancellationToken, Gateway, GatewayConfig};
///
/// let (gw, mut events) = Gateway::bind(GatewayConfig::from_env()?, AllowAll).await?;
/// let handle = gw.handle();
/// let shutdown = CancellationToken::new();
/// tokio::spawn(gw.run(shutdown.clone()));
/// while let Some(event) = events.recv().await {
///     // store raw packets, update device state, ...
/// #   let _ = (&event, &handle);
/// }
/// # Ok(()) }
/// ```
///
/// # ACKs and backpressure
///
/// Each connection runs in its own task. Login (`0x01`), heartbeat (`0x13`), alarm
/// (`0x16`, `0x26`) and information transfer (`0x94`) frames are ACKed as soon as the
/// bytes that carry them are decoded, before any event is queued for the consumer, and
/// for any IMEI (known or not, logged in or not). The directory lookup runs after the
/// login ACK.
///
/// Events go to a bounded channel ([`GatewayConfig::event_capacity`]). When it is full,
/// each session keeps its events in a local queue and **keeps reading and ACKing** until
/// that queue holds [`GatewayConfig::max_pending_events`]; only then does it stop reading
/// the socket (TCP backpressure), so the next packet waits and, if the consumer stays
/// stalled long enough, the device's heartbeat ACK timer eventually expires. ACKs already
/// sent are never affected. No event is dropped while the receiver is alive, except the
/// last events of sessions that close during shutdown when the consumer does not read
/// them within [`GatewayConfig::shutdown_grace`].
pub struct Gateway {
    listener: TcpListener,
    shared: Arc<Shared>,
    events: mpsc::Sender<GatewayEvent>,
}

impl Gateway {
    /// Validates `cfg`, binds `cfg.listen_addr` and returns the gateway with the receiving
    /// end of its event stream. The stream ends after [`run`](Self::run) has returned and
    /// every session has delivered its last event.
    pub async fn bind<D: DeviceDirectory>(
        cfg: GatewayConfig,
        directory: D,
    ) -> Result<(Gateway, mpsc::Receiver<GatewayEvent>), GatewayError> {
        cfg.validate()?;
        let listener = TcpListener::bind(cfg.listen_addr.as_str()).await?;
        let (events, rx) = mpsc::channel(cfg.event_capacity);
        let shared = Arc::new(Shared {
            cfg,
            directory: Arc::new(directory),
            registry: Registry::new(),
            metrics: Metrics::default(),
            per_ip: Mutex::new(HashMap::new()),
        });
        Ok((
            Gateway {
                listener,
                shared,
                events,
            },
            rx,
        ))
    }

    /// The bound address (useful with port 0).
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// A handle for commands, online state and metrics. Usable before and after `run`.
    pub fn handle(&self) -> GatewayHandle {
        GatewayHandle {
            shared: self.shared.clone(),
        }
    }

    /// Accepts connections until `shutdown` is cancelled, then closes every session and
    /// returns once all session tasks have finished.
    pub async fn run(self, shutdown: CancellationToken) {
        let Gateway {
            listener,
            shared,
            events,
        } = self;
        let tracker = TaskTracker::new();
        info!(addr = ?listener.local_addr().ok(), "gateway listening");
        loop {
            let accepted = tokio::select! {
                () = shutdown.cancelled() => break,
                r = listener.accept() => r,
            };
            match accepted {
                Ok((stream, remote)) => {
                    let Some(slot) = shared.acquire_ip(remote.ip()) else {
                        inc(&shared.metrics.connections_rejected);
                        warn!(%remote, limit = shared.cfg.max_connections_per_ip,
                            "per-IP connection limit reached; connection refused");
                        drop(stream);
                        continue;
                    };
                    inc(&shared.metrics.connections_accepted);
                    tracker.spawn(session::serve(
                        shared.clone(),
                        events.clone(),
                        stream,
                        remote,
                        slot,
                        shutdown.clone(),
                    ));
                }
                Err(e) => {
                    // Typically EMFILE: back off instead of spinning.
                    warn!("accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
        drop(listener);
        drop(events);
        tracker.close();
        tracker.wait().await;
        info!("gateway stopped");
    }
}

/// Cloneable access to a running gateway.
#[derive(Clone)]
pub struct GatewayHandle {
    shared: Arc<Shared>,
}

impl GatewayHandle {
    /// Sends `text` (e.g. `DYD,000000#`) as a `0x80` command with a fresh server flag and
    /// waits up to the configured command timeout for the matching `0x15` / `0x21` reply.
    pub async fn send_command(&self, imei: &Imei, text: &str) -> Result<CommandOutcome, SendError> {
        self.send_command_with_timeout(imei, text, self.shared.cfg.command_timeout)
            .await
    }

    /// [`send_command`](Self::send_command) with an explicit reply timeout.
    pub async fn send_command_with_timeout(
        &self,
        imei: &Imei,
        text: &str,
        reply_timeout: Duration,
    ) -> Result<CommandOutcome, SendError> {
        let reg = &self.shared.registry;
        let entry = reg.get(imei).ok_or(SendError::NotConnected)?;
        let server_flag = reg.next_flag();
        // Validate before queueing; the session re-encodes with its own serial.
        gt06::command(server_flag, text, 0)?;
        let reply = reg.add_waiter(server_flag, imei.clone());
        let (written_tx, written_rx) = tokio::sync::oneshot::channel();
        let cmd = SessionCmd::Command {
            server_flag,
            text: text.to_string(),
            written: written_tx,
        };
        if entry.cmd_tx.send(cmd).await.is_err() || written_rx.await != Ok(true) {
            reg.remove_waiter(server_flag);
            return Err(SendError::SessionClosed);
        }
        inc(&self.shared.metrics.commands_sent);
        match timeout(reply_timeout, reply).await {
            Ok(Ok(text)) => {
                inc(&self.shared.metrics.commands_replied);
                Ok(CommandOutcome::Replied { server_flag, text })
            }
            _ => {
                reg.remove_waiter(server_flag);
                inc(&self.shared.metrics.commands_timed_out);
                warn!(%imei, server_flag, "command reply timed out");
                Ok(CommandOutcome::TimedOut { server_flag })
            }
        }
    }

    /// `true` if a logged-in session exists for `imei`.
    pub fn is_online(&self, imei: &Imei) -> bool {
        self.shared.registry.get(imei).is_some()
    }

    /// Logged-in sessions.
    pub fn online_count(&self) -> usize {
        self.shared.registry.len()
    }

    /// Closes the session of `imei` (reason [`DisconnectReason::Kicked`]). `false` if the
    /// device was not connected.
    pub fn disconnect(&self, imei: &Imei) -> bool {
        match self.shared.registry.get(imei) {
            Some(entry) => {
                entry.close(DisconnectReason::Kicked);
                true
            }
            None => false,
        }
    }

    /// Current counters.
    pub fn metrics(&self) -> MetricsSnapshot {
        self.shared.metrics.snapshot(self.shared.registry.len())
    }
}
