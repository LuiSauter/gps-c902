//! Command delivery (T5), the server's [`api::CommandBus`].
//!
//! One worker per device delivers its `pending` commands **in order**, one at a time,
//! whenever the API queues one (`command_created`) or the device logs in (`kick`):
//!
//! 1. `GatewayHandle::send_command` writes the `0x80` frame. The pipeline sees the
//!    outbound frame and marks the command `sent` with its server flag at once
//!    ([`Dispatcher::command_written`]); the worker does the same if the reply wins the
//!    race.
//! 2. The `0x15` (or `0x21`) reply with the same flag completes it as `acknowledged` (or
//!    `failed` when the reply reports an error); no reply within
//!    `FLEET_COMMAND_TIMEOUT_SECS` fails it.
//! 3. Every change is published as a `command` live message. A successful engine cut or
//!    restore creates a `fuel_cut` / `fuel_restore` event; once the last outstanding
//!    profile command is acknowledged the profile is marked applied (`device_updated`).
//!
//! A device that is offline keeps its commands `pending` until it logs in again or they
//! expire (`FLEET_COMMAND_EXPIRY_HOURS`, see [`crate::jobs`]).
//!
//! Engine commands ([`store::ENGINE_COMMAND_KINDS`]) never wait for a later session
//! (odd/tasks/manual-vehicle-control.md, L3.3): the API accepts them only for an online
//! device and gives them `FLEET_COMMAND_TIMEOUT_SECS` to be written. One still `pending`
//! when the device goes offline, logged in again after the request, or when the server
//! (re)starts ends `expired` ([`Dispatcher::expire_engine_commands`],
//! [`expire_undelivered_engine_commands`]) and is never sent.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use api::{LiveHub, LiveMessage};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use gateway::{CancellationToken, CommandOutcome, GatewayHandle, SendError};
use gt06::Imei;
use serde_json::json;
use store::{Command, CommandStatus, ENGINE_COMMAND_KINDS, EventType, NewEvent, Store};
use tokio::sync::Notify;
use tokio_util::task::TaskTracker;

use crate::events::EventSink;

/// Command types that apply a profile setting (`api::profile_commands`).
pub const PROFILE_KINDS: &[&str] = &[
    "set_timer",
    "set_alarm",
    "set_center_numbers",
    "set_v3",
    "set_ext_voltage_report",
    "set_iccid_report",
    "set_jammer",
    "set_timezone",
];

/// `error` of an engine command expired because its device went offline first.
pub const ENGINE_OFFLINE_ERROR: &str = "device went offline before the command was written";

/// `error` of an engine command expired because its device logged in again first.
pub const ENGINE_RECONNECTED_ERROR: &str =
    "device reconnected before the command was written; engine commands are never sent late";

/// `error` of an engine command expired because the server (re)started first.
pub const ENGINE_RESTART_ERROR: &str = "server restarted before the command was written";

fn is_engine(command: &Command) -> bool {
    ENGINE_COMMAND_KINDS.contains(&command.kind.as_str())
}

/// `true` when a device reply reports success. Replies that contain `error`, `fail`,
/// `invalid` or `wrong` (any case) are failures; the firmware's "Already in the state…"
/// replies count as success (the relay is in the requested state).
pub fn reply_ok(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    !["error", "fail", "invalid", "wrong"]
        .iter()
        .any(|w| t.contains(w))
}

/// Flags of a device's recently finished commands kept to recognise late frames.
const DONE_FLAGS: usize = 32;

/// Delivery state of one device.
#[derive(Default)]
struct Flight {
    /// Command being delivered.
    command: Option<i64>,
    /// Server flags of commands already answered or timed out: a late outbound frame
    /// carrying one of them belongs to an earlier command, not to `command`.
    done: std::collections::VecDeque<u32>,
}

enum Delivery {
    /// Final (acknowledged, failed) or skipped: continue with the next command.
    Done,
    /// The device is not connected: wait for the next login.
    Offline,
}

