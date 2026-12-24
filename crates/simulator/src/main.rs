//! `c902-sim`: run a fleet of simulated dimax C902 trackers against a GT06 server.

use std::time::Duration;

use clap::Parser;
use simulator::{Scenario, SimConfig};

/// Emulates N dimax C902 trackers (GT06 over TCP).
#[derive(Debug, Parser)]
#[command(name = "c902-sim", version, about)]
struct Args {
    /// Server host.
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// Server TCP port.
    #[arg(long, default_value_t = 5023)]
    port: u16,
    /// Number of simulated devices (ignored by fleet, which runs its 10 vehicles).
    #[arg(long, default_value_t = 1)]
    devices: u32,
    /// IMEI of the first device; the others count up from it (ignored by fleet).
    #[arg(long, default_value_t = 860_000_000_000_000)]
    imei_base: u64,
    /// Seconds between positions [default: 10, 5 for fleet].
    #[arg(long)]
    interval_secs: Option<u64>,
    /// Seconds between heartbeats.
    #[arg(long, default_value_t = 180)]
    heartbeat_secs: u64,
    /// Scenario.
    #[arg(long, value_enum, default_value_t = Scenario::Normal)]
    scenario: Scenario,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let args = Args::parse();
    let cfg = SimConfig {
        host: args.host,
        port: args.port,
        devices: args.devices,
        imei_base: args.imei_base,
        interval: args
            .interval_secs
            .map_or_else(|| args.scenario.default_interval(), Duration::from_secs),
        heartbeat: Duration::from_secs(args.heartbeat_secs),
        scenario: args.scenario,
        ..SimConfig::default()
    };
    simulator::run(cfg).await?;
    Ok(())
}
