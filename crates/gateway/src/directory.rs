//! The allowlist hook: the server tells the gateway which IMEIs are registered.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use gt06::Imei;

/// Registered-device lookup supplied by the server (backed by `crates/store`).
///
/// Called once per login, **after** the login ACK was sent, so a slow or failing lookup
/// never delays an ACK. Implementations should answer from a cache: the call is bounded
/// by [`GatewayConfig::directory_timeout`](crate::GatewayConfig::directory_timeout) and a
/// timeout reports the device as unknown. Unknown devices are still served (protocol
/// rule: ACK unregistered IMEIs too); their `Connected` event carries `known: false` so
/// the server can quarantine their data.
///
/// Implement it with an `async fn`:
///
/// ```
/// use gateway::DeviceDirectory;
/// use gt06::Imei;
///
/// struct OnlyOne(Imei);
///
/// impl DeviceDirectory for OnlyOne {
///     async fn is_known(&self, imei: &Imei) -> bool {
///         *imei == self.0
///     }
/// }
/// ```
pub trait DeviceDirectory: Send + Sync + 'static {
    /// `true` if the IMEI belongs to a registered device.
    fn is_known(&self, imei: &Imei) -> impl Future<Output = bool> + Send;
}

/// Every IMEI is known (capture mode and tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct AllowAll;

impl DeviceDirectory for AllowAll {
    async fn is_known(&self, _imei: &Imei) -> bool {
        true
    }
}

impl DeviceDirectory for HashSet<Imei> {
    async fn is_known(&self, imei: &Imei) -> bool {
        self.contains(imei)
    }
}

impl<D: DeviceDirectory> DeviceDirectory for Arc<D> {
    async fn is_known(&self, imei: &Imei) -> bool {
        self.as_ref().is_known(imei).await
    }
}

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Object-safe form of [`DeviceDirectory`] used internally.
pub(crate) trait DynDirectory: Send + Sync {
    fn is_known_dyn<'a>(&'a self, imei: &'a Imei) -> BoxFuture<'a, bool>;
}

impl<D: DeviceDirectory> DynDirectory for D {
    fn is_known_dyn<'a>(&'a self, imei: &'a Imei) -> BoxFuture<'a, bool> {
        Box::pin(self.is_known(imei))
    }
}
