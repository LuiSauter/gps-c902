//! Interfaces the server binary implements for the API: command delivery and
//! the gateway's live session table.

use async_trait::async_trait;
use store::Command;

/// Receives every command the API stores as `pending`, so the server can
/// deliver it to the device (now if it is connected, else on reconnect).
#[async_trait]
pub trait CommandBus: Send + Sync {
    /// Called once per stored command, after it was saved. The HTTP request
    /// waits for it, so hand the command off (e.g. a channel send) instead of
    /// waiting for the device.
    async fn command_created(&self, command: &Command);
}

/// A [`CommandBus`] that does nothing (tests, API-only runs).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopCommandBus;

#[async_trait]
impl CommandBus for NoopCommandBus {
    async fn command_created(&self, _command: &Command) {}
}

/// Read access to the gateway's connected devices. The API takes a device's
/// `online` flag from here (the live session table), not from the database.
pub trait GatewayStatus: Send + Sync {
    /// Devices with an open session (`GET /api/health`).
    fn online_count(&self) -> usize;
    /// `true` when the device with this IMEI has an open session.
    fn is_online(&self, imei: &str) -> bool;
}

/// A [`GatewayStatus`] without a gateway: nothing is online.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoGateway;

impl GatewayStatus for NoGateway {
    fn online_count(&self) -> usize {
        0
    }

    fn is_online(&self, _imei: &str) -> bool {
        false
    }
}
