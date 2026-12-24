//! The processing pipeline: consumes [`GatewayEvent`]s and turns them into stored raw
//! packets, device state, positions, status and events.
//!
//! Events are routed to **one task per IMEI** (plus one for frames that arrive before a
//! login), so a slow device never blocks the others and each device's events stay in
//! order. Idle tasks are reaped. When the gateway stops, the router drops every task's
//! queue and waits until all of them are drained (graceful shutdown).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use api::{AppState, DeviceLive, LiveMessage};
use chrono::{DateTime, Utc};
use gateway::{DisconnectReason, GatewayEvent, SessionId};
use gt06::{Packet, ServerPacket};
use serde_json::json;
use store::{Direction, EventType, NewEvent, NewRawPacket};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::task::TaskTracker;

use crate::directory::{DeviceCache, DeviceInfo};
use crate::dispatcher::{Dispatcher, ENGINE_OFFLINE_ERROR};
use crate::processor::{DeviceProcessor, Shared};

/// Events one device task may hold before the router waits for it.
const DEVICE_QUEUE: usize = 1024;

/// A device task with no queued events for this long ends (it restarts on the next event).
const IDLE_REAP: Duration = Duration::from_secs(600);

/// Pipeline counters for `/metrics`.
#[derive(Debug, Default)]
pub struct PipelineMetrics {
    /// Events waiting in device queues.
    pub queue_depth: AtomicI64,
    /// Events processed.
    pub processed: AtomicU64,
    /// Events whose processing failed (database errors).
    pub errors: AtomicU64,
    /// Device tasks alive.
    pub device_tasks: AtomicI64,
}

/// `SystemTime` as UTC truncated to microseconds (the database precision), so the same
/// instant is identical in `raw_packets` and in the rows derived from it (reprocess).
pub fn utc(t: SystemTime) -> DateTime<Utc> {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let micros = i64::try_from(d.as_micros()).unwrap_or(i64::MAX);
    DateTime::from_timestamp_micros(micros).unwrap_or_default()
}

/// Everything a device task needs.
pub struct Context {
    /// API state (store, live hub, `queue_profile`).
    pub state: AppState,
    /// Registered devices.
    pub cache: DeviceCache,
    /// Command delivery.
    pub dispatcher: Arc<Dispatcher>,
    /// Decoding path.
    pub shared: Shared,
    /// Counters.
    pub metrics: Arc<PipelineMetrics>,
}

struct Worker {
    tx: mpsc::Sender<GatewayEvent>,
    pending: Arc<AtomicUsize>,
    last_event: Instant,
}

fn event_imei(event: &GatewayEvent) -> Option<&gt06::Imei> {
    match event {
        GatewayEvent::Connected { imei, .. } | GatewayEvent::Disconnected { imei, .. } => {
            Some(imei)
        }
        GatewayEvent::Packet { imei, .. }
        | GatewayEvent::RawOut { imei, .. }
        | GatewayEvent::FrameError { imei, .. } => imei.as_ref(),
    }
}

/// Consumes the gateway stream until it ends, then drains every device task.
pub async fn run(ctx: Arc<Context>, mut events: mpsc::Receiver<GatewayEvent>) {
    let tracker = TaskTracker::new();
    let mut workers: HashMap<String, Worker> = HashMap::new();
    let mut reap = tokio::time::interval(Duration::from_secs(60));
    reap.tick().await;
    loop {
        let event = tokio::select! {
            event = events.recv() => match event {
                Some(event) => event,
                None => break,
            },
            _ = reap.tick() => {
                workers.retain(|_, w| {
                    w.pending.load(Relaxed) > 0 || w.last_event.elapsed() < IDLE_REAP
                });
                continue;
            }
        };
        let key = event_imei(&event).map_or_else(String::new, |i| i.as_str().to_owned());
        let worker = workers.entry(key.clone()).or_insert_with(|| {
            let (tx, rx) = mpsc::channel(DEVICE_QUEUE);
            let pending = Arc::new(AtomicUsize::new(0));
            tracker.spawn(device_task(ctx.clone(), key, rx, pending.clone()));
            Worker {
                tx,
                pending,
                last_event: Instant::now(),
            }
        });
        worker.last_event = Instant::now();
        worker.pending.fetch_add(1, Relaxed);
        ctx.metrics.queue_depth.fetch_add(1, Relaxed);
        if worker.tx.send(event).await.is_err() {
            worker.pending.fetch_sub(1, Relaxed);
            ctx.metrics.queue_depth.fetch_sub(1, Relaxed);
        }
    }
    drop(workers);
    tracker.close();
    tracker.wait().await;
    tracing::info!("pipeline drained");
}

