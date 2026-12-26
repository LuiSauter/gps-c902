//! The decoding path shared by the live pipeline and `reprocess`: one decoded packet of a
//! registered device → positions, status and events.
//!
//! Positions and status are written with the store upserts (keyed by device time + serial
//! and device time + alarm code), so replaying raw packets rewrites decoded fields without
//! duplicates. Events carry deterministic de-duplication keys, so a replay keeps existing
//! events (and their acknowledgements) and only adds missing ones.
//!
//! Live mode additionally publishes on the live hub, persists geofence state and queues
//! reverse geocoding; it runs rules only for positions it stored for the first time.
//!
//! Navigation events (harsh driving, trips, idling, continuous driving, maintenance) come
//! from [`rules::NavigationTracker`] with the fleet-wide thresholds of the settings
//! ([`RuleSettings`]); their keys are derived from the fixes, so replays never repeat them.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use api::{LiveHub, LiveMessage};
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use gateway::CancellationToken;
use gt06::{AlarmCode, GpsInfo, InfoTransfer, Lbs, Packet, TerminalInfo};
use rules::{
    AlarmDeduper, Candidate, Dedup, GeofenceTracker, LowVoltageMonitor, NavFix, NavigationConfig,
    NavigationTracker, OverspeedConfig, OverspeedTracker, PlausibilityConfig, PlausibilityFilter,
    SpeedSample, Verdict, VoltageConfig,
};
use serde_json::json;
use store::{NewPosition, NewStatus, Position, PositionSource, Store};

use crate::directory::DeviceInfo;
use crate::events::{EventSink, from_rules};
use crate::geocode::{GeocodeQueue, Job};

/// Geofences used by the rules, reloaded periodically. Cheap to clone.
#[derive(Clone, Default)]
pub struct Geofences {
    inner: Arc<RwLock<Arc<Vec<rules::Geofence>>>>,
}

/// A stored geofence in the shape of the rules crate.
pub fn rules_geofence(g: &store::Geofence) -> rules::Geofence {
    rules::Geofence {
        id: g.id,
        name: g.name.clone(),
        kind: match g.kind {
            store::GeofenceKind::Polygon => rules::GeofenceKind::Polygon,
            store::GeofenceKind::Circle => rules::GeofenceKind::Circle,
        },
        coordinates: g.coordinates.clone(),
        center: g.center.map(|c| rules::LatLon {
            lat: c.lat,
            lon: c.lon,
        }),
        radius_m: g.radius_m,
        device_ids: g.device_ids.clone(),
    }
}

impl Geofences {
    /// The current list.
    pub fn get(&self) -> Arc<Vec<rules::Geofence>> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Reloads every valid geofence from the store.
    pub async fn reload(&self, store: &Store) -> store::Result<()> {
        let fences: Vec<rules::Geofence> = store
            .list_geofences()
            .await?
            .iter()
            .map(rules_geofence)
            .filter(|g| match g.validate() {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!(geofence_id = g.id, error = %e, "geofence ignored");
                    false
                }
            })
            .collect();
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(fences);
        Ok(())
    }

    /// Reloads every `refresh` until `shutdown`.
    pub async fn follow(self, store: Store, refresh: Duration, shutdown: CancellationToken) {
        let mut ticker = tokio::time::interval(refresh);
        ticker.tick().await;
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {
                    if let Err(e) = self.reload(&store).await {
                        tracing::warn!(error = %e, "geofence reload failed");
                    }
                }
            }
        }
    }
}

/// Navigation thresholds of the settings row, reloaded periodically. Cheap to clone.
#[derive(Clone, Default)]
pub struct RuleSettings {
    inner: Arc<RwLock<NavigationConfig>>,
}

impl RuleSettings {
    /// The thresholds in force.
    pub fn get(&self) -> NavigationConfig {
        *self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reloads the thresholds from the settings row.
    pub async fn reload(&self, store: &Store) -> store::Result<()> {
        let config = api::navigation_config(&store.settings().await?);
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = config;
        Ok(())
    }

    /// Reloads every `refresh` until `shutdown`.
    pub async fn follow(self, store: Store, refresh: Duration, shutdown: CancellationToken) {
        let mut ticker = tokio::time::interval(refresh);
        ticker.tick().await;
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {
                    if let Err(e) = self.reload(&store).await {
                        tracing::warn!(error = %e, "settings reload failed");
                    }
                }
            }
        }
    }
}

/// How far back [`DeviceProcessor::restore`] replays positions into the navigation state
/// (longer than the longest continuous-driving threshold, 12 h).
pub const NAVIGATION_RESTORE: TimeDelta = TimeDelta::hours(24);

