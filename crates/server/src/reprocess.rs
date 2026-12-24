//! `fleet-server reprocess`: replays stored raw packets through the live decoding path
//! ([`crate::processor`]) with upserts.
//!
//! Positions and status rows are rewritten in place (ids, arrival times and addresses
//! kept); events are only added when missing (de-duplication keys), so existing events and
//! their acknowledgements stay. Command state, device online state, geofence state and the
//! quarantine are not touched, and nothing is published or pushed. Packets of IMEIs that
//! are not registered are skipped.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use gt06::Packet;
use store::{Direction, Store};

use crate::directory::DeviceInfo;
use crate::events::EventSink;
use crate::processor::{DeviceProcessor, Geofences, RuleSettings, Shared, Stats};

/// Raw packets read per page.
const PAGE: i64 = 1000;

/// Totals of a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    /// Raw packets read (both directions).
    pub raw_packets: u64,
    /// Inbound packets of registered devices that were decoded and processed.
    pub processed: u64,
    /// Inbound packets skipped (no IMEI, unknown IMEI).
    pub skipped: u64,
    /// Inbound packets that did not decode.
    pub undecodable: u64,
    /// Derived data.
    pub stats: Stats,
}

/// Replays raw packets received in `[from, to)`.
pub async fn run(store: &Store, from: DateTime<Utc>, to: DateTime<Utc>) -> anyhow::Result<Report> {
    let geofences = Geofences::default();
    geofences.reload(store).await?;
    let settings = RuleSettings::default();
    settings.reload(store).await?;
    let shared = Shared {
        store: store.clone(),
        events: EventSink::store_only(store.clone()),
        live: None,
        geofences,
        settings,
        geocode: None,
    };
    let mut devices: HashMap<String, Option<(DeviceInfo, DeviceProcessor)>> = HashMap::new();
    let mut report = Report::default();
    let mut after = None;
    loop {
        let page = store.raw_packets_page(from, to, after, PAGE).await?;
        let Some(last) = page.last() else { break };
        after = Some(last.cursor());
        for raw in page {
            report.raw_packets += 1;
            if raw.direction == Direction::Out {
                continue;
            }
            let Some(imei) = raw.imei.clone() else {
                report.skipped += 1;
                continue;
            };
            if !devices.contains_key(&imei) {
                let entry = store
                    .device_by_imei(&imei)
                    .await?
                    .map(|d| (DeviceInfo::from(&d), DeviceProcessor::new(d.id)));
                devices.insert(imei.clone(), entry);
            }
            let Some(Some((info, processor))) = devices.get_mut(&imei) else {
                report.skipped += 1;
                continue;
            };
            let frame = match gt06::split_frame(&raw.bytes) {
                Ok(Some((frame, _))) => frame,
                Ok(None) => {
                    report.undecodable += 1;
                    store
                        .set_raw_packet_result(raw.id, false, Some("incomplete frame"))
                        .await?;
                    continue;
                }
                Err(e) => {
                    report.undecodable += 1;
                    store
                        .set_raw_packet_result(raw.id, false, Some(&e.to_string()))
                        .await?;
                    continue;
                }
            };
            let packet = match Packet::decode(&frame) {
                Ok(p) => p,
                Err(e) => {
                    report.undecodable += 1;
                    store
                        .set_raw_packet_result(raw.id, false, Some(&e.to_string()))
                        .await?;
                    continue;
                }
            };
            let outcome = processor
                .process(&shared, info, &packet, raw.received_at, frame.serial)
                .await?;
            store
                .set_raw_packet_result(raw.id, true, outcome.note.as_deref())
                .await?;
            report.processed += 1;
        }
    }
    for (_, processor) in devices.values().flatten() {
        let s = processor.stats;
        let t = &mut report.stats;
        t.positions_inserted += s.positions_inserted;
        t.positions_updated += s.positions_updated;
        t.positions_rejected += s.positions_rejected;
        t.statuses_inserted += s.statuses_inserted;
        t.statuses_updated += s.statuses_updated;
        t.events += s.events;
    }
    Ok(report)
}