/// Per-device state of a task.
struct DeviceTask {
    imei: String,
    session: Option<SessionId>,
    /// This task put the IMEI in the quarantine (cleared once it is registered).
    quarantined: bool,
    processor: Option<(i64, DeviceProcessor)>,
}

async fn device_task(
    ctx: Arc<Context>,
    imei: String,
    mut rx: mpsc::Receiver<GatewayEvent>,
    pending: Arc<AtomicUsize>,
) {
    ctx.metrics.device_tasks.fetch_add(1, Relaxed);
    let mut task = DeviceTask {
        imei,
        session: None,
        quarantined: false,
        processor: None,
    };
    while let Some(event) = rx.recv().await {
        if let Err(e) = handle(&ctx, &mut task, event).await {
            ctx.metrics.errors.fetch_add(1, Relaxed);
            tracing::error!(imei = %task.imei, error = %e, "pipeline: event processing failed");
        }
        pending.fetch_sub(1, Relaxed);
        ctx.metrics.queue_depth.fetch_sub(1, Relaxed);
        ctx.metrics.processed.fetch_add(1, Relaxed);
    }
    ctx.metrics.device_tasks.fetch_sub(1, Relaxed);
}

async fn processor<'a>(
    ctx: &Context,
    task: &'a mut DeviceTask,
    device_id: i64,
) -> store::Result<&'a mut DeviceProcessor> {
    if task
        .processor
        .as_ref()
        .is_none_or(|(id, _)| *id != device_id)
    {
        let config = ctx.shared.settings.get();
        let p = DeviceProcessor::restore(&ctx.shared.store, device_id, &config).await?;
        task.processor = Some((device_id, p));
    }
    match &mut task.processor {
        Some((_, p)) => Ok(p),
        None => unreachable!("processor was just set"),
    }
}

async fn raw(
    ctx: &Context,
    imei: Option<&gt06::Imei>,
    at: DateTime<Utc>,
    remote: std::net::SocketAddr,
    direction: Direction,
    bytes: Vec<u8>,
    error: Option<String>,
) -> store::Result<i64> {
    ctx.shared
        .store
        .insert_raw_packet(&NewRawPacket {
            imei: imei.map(|i| i.as_str().to_owned()),
            received_at: at,
            remote_addr: Some(remote.to_string()),
            direction,
            decoded: error.is_none(),
            error,
            bytes,
        })
        .await
}

fn publish_device(ctx: &Context, device_id: i64, online: bool, last_seen_at: DateTime<Utc>) {
    ctx.state.live.publish(LiveMessage::Device(DeviceLive {
        device_id,
        online,
        last_seen_at: Some(last_seen_at),
    }));
}