/// What every [`DeviceProcessor`] shares.
#[derive(Clone)]
pub struct Shared {
    /// Database.
    pub store: Store,
    /// Event fan-out.
    pub events: EventSink,
    /// Live hub (`None` while reprocessing).
    pub live: Option<LiveHub>,
    /// Geofences for the rules.
    pub geofences: Geofences,
    /// Navigation thresholds for the rules.
    pub settings: RuleSettings,
    /// Reverse geocoding queue (`None` while reprocessing).
    pub geocode: Option<GeocodeQueue>,
}

impl Shared {
    fn is_live(&self) -> bool {
        self.live.is_some()
    }

    fn publish(&self, message: LiveMessage) {
        if let Some(live) = &self.live {
            live.publish(message);
        }
    }
}

/// Counters of processed data (reported by `reprocess`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Positions stored for the first time.
    pub positions_inserted: u64,
    /// Positions that already existed and were rewritten.
    pub positions_updated: u64,
    /// Positions refused by the plausibility filter.
    pub positions_rejected: u64,
    /// Status rows stored for the first time.
    pub statuses_inserted: u64,
    /// Status rows rewritten.
    pub statuses_updated: u64,
    /// New events.
    pub events: u64,
}

/// Result of one packet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Kept as the raw packet's `error` (e.g. a rejected position).
    pub note: Option<String>,
    /// Device fields changed (ICCID): publish `device_updated`.
    pub device_changed: bool,
}

/// UTC time of a GT06 date, `None` when invalid.
pub fn gps_time(dt: &gt06::DateTime) -> Option<DateTime<Utc>> {
    if !dt.is_valid() {
        return None;
    }
    Utc.timestamp_opt(dt.to_unix(), 0).single()
}

struct PositionExtra {
    acc: Option<bool>,
    upload_mode: Option<i16>,
    reupload: bool,
    mileage_km: Option<f64>,
}

/// A stored position as input of the navigation rules.
fn nav_fix(p: &Position) -> NavFix {
    NavFix {
        time: p.device_time,
        lat: p.lat,
        lon: p.lon,
        speed_kmh: f64::from(p.speed_kmh),
        acc: p.acc,
        mileage_km: p.mileage_km,
        reupload: p.reupload,
    }
}

/// Rule state of one device. Feed it the device's packets in arrival order.
pub struct DeviceProcessor {
    device_id: i64,
    plausibility: PlausibilityFilter,
    dedup: AlarmDeduper,
    fences: GeofenceTracker,
    overspeed: OverspeedTracker,
    voltage: LowVoltageMonitor,
    navigation: NavigationTracker,
    /// Device time of the newest GPS fix fed to the geofence and overspeed rules.
    last_rule_time: Option<DateTime<Utc>>,
    /// Newest accepted position (id, lat, lon, device time): location of status alarms.
    last_position: Option<(i64, f64, f64, DateTime<Utc>)>,
    /// Statistics.
    pub stats: Stats,
}

impl DeviceProcessor {
    /// Empty state (reprocess, or a device without history).
    pub fn new(device_id: i64) -> Self {
        DeviceProcessor {
            device_id,
            plausibility: PlausibilityFilter::new(PlausibilityConfig::default()),
            dedup: AlarmDeduper::new(),
            fences: GeofenceTracker::new(),
            overspeed: OverspeedTracker::new(OverspeedConfig::default()),
            voltage: LowVoltageMonitor::new(VoltageConfig::default()),
            navigation: NavigationTracker::new(device_id),
            last_rule_time: None,
            last_position: None,
            stats: Stats::default(),
        }
    }

    /// State restored from the store after a restart: the last position seeds the
    /// plausibility filter, the stored geofence state keeps the rules from reporting
    /// a false enter/exit, and the GPS fixes of the last [`NAVIGATION_RESTORE`] are
    /// replayed silently into the navigation state (the trip, stop or idling in progress
    /// keeps its start, so nothing is emitted twice).
    pub async fn restore(
        store: &Store,
        device_id: i64,
        config: &NavigationConfig,
    ) -> store::Result<Self> {
        let mut p = Self::new(device_id);
        if let Some(last) = store.latest_position(device_id).await? {
            if last.valid_fix && last.source == PositionSource::Gps {
                p.plausibility
                    .seed(device_id, last.device_time, last.lat, last.lon);
                p.last_rule_time = Some(last.device_time);
            }
            p.last_position = Some((last.id, last.lat, last.lon, last.device_time));
            let recent = store
                .positions(
                    device_id,
                    last.device_time - NAVIGATION_RESTORE,
                    last.device_time + TimeDelta::seconds(1),
                )
                .await?;
            for row in recent
                .iter()
                .filter(|r| r.valid_fix && r.source == PositionSource::Gps)
            {
                p.navigation.update(&nav_fix(row), config);
            }
        }
        for s in store.geofence_states(device_id).await? {
            p.fences.set_state(device_id, s.geofence_id, s.inside);
        }
        Ok(p)
    }

