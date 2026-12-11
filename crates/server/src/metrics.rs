//! `GET /metrics`: Prometheus text format on the HTTP listener (Caddy answers `404` for it
//! from the internet; read it on the server with `curl http://127.0.0.1:8080/metrics`).

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use api::LiveHub;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use gateway::{GatewayHandle, MetricsSnapshot};
use store::{CommandStatus, Store};

use crate::pipeline::PipelineMetrics;

/// Sources of the metrics.
#[derive(Clone)]
pub struct MetricsSources {
    /// Gateway counters.
    pub gateway: GatewayHandle,
    /// Pipeline counters.
    pub pipeline: Arc<PipelineMetrics>,
    /// Command counts.
    pub store: Store,
    /// Live hub (receiver count).
    pub live: LiveHub,
}

fn metric(out: &mut String, name: &str, kind: &str, help: &str, value: impl std::fmt::Display) {
    let _ = writeln!(
        out,
        "# HELP {name} {help}\n# TYPE {name} {kind}\n{name} {value}"
    );
}

/// Renders the gateway snapshot, pipeline counters and command counts.
pub fn render(
    gw: &MetricsSnapshot,
    pipeline: &PipelineMetrics,
    commands: Option<&[(CommandStatus, i64)]>,
    live_clients: usize,
) -> String {
    let mut out = String::with_capacity(4096);
    let m = &mut out;
    metric(
        m,
        "fleet_devices_connected",
        "gauge",
        "Devices with a logged-in session.",
        gw.devices_online,
    );
    metric(
        m,
        "fleet_gateway_connections_open",
        "gauge",
        "Open device TCP connections.",
        gw.connections_open,
    );
    metric(
        m,
        "fleet_gateway_connections_accepted_total",
        "counter",
        "Device connections accepted.",
        gw.connections_accepted,
    );
    metric(
        m,
        "fleet_gateway_connections_rejected_total",
        "counter",
        "Device connections refused by the per-IP limit.",
        gw.connections_rejected,
    );
    metric(
        m,
        "fleet_gateway_packets_in_total",
        "counter",
        "Valid frames received from devices.",
        gw.packets_in,
    );
    metric(
        m,
        "fleet_gateway_bytes_in_total",
        "counter",
        "Bytes received from devices.",
        gw.bytes_in,
    );
    metric(
        m,
        "fleet_gateway_frames_out_total",
        "counter",
        "Frames written to devices (ACKs and commands).",
        gw.frames_out,
    );
    metric(
        m,
        "fleet_gateway_frame_errors_total",
        "counter",
        "Invalid frames (garbage, bad CRC, bad length).",
        gw.frame_errors,
    );
    metric(
        m,
        "fleet_gateway_decode_errors_total",
        "counter",
        "Valid frames whose content did not decode.",
        gw.decode_errors,
    );
    metric(
        m,
        "fleet_gateway_events_dropped_total",
        "counter",
        "Gateway events dropped at shutdown.",
        gw.events_dropped,
    );
    metric(
        m,
        "fleet_gateway_commands_sent_total",
        "counter",
        "Commands written to devices.",
        gw.commands_sent,
    );
    metric(
        m,
        "fleet_gateway_commands_replied_total",
        "counter",
        "Commands answered by the device.",
        gw.commands_replied,
    );
    metric(
        m,
        "fleet_gateway_commands_timed_out_total",
        "counter",
        "Commands without a reply in time.",
        gw.commands_timed_out,
    );
    metric(
        m,
        "fleet_gateway_tee_bytes_total",
        "counter",
        "Bytes copied to the tee backend.",
        gw.tee_bytes,
    );
    metric(
        m,
        "fleet_gateway_tee_dropped_bytes_total",
        "counter",
        "Bytes not copied to the tee backend.",
        gw.tee_dropped_bytes,
    );

    let lat = &gw.ack_latency;
    let name = "fleet_gateway_ack_latency_seconds";
    let _ = writeln!(
        m,
        "# HELP {name} Time from reading a frame to finishing its ACK write."
    );
    let _ = writeln!(m, "# TYPE {name} histogram");
    for (bound, count) in &lat.buckets {
        let _ = writeln!(m, "{name}_bucket{{le=\"{}\"}} {count}", bound.as_secs_f64());
    }
    let _ = writeln!(m, "{name}_bucket{{le=\"+Inf\"}} {}", lat.count);
    let _ = writeln!(m, "{name}_sum {}", lat.sum.as_secs_f64());
    let _ = writeln!(m, "{name}_count {}", lat.count);
    metric(
        m,
        "fleet_gateway_ack_latency_max_seconds",
        "gauge",
        "Largest ACK latency since start.",
        lat.max.as_secs_f64(),
    );

    metric(
        m,
        "fleet_pipeline_queue_depth",
        "gauge",
        "Gateway events waiting in the pipeline.",
        pipeline.queue_depth.load(Relaxed).max(0),
    );
    metric(
        m,
        "fleet_pipeline_events_processed_total",
        "counter",
        "Gateway events processed.",
        pipeline.processed.load(Relaxed),
    );
    metric(
        m,
        "fleet_pipeline_errors_total",
        "counter",
        "Gateway events whose processing failed.",
        pipeline.errors.load(Relaxed),
    );
    metric(
        m,
        "fleet_pipeline_device_tasks",
        "gauge",
        "Per-device pipeline tasks alive.",
        pipeline.device_tasks.load(Relaxed).max(0),
    );
    metric(
        m,
        "fleet_live_receivers",
        "gauge",
        "Live hub receivers: open WebSocket clients plus the server's device cache.",
        live_clients,
    );

    if let Some(commands) = commands {
        let name = "fleet_commands";
        let _ = writeln!(
            m,
            "# HELP {name} Stored commands by status.\n# TYPE {name} gauge"
        );
        for (status, n) in commands {
            let _ = writeln!(m, "{name}{{status=\"{status}\"}} {n}");
        }
    }
    out
}

/// The `/metrics` handler.
pub async fn handler(sources: MetricsSources) -> Response {
    let commands = match sources.store.count_commands_by_status().await {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!(error = %e, "metrics: command counts unavailable");
            None
        }
    };
    let body = render(
        &sources.gateway.metrics(),
        &sources.pipeline,
        commands.as_deref(),
        sources.live.receiver_count(),
    );
    let mut response = body.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    response
}
