//! Audit log entries for logins, commands, configuration, users, geofences
//! and acknowledgements (plan §10).
//!
//! Actions: `auth.login`, `auth.login_failed`, `user.bootstrap`,
//! `user.create`, `user.update`, `user.delete`, `device.create`,
//! `device.update`, `device.delete`, `command.create`, `command.refused`,
//! `event.ack`, `geofence.create`, `geofence.update`, `geofence.delete`,
//! `settings.update`. Secrets (passwords, the command password) are never
//! written; command texts are stored masked.

use chrono::Utc;
use serde_json::Value;
use store::{NewAudit, Store};

/// Writes an audit entry. A failure is logged and does not fail the request
/// (the action itself already happened).
pub(crate) async fn record(
    store: &Store,
    username: Option<&str>,
    action: &str,
    target: Option<String>,
    details: Value,
) {
    let entry = NewAudit {
        time: Utc::now(),
        username: username.map(str::to_owned),
        action: action.to_owned(),
        target,
        details,
    };
    if let Err(e) = store.insert_audit(&entry).await {
        tracing::error!(error = %e, action, "audit log write failed");
    }
}