    /// Processes one decoded packet received at `received_at` with frame serial `serial`.
    pub async fn process(
        &mut self,
        sh: &Shared,
        device: &DeviceInfo,
        packet: &Packet,
        received_at: DateTime<Utc>,
        serial: u16,
    ) -> store::Result<Outcome> {
        let mut outcome = Outcome::default();
        match packet {
            Packet::Location { gps, lbs } => {
                let extra = PositionExtra {
                    acc: None,
                    upload_mode: None,
                    reupload: false,
                    mileage_km: None,
                };
                if let Err(note) = self
                    .position(sh, device, gps, lbs, extra, received_at, serial)
                    .await?
                {
                    outcome.note = Some(note);
                }
            }
            Packet::LocationV3 {
                gps,
                lbs,
                acc,
                upload_mode,
                reupload,
                mileage,
            } => {
                let extra = PositionExtra {
                    acc: Some(*acc),
                    upload_mode: Some(i16::from(u8::from(*upload_mode))),
                    reupload: *reupload,
                    mileage_km: Some(f64::from(*mileage)),
                };
                if let Err(note) = self
                    .position(sh, device, gps, lbs, extra, received_at, serial)
                    .await?
                {
                    outcome.note = Some(note);
                }
            }
            Packet::Heartbeat {
                terminal,
                voltage_level,
                gsm_level,
                alarm,
                ..
            } => {
                self.status(
                    sh,
                    terminal,
                    *voltage_level,
                    *gsm_level,
                    *alarm,
                    received_at,
                )
                .await?;
                if let Some(kind) = rules::event_from_terminal_info(terminal.to_byte()) {
                    let (position_id, lat, lon) = self.last_location();
                    self.alarm_event(
                        sh,
                        kind,
                        received_at,
                        lat,
                        lon,
                        json!({"source": "heartbeat", "terminal_info": terminal.to_byte()}),
                        position_id,
                    )
                    .await?;
                }
            }
            Packet::Alarm {
                gps,
                lbs,
                terminal,
                voltage_level,
                gsm_level,
                alarm,
                ..
            }
            | Packet::AlarmAlt {
                gps,
                lbs,
                terminal,
                voltage_level,
                gsm_level,
                alarm,
                ..
            } => {
                let extra = PositionExtra {
                    acc: Some(terminal.acc),
                    upload_mode: None,
                    reupload: false,
                    mileage_km: None,
                };
                let time = gps_time(&gps.datetime).unwrap_or(received_at);
                let stored = self
                    .position(sh, device, gps, lbs, extra, received_at, serial)
                    .await?;
                let (position_id, lat, lon) = match &stored {
                    Ok(Some(p)) => (Some(p.id), Some(p.lat), Some(p.lon)),
                    Ok(None) => self.last_location(),
                    Err(note) => {
                        outcome.note = Some(note.clone());
                        self.last_location()
                    }
                };
                self.status(sh, terminal, *voltage_level, *gsm_level, *alarm, time)
                    .await?;
                let code = u8::from(*alarm);
                if let Some(kind) = rules::event_from_alarm_code(code) {
                    let details = match kind {
                        // The same types are also computed from speed (`"computed"`).
                        rules::EventType::HarshAcceleration | rules::EventType::HarshBraking => {
                            json!({"alarm_code": code, "source": "device"})
                        }
                        _ => json!({"alarm_code": code}),
                    };
                    self.alarm_event(sh, kind, time, lat, lon, details, position_id)
                        .await?;
                }
            }
            Packet::InfoTransfer(InfoTransfer::ExternalVoltage { volts }) => {
                sh.store
                    .record_external_voltage(self.device_id, *volts, received_at)
                    .await?;
                if sh.is_live()
                    && let Some(status) = sh.store.latest_status(self.device_id).await?
                {
                    sh.publish(LiveMessage::Status(status));
                }
                if let Some(event) = self.voltage.update(self.device_id, received_at, *volts) {
                    let (position_id, lat, lon) = self.last_location();
                    let mut event = event;
                    event.lat = lat;
                    event.lon = lon;
                    self.deduped(sh, &event, position_id).await?;
                }
            }
            Packet::InfoTransfer(InfoTransfer::Iccid { iccid, imsi, .. }) => {
                let iccid = (!iccid.is_empty()).then_some(iccid.as_str());
                let imsi = (!imsi.is_empty()).then_some(imsi.as_str());
                sh.store
                    .set_device_sim_info(self.device_id, iccid, imsi)
                    .await?;
                outcome.device_changed = true;
            }
            Packet::AddressQuery { phone, .. } => {
                // F07 (0x1A): the address reply layout is unverified (field test T1).
                tracing::info!(device_id = self.device_id, %phone, "address query (not answered)");
            }
            Packet::Login { .. }
            | Packet::CommandReply { .. }
            | Packet::CommandReplyEncoded { .. }
            | Packet::InfoTransfer(InfoTransfer::Other { .. })
            | Packet::Unknown { .. } => {}
        }
        Ok(outcome)
    }

