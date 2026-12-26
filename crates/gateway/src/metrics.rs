//! Lock-free counters, read through [`MetricsSnapshot`] (rendered as `/metrics` by the
//! server).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// ACK latency histogram upper bounds, in microseconds.
const BUCKETS_US: [u64; 11] = [
    500, 1_000, 2_500, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 1_000_000, 5_000_000,
];

#[derive(Default)]
pub(crate) struct Latency {
    count: AtomicU64,
    sum_us: AtomicU64,
    last_us: AtomicU64,
    max_us: AtomicU64,
    buckets: [AtomicU64; BUCKETS_US.len()],
}

impl Latency {
    pub(crate) fn record(&self, d: Duration) {
        let us = u64::try_from(d.as_micros()).unwrap_or(u64::MAX);
        self.count.fetch_add(1, Relaxed);
        self.sum_us.fetch_add(us, Relaxed);
        self.last_us.store(us, Relaxed);
        self.max_us.fetch_max(us, Relaxed);
        for (bound, bucket) in BUCKETS_US.iter().zip(&self.buckets) {
            if us <= *bound {
                bucket.fetch_add(1, Relaxed);
            }
        }
    }

    fn snapshot(&self) -> LatencySnapshot {
        LatencySnapshot {
            count: self.count.load(Relaxed),
            sum: Duration::from_micros(self.sum_us.load(Relaxed)),
            last: Duration::from_micros(self.last_us.load(Relaxed)),
            max: Duration::from_micros(self.max_us.load(Relaxed)),
            buckets: BUCKETS_US
                .iter()
                .zip(&self.buckets)
                .map(|(b, c)| (Duration::from_micros(*b), c.load(Relaxed)))
                .collect(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Metrics {
    pub(crate) connections_open: AtomicU64,
    pub(crate) connections_accepted: AtomicU64,
    pub(crate) connections_rejected: AtomicU64,
    pub(crate) packets_in: AtomicU64,
    pub(crate) bytes_in: AtomicU64,
    pub(crate) frames_out: AtomicU64,
    pub(crate) frame_errors: AtomicU64,
    pub(crate) decode_errors: AtomicU64,
    pub(crate) events_dropped: AtomicU64,
    pub(crate) commands_sent: AtomicU64,
    pub(crate) commands_replied: AtomicU64,
    pub(crate) commands_timed_out: AtomicU64,
    pub(crate) tee_bytes: AtomicU64,
    pub(crate) tee_dropped_bytes: AtomicU64,
    pub(crate) tee_connect_failures: AtomicU64,
    pub(crate) ack_latency: Latency,
}

pub(crate) fn inc(c: &AtomicU64) {
    c.fetch_add(1, Relaxed);
}

pub(crate) fn add(c: &AtomicU64, n: usize) {
    c.fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Relaxed);
}

impl Metrics {
    pub(crate) fn snapshot(&self, devices_online: usize) -> MetricsSnapshot {
        let get = |c: &AtomicU64| c.load(Relaxed);
        MetricsSnapshot {
            devices_online: u64::try_from(devices_online).unwrap_or(u64::MAX),
            connections_open: get(&self.connections_open),
            connections_accepted: get(&self.connections_accepted),
            connections_rejected: get(&self.connections_rejected),
            packets_in: get(&self.packets_in),
            bytes_in: get(&self.bytes_in),
            frames_out: get(&self.frames_out),
            frame_errors: get(&self.frame_errors),
            decode_errors: get(&self.decode_errors),
            events_dropped: get(&self.events_dropped),
            commands_sent: get(&self.commands_sent),
            commands_replied: get(&self.commands_replied),
            commands_timed_out: get(&self.commands_timed_out),
            tee_bytes: get(&self.tee_bytes),
            tee_dropped_bytes: get(&self.tee_dropped_bytes),
            tee_connect_failures: get(&self.tee_connect_failures),
            ack_latency: self.ack_latency.snapshot(),
        }
    }
}

/// ACK latency: time from reading the bytes of a frame to finishing the ACK write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatencySnapshot {
    /// ACKs measured.
    pub count: u64,
    /// Sum of all latencies.
    pub sum: Duration,
    /// Most recent.
    pub last: Duration,
    /// Largest since start.
    pub max: Duration,
    /// Cumulative histogram: `(upper bound, ACKs at or below it)`.
    pub buckets: Vec<(Duration, u64)>,
}

/// Point-in-time copy of the gateway counters. Counters are monotonic since start;
/// `devices_online` and `connections_open` are gauges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsSnapshot {
    /// Logged-in sessions (one per IMEI).
    pub devices_online: u64,
    /// Open TCP connections (including ones not logged in yet).
    pub connections_open: u64,
    /// Connections accepted.
    pub connections_accepted: u64,
    /// Connections refused by the per-IP limit.
    pub connections_rejected: u64,
    /// Valid frames received.
    pub packets_in: u64,
    /// Bytes received.
    pub bytes_in: u64,
    /// Frames written to devices (ACKs and commands).
    pub frames_out: u64,
    /// Framing errors (garbage, bad CRC, bad length or stop bits, oversized frames).
    pub frame_errors: u64,
    /// Valid frames whose content did not decode.
    pub decode_errors: u64,
    /// Events dropped because the consumer was gone or did not read during shutdown.
    pub events_dropped: u64,
    /// Commands written to a device.
    pub commands_sent: u64,
    /// Commands answered with a matching `0x15` / `0x21`.
    pub commands_replied: u64,
    /// Commands without a reply within the timeout.
    pub commands_timed_out: u64,
    /// Bytes copied to the tee backend.
    pub tee_bytes: u64,
    /// Bytes not copied because the tee backend was down or slow.
    pub tee_dropped_bytes: u64,
    /// Failed tee connection attempts.
    pub tee_connect_failures: u64,
    /// ACK latency.
    pub ack_latency: LatencySnapshot,
}