/// Delivers commands to devices. Shared by the API and the pipeline.
pub struct Dispatcher {
    store: Store,
    gateway: GatewayHandle,
    live: LiveHub,
    events: EventSink,
    shutdown: CancellationToken,
    tracker: TaskTracker,
    workers: Mutex<HashMap<i64, Arc<Notify>>>,
    /// Command being delivered per device.
    inflight: Mutex<HashMap<i64, Flight>>,
    reply_timeout_secs: u64,
}

impl Dispatcher {
    /// A dispatcher whose workers stop at `shutdown`.
    pub fn new(
        store: Store,
        gateway: GatewayHandle,
        live: LiveHub,
        events: EventSink,
        reply_timeout_secs: u64,
        shutdown: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Dispatcher {
            store,
            gateway,
            live,
            events,
            shutdown,
            tracker: TaskTracker::new(),
            workers: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
            reply_timeout_secs,
        })
    }

    /// Wakes (or starts) the worker of a device.
    pub fn kick(self: &Arc<Self>, device_id: i64) {
        if self.shutdown.is_cancelled() {
            return;
        }
        let mut workers = self.workers.lock().unwrap_or_else(PoisonError::into_inner);
        let notify = workers.entry(device_id).or_insert_with(|| {
            let notify = Arc::new(Notify::new());
            let this = self.clone();
            let n = notify.clone();
            self.tracker
                .spawn(async move { this.worker(device_id, n).await });
            notify
        });
        notify.notify_one();
    }

    /// Waits for every worker after `shutdown` was cancelled.
    pub async fn stopped(&self) {
        self.tracker.close();
        self.tracker.wait().await;
    }

    /// The pipeline saw the `0x80` frame with `server_flag` go out to the device.
    pub async fn command_written(&self, device_id: i64, server_flag: u32, at: DateTime<Utc>) {
        let id = self
            .inflight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&device_id)
            .filter(|f| !f.done.contains(&server_flag))
            .and_then(|f| f.command);
        if let Some(id) = id {
            self.mark_sent(id, server_flag, at).await;
        }
    }

    fn publish(&self, command: Command) {
        self.live.publish(LiveMessage::Command(command));
    }

    /// Expires the device's `pending` engine commands requested at or before
    /// `requested_until` (they must never reach a later session) and publishes them.
    pub async fn expire_engine_commands(
        &self,
        device_id: i64,
        requested_until: DateTime<Utc>,
        error: &str,
    ) -> store::Result<()> {
        let expired = self
            .store
            .expire_engine_commands(Some(device_id), requested_until, error)
            .await?;
        for command in expired {
            tracing::warn!(command_id = command.id, device_id, kind = %command.kind, error,
                "engine command expired without being sent");
            self.publish(command);
        }
        Ok(())
    }

    async fn mark_sent(&self, id: i64, server_flag: u32, at: DateTime<Utc>) {
        match self.store.mark_command_sent(id, server_flag, at).await {
            Ok(Some(command)) => {
                tracing::info!(command_id = id, server_flag, "command sent");
                self.publish(command);
            }
            Ok(None) => {}
            Err(e) => tracing::error!(command_id = id, error = %e, "marking a command sent failed"),
        }
    }

    async fn worker(self: Arc<Self>, device_id: i64, notify: Arc<Notify>) {
        loop {
            match self.deliver_pending(device_id).await {
                Ok(true) => {}
                Ok(false) => {
                    // The device was deleted.
                    self.workers
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&device_id);
                    return;
                }
                Err(e) => tracing::error!(device_id, error = %e, "command delivery failed"),
            }
            tokio::select! {
                () = self.shutdown.cancelled() => return,
                () = notify.notified() => {}
            }
        }
    }

    /// Delivers pending commands while the device is connected. `Ok(false)` when the
    /// device no longer exists.
    async fn deliver_pending(&self, device_id: i64) -> store::Result<bool> {
        loop {
            if self.shutdown.is_cancelled() {
                return Ok(true);
            }
            let Some(device) = self.store.device(device_id).await? else {
                return Ok(false);
            };
            let Ok(imei) = Imei::new(&device.imei) else {
                return Ok(true);
            };
            if !self.gateway.is_online(&imei) {
                self.expire_engine_commands(device_id, Utc::now(), ENGINE_OFFLINE_ERROR)
                    .await?;
                return Ok(true);
            }
            let Some(command) = self
                .store
                .next_pending_command(device_id, Utc::now())
                .await?
            else {
                return Ok(true);
            };
            if is_engine(&command)
                && device
                    .last_login_at
                    .is_some_and(|login| login > command.requested_at)
            {
                // Requested during an earlier session.
                self.expire_engine_commands(
                    device_id,
                    command.requested_at,
                    ENGINE_RECONNECTED_ERROR,
                )
                .await?;
                continue;
            }
            let engine = is_engine(&command).then_some(command.requested_at);
            match self.deliver(&imei, command).await? {
                Delivery::Done => {}
                Delivery::Offline => {
                    if let Some(requested_at) = engine {
                        self.expire_engine_commands(device_id, requested_at, ENGINE_OFFLINE_ERROR)
                            .await?;
                    }
                    return Ok(true);
                }
            }
        }
    }

    async fn deliver(&self, imei: &Imei, command: Command) -> store::Result<Delivery> {
        let id = command.id;
        let device_id = command.device_id;
        self.inflight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(device_id)
            .or_default()
            .command = Some(id);
        // Fallback `sent_at` when the reply is processed before the outbound frame.
        let started = Utc::now();
        let result = tokio::select! {
            r = self.gateway.send_command(imei, &command.text) => Some(r),
            () = self.shutdown.cancelled() => None,
        };
        {
            let mut inflight = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
            let flight = inflight.entry(device_id).or_default();
            flight.command = None;
            if let Some(Ok(
                CommandOutcome::Replied { server_flag, .. }
                | CommandOutcome::TimedOut { server_flag },
            )) = &result
            {
                flight.done.push_back(*server_flag);
                if flight.done.len() > DONE_FLAGS {
                    flight.done.pop_front();
                }
            }
        }
        let Some(result) = result else {
            return Ok(Delivery::Offline);
        };
        let now = Utc::now();
        match result {
            Ok(CommandOutcome::Replied { server_flag, text }) => {
                self.mark_sent(id, server_flag, started).await;
                let outcome = if reply_ok(&text) {
                    store::CommandOutcome::Acknowledged
                } else {
                    store::CommandOutcome::Failed
                };
                match self
                    .store
                    .complete_command_by_flag(device_id, server_flag, outcome, Some(&text), now)
                    .await?
                {
                    Some(done) => {
                        tracing::info!(command_id = id, status = %done.status, reply = %text,
                            "command replied");
                        self.publish(done.clone());
                        self.after_reply(&done).await?;
                    }
                    None => tracing::warn!(command_id = id, "reply matched no sent command"),
                }
                Ok(Delivery::Done)
            }
            Ok(CommandOutcome::TimedOut { server_flag }) => {
                self.mark_sent(id, server_flag, started).await;
                let error = format!("no reply within {} s", self.reply_timeout_secs);
                if let Some(failed) = self.store.fail_command(id, &error).await? {
                    tracing::warn!(command_id = id, "command timed out");
                    self.publish(failed);
                }
                Ok(Delivery::Done)
            }
            Err(SendError::NotConnected | SendError::SessionClosed) => Ok(Delivery::Offline),
            Err(SendError::Encode(e)) => {
                if let Some(failed) = self.store.fail_command(id, &e.to_string()).await? {
                    self.publish(failed);
                }
                Ok(Delivery::Done)
            }
        }
    }

    /// Effects of an answered command.
    async fn after_reply(&self, command: &Command) -> store::Result<()> {
        if command.status != CommandStatus::Acknowledged {
            return Ok(());
        }
        let reply = command.reply.as_deref().unwrap_or_default();
        let already = reply.to_ascii_lowercase().contains("already");
        let event_type = match command.kind.as_str() {
            "engine_cut" if !already => Some(EventType::FuelCut),
            "engine_restore" if !already => Some(EventType::FuelRestore),
            _ => None,
        };
        if let Some(event_type) = event_type {
            let at = command.replied_at.unwrap_or_else(Utc::now);
            let position = self.store.latest_position(command.device_id).await?;
            let event = NewEvent {
                device_id: command.device_id,
                time: at,
                event_type,
                lat: position.as_ref().map(|p| p.lat),
                lon: position.as_ref().map(|p| p.lon),
                details: json!({
                    "command_id": command.id,
                    "requested_by": command.requested_by,
                    "reply": reply,
                }),
                dedup_key: Some(format!("command:{}", command.id)),
            };
            self.events.emit(&event, position.map(|p| p.id)).await?;
        }
        if PROFILE_KINDS.contains(&command.kind.as_str()) {
            self.profile_progress(command.device_id).await?;
        }
        Ok(())
    }

    /// Marks the profile applied (and publishes `device_updated`) when no profile command
    /// of the device is still pending or sent and the profile did not change since it
    /// was queued.
    async fn profile_progress(&self, device_id: i64) -> store::Result<()> {
        let outstanding = self
            .store
            .list_device_commands(device_id, 100)
            .await?
            .iter()
            .any(|c| {
                PROFILE_KINDS.contains(&c.kind.as_str())
                    && matches!(c.status, CommandStatus::Pending | CommandStatus::Sent)
            });
        if outstanding {
            return Ok(());
        }
        let Some(device) = self.store.device(device_id).await? else {
            return Ok(());
        };
        if device.profile_pending() {
            return Ok(());
        }
        let at = Utc::now().max(device.profile_updated_at);
        self.store.mark_profile_applied(device_id, at).await?;
        if let Some(mut updated) = self.store.device(device_id).await? {
            updated.online = Imei::new(&updated.imei).is_ok_and(|i| self.gateway.is_online(&i));
            tracing::info!(
                device_id,
                "configuration profile acknowledged by the device"
            );
            self.live
                .publish(LiveMessage::DeviceUpdated(Box::new(updated)));
        }
        Ok(())
    }
}