    fn last_location(&self) -> (Option<i64>, Option<f64>, Option<f64>) {
        match self.last_position {
            Some((id, lat, lon, _)) => (Some(id), Some(lat), Some(lon)),
            None => (None, None, None),
        }
    }

    /// Stores a position. `Ok(Err(note))` = rejected by the plausibility filter;
    /// `Ok(Ok(None))` = a live duplicate (already stored, nothing else done).
    #[allow(clippy::too_many_arguments)]
    async fn position(
        &mut self,
        sh: &Shared,
        device: &DeviceInfo,
        gps: &GpsInfo,
        lbs: &Lbs,
        extra: PositionExtra,
        received_at: DateTime<Utc>,
        serial: u16,
    ) -> store::Result<Result<Option<Position>, String>> {
        let device_time = gps_time(&gps.datetime).unwrap_or(received_at);
        let (lat, lon, source) = if gps.fixed {
            (gps.latitude, gps.longitude, PositionSource::Gps)
        } else {
            // F03: no fix → the serving cell's location, when the cell database knows it.
            match sh
                .store
                .cell_tower(
                    i32::from(lbs.mcc),
                    i32::from(lbs.mnc),
                    i32::from(lbs.lac),
                    i64::from(lbs.cell_id),
                )
                .await?
            {
                Some(cell) => (cell.lat, cell.lon, PositionSource::Lbs),
                None => (gps.latitude, gps.longitude, PositionSource::Gps),
            }
        };
        let candidate = Candidate {
            device_time,
            lat,
            lon,
            source: match source {
                PositionSource::Gps => rules::PositionSource::Gps,
                PositionSource::Lbs => rules::PositionSource::Lbs,
            },
        };
        if let Verdict::Rejected(reason) =
            self.plausibility
                .check(self.device_id, &candidate, received_at.max(Utc::now()))
        {
            self.stats.positions_rejected += 1;
            tracing::debug!(
                device_id = self.device_id,
                reason = reason.code(),
                "position rejected"
            );
            return Ok(Err(format!("position rejected: {}", reason.code())));
        }
        let new = NewPosition {
            device_id: self.device_id,
            device_time,
            server_time: received_at,
            lat,
            lon,
            speed_kmh: i16::from(gps.speed_kmh),
            course: i16::try_from(gps.course).unwrap_or(0),
            satellites: i16::from(gps.satellites),
            valid_fix: gps.fixed,
            source,
            acc: extra.acc,
            mileage_km: extra.mileage_km,
            reupload: extra.reupload,
            upload_mode: extra.upload_mode,
            mcc: Some(i32::from(lbs.mcc)),
            mnc: Some(i32::from(lbs.mnc)),
            lac: Some(i32::from(lbs.lac)),
            cell_id: Some(i64::from(lbs.cell_id)),
            address: None,
            serial: i32::from(serial),
        };
        let upserted = sh.store.upsert_position(&new).await?;
        let row = upserted.row;
        if upserted.inserted {
            self.stats.positions_inserted += 1;
        } else {
            self.stats.positions_updated += 1;
            if sh.is_live() {
                return Ok(Ok(None));
            }
        }
        let newest = self
            .last_position
            .is_none_or(|(_, _, _, t)| row.device_time >= t);
        if newest {
            self.last_position = Some((row.id, row.lat, row.lon, row.device_time));
        }
        if sh.is_live() {
            sh.publish(LiveMessage::Position(row.clone()));
            if newest && let Some(geocode) = &sh.geocode {
                geocode.push(Job {
                    device_id: self.device_id,
                    position_id: row.id,
                    lat: row.lat,
                    lon: row.lon,
                    event: false,
                });
            }
        }
        let fresh = self.last_rule_time.is_none_or(|t| device_time >= t);
        if row.source == PositionSource::Gps && row.valid_fix && fresh {
            self.last_rule_time = Some(device_time);
            self.position_rules(sh, device, &row).await?;
        }
        Ok(Ok(Some(row)))
    }