async fn handle(ctx: &Context, task: &mut DeviceTask, event: GatewayEvent) -> anyhow::Result<()> {
    let store = &ctx.shared.store;
    match event {
        GatewayEvent::Connected {
            session,
            imei,
            remote_addr,
            at,
            known,
        } => {
            task.session = Some(session);
            let at = utc(at);
            let Some(device) = ctx.cache.lookup(imei.as_str()).await else {
                tracing::warn!(%imei, %remote_addr, known, "unknown IMEI logged in; quarantined");
                return Ok(());
            };
            tracing::info!(%imei, %remote_addr, device_id = device.id, "device online");
            store.record_device_login(device.id, at).await?;
            processor(ctx, task, device.id).await?;
            publish_device(ctx, device.id, true, at);
            if let Some(full) = store.device(device.id).await?
                && full.profile_pending()
            {
                // First login (or a profile changed while offline): send the whole profile.
                match api::queue_profile(&ctx.state, &full, "system").await {
                    Ok(commands) => tracing::info!(
                        device_id = device.id,
                        commands = commands.len(),
                        "configuration profile queued"
                    ),
                    Err(e) => tracing::error!(device_id = device.id, error = %e.message,
                        "queueing the configuration profile failed"),
                }
            }
            ctx.dispatcher.kick(device.id);
        }
        GatewayEvent::Packet {
            imei,
            remote_addr,
            received_at,
            raw: bytes,
            serial,
            packet,
            ..
        } => {
            let at = utc(received_at);
            let error = packet.as_ref().err().cloned();
            let raw_id = raw(
                ctx,
                imei.as_ref(),
                at,
                remote_addr,
                Direction::In,
                bytes,
                error,
            )
            .await?;
            let Some(imei) = imei else { return Ok(()) };
            let Some(device) = ctx.cache.lookup(imei.as_str()).await else {
                store
                    .quarantine_unregistered_packet(
                        imei.as_str(),
                        Some(&remote_addr.to_string()),
                        at,
                    )
                    .await?;
                task.quarantined = true;
                return Ok(());
            };
            if task.quarantined {
                // Registered while connected: a packet processed during the registration
                // may have re-created the quarantine entry.
                store.delete_quarantine(imei.as_str()).await?;
                task.quarantined = false;
            }
            store.touch_device(device.id, at).await?;
            let Ok(packet) = packet else { return Ok(()) };
            if matches!(packet, Packet::Login { .. }) {
                return Ok(());
            }
            let shared = &ctx.shared;
            let p = processor(ctx, task, device.id).await?;
            let outcome = p.process(shared, &device, &packet, at, serial).await?;
            if let Some(note) = &outcome.note {
                store
                    .set_raw_packet_result(raw_id, true, Some(note))
                    .await?;
            }
            if outcome.device_changed {
                publish_updated(ctx, &device).await?;
            }
        }
        GatewayEvent::RawOut {
            imei,
            remote_addr,
            at,
            raw: bytes,
        } => {
            let at = utc(at);
            let command = command_flag(&bytes);
            raw(
                ctx,
                imei.as_ref(),
                at,
                remote_addr,
                Direction::Out,
                bytes,
                None,
            )
            .await?;
            if let (Some(flag), Some(imei)) = (command, imei)
                && let Some(device) = ctx.cache.cached(imei.as_str())
            {
                ctx.dispatcher.command_written(device.id, flag, at).await;
            }
        }
        GatewayEvent::Disconnected {
            session,
            imei,
            at,
            reason,
            ..
        } => {
            let stale = reason == DisconnectReason::Replaced
                || task.session.is_some_and(|current| current != session);
            if !stale {
                task.session = None;
            }
            let at = utc(at);
            let Some(device) = ctx.cache.lookup(imei.as_str()).await else {
                return Ok(());
            };
            // Engine commands requested while this session was up never wait for the next
            // one, whatever ended it (manual-vehicle-control L3.3).
            ctx.dispatcher
                .expire_engine_commands(device.id, at, ENGINE_OFFLINE_ERROR)
                .await?;
            if stale {
                return Ok(());
            }
            tracing::info!(%imei, device_id = device.id, %reason, "device offline");
            store.set_device_online(device.id, false, at).await?;
            let last_seen = store
                .device(device.id)
                .await?
                .and_then(|d| d.last_seen_at)
                .unwrap_or(at);
            publish_device(ctx, device.id, false, last_seen);
            if reason != DisconnectReason::Shutdown {
                let event = NewEvent {
                    device_id: device.id,
                    time: at,
                    event_type: EventType::DeviceOffline,
                    lat: None,
                    lon: None,
                    details: json!({"reason": reason.to_string()}),
                    dedup_key: Some(format!(
                        "{}:device_offline:{session}:{}",
                        device.id,
                        at.timestamp()
                    )),
                };
                ctx.shared.events.emit(&event, None).await?;
            }
        }
        GatewayEvent::FrameError {
            imei,
            remote_addr,
            at,
            raw: bytes,
            error,
        } => {
            raw(
                ctx,
                imei.as_ref(),
                utc(at),
                remote_addr,
                Direction::In,
                bytes,
                Some(error),
            )
            .await?;
        }
    }
    Ok(())
}

/// Server flag of a `0x80` command frame.
fn command_flag(bytes: &[u8]) -> Option<u32> {
    let (frame, _) = gt06::split_frame(bytes).ok()??;
    match ServerPacket::decode(&frame).ok()? {
        ServerPacket::Command { server_flag, .. } => Some(server_flag),
        _ => None,
    }
}

/// Publishes `device_updated` with the current device.
pub async fn publish_updated(ctx: &Context, device: &DeviceInfo) -> store::Result<()> {
    if let Some(full) = ctx.shared.store.device(device.id).await? {
        ctx.state
            .live
            .publish(LiveMessage::DeviceUpdated(Box::new(api::present_device(
                &ctx.state, full,
            ))));
    }
    Ok(())
}