/// The [`api::CommandBus`] the HTTP layer calls for every stored command.
pub struct Bus(pub Arc<Dispatcher>);

#[async_trait]
impl api::CommandBus for Bus {
    async fn command_created(&self, command: &Command) {
        self.0.kick(command.device_id);
    }
}

/// Expires every `pending` engine command at start: it was requested from a previous
/// process and must never be sent late. Returns how many.
pub async fn expire_undelivered_engine_commands(store: &Store) -> store::Result<usize> {
    let expired = store
        .expire_engine_commands(None, Utc::now(), ENGINE_RESTART_ERROR)
        .await?;
    Ok(expired.len())
}

/// Fails commands left `sent` by a previous process (call once at start).
pub async fn fail_interrupted(store: &Store) -> store::Result<usize> {
    let failed = store
        .fail_sent_commands("server restarted before the device replied")
        .await?;
    Ok(failed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_classified() {
        assert!(reply_ok("DYD=Success!"));
        assert!(reply_ok("SETOK: GT06SEL=1,SZCS"));
        assert!(reply_ok("TIMER=OK"));
        assert!(reply_ok(
            "Already in the state of fuel supply cut off,the command is not running!"
        ));
        assert!(!reply_ok("RELAY=ERROR"));
        assert!(!reply_ok("Password wrong!"));
        assert!(!reply_ok("Invalid command"));
    }
}