    /// Geofence enter/exit, overspeed and navigation events for an accepted GPS fix, in
    /// device-time order.
    async fn position_rules(
        &mut self,
        sh: &Shared,
        device: &DeviceInfo,
        p: &Position,
    ) -> store::Result<()> {
        let dev = self.device_id;
        let fences = sh.geofences.get();
        let before: Vec<Option<bool>> = fences
            .iter()
            .map(|f| self.fences.state(dev, f.id))
            .collect();
        let transitions = self
            .fences
            .update(dev, p.device_time, p.lat, p.lon, &fences);
        if sh.is_live() {
            for (fence, before) in fences.iter().zip(before) {
                let after = self.fences.state(dev, fence.id);
                if let Some(inside) = after
                    && after != before
                {
                    sh.store
                        .set_geofence_state(dev, fence.id, inside, p.device_time)
                        .await?;
                }
            }
        }
        for t in transitions {
            let event = t.to_event();
            let key = format!(
                "{dev}:{}:{}:{}",
                event.event_type,
                t.geofence_id,
                t.time.timestamp()
            );
            if sh
                .events
                .emit(&from_rules(&event, Some(key)), Some(p.id))
                .await?
                .is_some()
            {
                self.stats.events += 1;
            }
        }

        let sample = SpeedSample {
            time: p.device_time,
            speed_kmh: f64::from(p.speed_kmh),
            lat: p.lat,
            lon: p.lon,
        };
        let limit = device.overspeed_kmh.map(f64::from);
        if let Some(event) = self.overspeed.update(dev, &sample, limit) {
            self.deduped(sh, &event, Some(p.id)).await?;
        }

        for computed in self.navigation.update(&nav_fix(p), &sh.settings.get()) {
            if sh
                .events
                .emit(
                    &from_rules(&computed.event, Some(computed.dedup_key)),
                    Some(p.id),
                )
                .await?
                .is_some()
            {
                self.stats.events += 1;
            }
        }
        Ok(())
    }

    async fn status(
        &mut self,
        sh: &Shared,
        terminal: &TerminalInfo,
        voltage_level: u8,
        gsm_level: u8,
        alarm: AlarmCode,
        time: DateTime<Utc>,
    ) -> store::Result<()> {
        let code = u8::from(alarm);
        let status = NewStatus {
            device_id: self.device_id,
            time,
            acc: terminal.acc,
            fuel_cut: terminal.fuel_cut,
            charging: terminal.charging,
            gps_tracking: terminal.gps_tracking,
            armed: terminal.armed,
            battery_level: i16::from(voltage_level),
            gsm_level: i16::from(gsm_level),
            external_voltage: None,
            alarm_code: (code != 0).then_some(i16::from(code)),
        };
        let upserted = sh.store.upsert_status(&status).await?;
        if upserted.inserted {
            self.stats.statuses_inserted += 1;
            sh.publish(LiveMessage::Status(upserted.row));
        } else {
            self.stats.statuses_updated += 1;
        }
        Ok(())
    }

    /// A device alarm (packet `0x16` / `0x26` or heartbeat alarm bits), collapsed by the deduper.
    #[allow(clippy::too_many_arguments)]
    async fn alarm_event(
        &mut self,
        sh: &Shared,
        kind: rules::EventType,
        time: DateTime<Utc>,
        lat: Option<f64>,
        lon: Option<f64>,
        details: serde_json::Value,
        position_id: Option<i64>,
    ) -> store::Result<()> {
        let mut event = rules::NewEvent::new(self.device_id, time, kind).with_details(details);
        event.lat = lat;
        event.lon = lon;
        self.deduped(sh, &event, position_id).await
    }

    /// Stores `event` unless the deduper says it repeats an open group (same device and
    /// type within the window); the group key makes replays idempotent.
    async fn deduped(
        &mut self,
        sh: &Shared,
        event: &rules::NewEvent,
        position_id: Option<i64>,
    ) -> store::Result<()> {
        if let Dedup::New { dedup_key } =
            self.dedup
                .observe(self.device_id, event.event_type, event.time)
        {
            if sh
                .events
                .emit(&from_rules(event, Some(dedup_key)), position_id)
                .await?
                .is_some()
            {
                self.stats.events += 1;
            }
        }
        // Bound memory: groups older than the window can never match again.
        self.dedup.prune(event.time - self.dedup.window());
        Ok(())
    }
}
