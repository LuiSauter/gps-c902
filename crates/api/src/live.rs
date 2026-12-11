//! Live updates: the in-process [`LiveHub`] and the `GET /api/ws` WebSocket.
//!
//! Every [`LiveMessage`] published on the hub is sent to every open socket as
//! JSON (`{"type": ..., "data": ...}`). A socket that falls more than the hub
//! capacity behind gets `{"type": "resync"}` (the web refetches its lists) and
//! continues with the newest messages. Viewers receive command texts with the
//! command password masked. The socket re-validates its session every
//! [`SESSION_CHECK`] (closing with `1008` when it ended) and is closed with
//! `1001` when [`LiveHub::shutdown`] is called.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde::Serialize;
use store::{Command, Device, DeviceStatus, Event, Position, Role};
use tokio::sync::{broadcast, watch};

use crate::AppState;
use crate::auth::AuthUser;
use crate::commands::mask_command_text;
use crate::error::ApiError;

/// How often an open socket re-checks its session and pings the client.
pub const SESSION_CHECK: Duration = Duration::from_secs(30);

/// Default hub capacity (messages a socket may fall behind before `resync`).
pub const DEFAULT_LIVE_CAPACITY: usize = 1024;

/// `{"device_id", "online", "last_seen_at"}` of a `device` message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceLive {
    pub device_id: i64,
    pub online: bool,
    pub last_seen_at: Option<DateTime<Utc>>,
}

/// `{"device_id"}` of a `device_deleted` message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DeviceDeleted {
    pub device_id: i64,
}

/// A message of `GET /api/ws` (`docs/api.md`, "Live updates").
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum LiveMessage {
    Position(Position),
    Status(DeviceStatus),
    Event(Event),
    Command(Command),
    Device(DeviceLive),
    /// A device was created, edited or had its profile applied.
    DeviceUpdated(Box<Device>),
    DeviceDeleted(DeviceDeleted),
    /// The client fell behind and must refetch everything.
    Resync,
}

impl LiveMessage {
    /// The message as a viewer may see it (command password masked).
    pub fn for_role(self, role: Role) -> LiveMessage {
        match (role, self) {
            (Role::Viewer, LiveMessage::Command(mut c)) => {
                c.text = mask_command_text(&c.text);
                LiveMessage::Command(c)
            }
            (_, other) => other,
        }
    }
}

/// Broadcast hub of live messages. Cheap to clone; the server pipeline calls
/// [`LiveHub::publish`].
#[derive(Debug, Clone)]
pub struct LiveHub {
    tx: broadcast::Sender<LiveMessage>,
    shutdown: Arc<watch::Sender<bool>>,
}

impl Default for LiveHub {
    fn default() -> Self {
        LiveHub::new(DEFAULT_LIVE_CAPACITY)
    }
}

impl LiveHub {
    /// A hub that buffers up to `capacity` messages per slow receiver.
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(1));
        let (shutdown, _) = watch::channel(false);
        LiveHub {
            tx,
            shutdown: Arc::new(shutdown),
        }
    }

    /// Sends a message to every open socket (no-op without sockets).
    pub fn publish(&self, message: LiveMessage) {
        let _ = self.tx.send(message);
    }

    /// A new receiver of every message published from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<LiveMessage> {
        self.tx.subscribe()
    }

    /// Number of open receivers (sockets).
    pub fn receiver_count(&self) -> usize {
        self.tx.receiver_count()
    }

    /// Closes every open socket with `1001 going away` (server shutdown).
    pub fn shutdown(&self) {
        self.shutdown.send_replace(true);
    }

    fn shutdown_signal(&self) -> watch::Receiver<bool> {
        self.shutdown.subscribe()
    }
}

/// `GET /api/ws`. The session middleware already answered `401` without a
/// session.
pub async fn ws_handler(
    State(state): State<AppState>,
    user: AuthUser,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let upgrade = upgrade.map_err(|e| ApiError::invalid_request(e.body_text()))?;
    let rx = state.live.subscribe();
    let shutdown = state.live.shutdown_signal();
    Ok(upgrade.on_upgrade(move |socket| run_socket(socket, rx, shutdown, user, state)))
}

fn close(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

async fn run_socket(
    mut socket: WebSocket,
    mut rx: broadcast::Receiver<LiveMessage>,
    mut shutdown: watch::Receiver<bool>,
    user: AuthUser,
    state: AppState,
) {
    if *shutdown.borrow_and_update() {
        let _ = socket.send(close(1001, "server shutting down")).await;
        return;
    }
    let role = user.user.role;
    let mut ticker = tokio::time::interval(SESSION_CHECK);
    ticker.tick().await;
    loop {
        tokio::select! {
            received = rx.recv() => {
                let message = match received {
                    Ok(message) => message.for_role(role),
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::debug!(skipped, user = %user.user.username, "live socket lagged; resync");
                        LiveMessage::Resync
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        let _ = socket.send(close(1001, "server shutting down")).await;
                        break;
                    }
                };
                let text = match serde_json::to_string(&message) {
                    Ok(text) => text,
                    Err(e) => {
                        tracing::error!(error = %e, "live message serialization failed");
                        continue;
                    }
                };
                if socket.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            incoming = socket.recv() => match incoming {
                // The client sends nothing; pings are answered by the library.
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    let _ = socket.send(close(1001, "server shutting down")).await;
                    break;
                }
            }
            _ = ticker.tick() => {
                match state.store.session_by_token_hash(&user.token_hash, Utc::now()).await {
                    Ok(Some(_)) => {
                        if socket.send(Message::Ping(Default::default())).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => {
                        let _ = socket.send(close(1008, "session ended")).await;
                        break;
                    }
                    // A database hiccup does not end the stream.
                    Err(e) => tracing::warn!(error = %e, "live socket session check failed"),
                }
            }
        }
    }
}
