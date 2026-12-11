//! Periodic maintenance: command expiry, raw packet retention (D9) and expired login
//! sessions. Each job runs once at start, then every period; failures are logged and the
//! job tries again at its next run.

use std::time::Duration;

use api::{LiveHub, LiveMessage};
use chrono::Utc;
use gateway::CancellationToken;
use store::Store;

fn ticker(period: Duration) -> tokio::time::Interval {
    let mut ticker = tokio::time::interval(period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker
}

/// Expires pending commands past their `expires_at` and publishes them.
pub async fn command_expiry(
    store: Store,
    live: LiveHub,
    period: Duration,
    shutdown: CancellationToken,
) {
    let mut ticker = ticker(period);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticker.tick() => {}
        }
        match store.expire_commands(Utc::now()).await {
            Ok(expired) => {
                for command in expired {
                    tracing::info!(
                        command_id = command.id,
                        device_id = command.device_id,
                        "command expired"
                    );
                    live.publish(LiveMessage::Command(command));
                }
            }
            Err(e) => tracing::warn!(error = %e, "command expiry failed"),
        }
    }
}

/// Deletes raw packets older than `days`.
pub async fn raw_retention(store: Store, days: u32, period: Duration, shutdown: CancellationToken) {
    let mut ticker = ticker(period);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticker.tick() => {}
        }
        match store.delete_raw_packets_older_than(days, Utc::now()).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(deleted = n, days, "raw packet retention"),
            Err(e) => tracing::warn!(error = %e, "raw packet retention failed"),
        }
    }
}

/// Deletes expired login sessions.
pub async fn session_cleanup(store: Store, period: Duration, shutdown: CancellationToken) {
    let mut ticker = ticker(period);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticker.tick() => {}
        }
        match store.delete_expired_sessions(Utc::now()).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(deleted = n, "expired sessions removed"),
            Err(e) => tracing::warn!(error = %e, "session cleanup failed"),
        }
    }
}
