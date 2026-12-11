//! Registered-device cache: the gateway's allowlist ([`gateway::DeviceDirectory`]) and the
//! pipeline's IMEI → device lookup.
//!
//! Loaded from the store at start, reloaded periodically, and kept current between reloads
//! by the API's live messages (`device_updated`, `device_deleted`). A miss falls back to one
//! store query, so a device registered a moment ago is recognised at once.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use api::{GatewayStatus, LiveHub, LiveMessage};
use gateway::{CancellationToken, DeviceDirectory, GatewayHandle};
use gt06::Imei;
use store::{Device, Store};
use tokio::sync::broadcast::error::RecvError;

/// What the pipeline needs to know about a registered device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// `devices.id`.
    pub id: i64,
    /// IMEI (15 digits).
    pub imei: String,
    /// Server-side overspeed limit of the device profile (km/h).
    pub overspeed_kmh: Option<u32>,
}

impl From<&Device> for DeviceInfo {
    fn from(d: &Device) -> Self {
        DeviceInfo {
            id: d.id,
            imei: d.imei.clone(),
            overspeed_kmh: d.profile.overspeed_kmh,
        }
    }
}

#[derive(Default)]
struct Maps {
    by_imei: HashMap<String, DeviceInfo>,
}

/// Shared cache of registered devices. Cheap to clone.
#[derive(Clone)]
pub struct DeviceCache {
    store: Store,
    maps: Arc<RwLock<Maps>>,
}

impl DeviceCache {
    /// An empty cache over `store`; call [`reload`](Self::reload) before use.
    pub fn new(store: Store) -> Self {
        DeviceCache {
            store,
            maps: Arc::new(RwLock::new(Maps::default())),
        }
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Maps> {
        self.maps
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Maps> {
        self.maps
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Replaces the cache with every registered device.
    pub async fn reload(&self) -> store::Result<usize> {
        let devices = self.store.list_devices().await?;
        let by_imei: HashMap<String, DeviceInfo> = devices
            .iter()
            .map(|d| (d.imei.clone(), DeviceInfo::from(d)))
            .collect();
        let n = by_imei.len();
        self.write().by_imei = by_imei;
        Ok(n)
    }

    /// Cached entry only (no store query).
    pub fn cached(&self, imei: &str) -> Option<DeviceInfo> {
        self.read().by_imei.get(imei).cloned()
    }

    /// Cached entry, or one store query on a miss.
    pub async fn lookup(&self, imei: &str) -> Option<DeviceInfo> {
        if let Some(info) = self.cached(imei) {
            return Some(info);
        }
        match self.store.device_by_imei(imei).await {
            Ok(Some(device)) => {
                let info = DeviceInfo::from(&device);
                self.write().by_imei.insert(info.imei.clone(), info.clone());
                Some(info)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(%imei, error = %e, "device lookup failed");
                None
            }
        }
    }

    /// Applies a live message: a created or edited device (its IMEI may have changed) or a
    /// deleted one.
    pub fn apply(&self, message: &LiveMessage) {
        match message {
            LiveMessage::DeviceUpdated(device) => {
                let info = DeviceInfo::from(device.as_ref());
                let mut maps = self.write();
                maps.by_imei.retain(|_, d| d.id != info.id);
                maps.by_imei.insert(info.imei.clone(), info);
            }
            LiveMessage::DeviceDeleted(deleted) => {
                self.write()
                    .by_imei
                    .retain(|_, d| d.id != deleted.device_id);
            }
            _ => {}
        }
    }

    /// Follows the live hub and reloads every `refresh` (and after missed messages) until
    /// `shutdown`.
    pub async fn follow(self, live: LiveHub, refresh: Duration, shutdown: CancellationToken) {
        let mut rx = live.subscribe();
        let mut ticker = tokio::time::interval(refresh);
        ticker.tick().await;
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                _ = ticker.tick() => {
                    if let Err(e) = self.reload().await {
                        tracing::warn!(error = %e, "device cache reload failed");
                    }
                }
                received = rx.recv() => match received {
                    Ok(message) => self.apply(&message),
                    Err(RecvError::Lagged(_)) => {
                        if let Err(e) = self.reload().await {
                            tracing::warn!(error = %e, "device cache reload failed");
                        }
                    }
                    Err(RecvError::Closed) => return,
                },
            }
        }
    }
}

impl DeviceDirectory for DeviceCache {
    async fn is_known(&self, imei: &Imei) -> bool {
        self.lookup(imei.as_str()).await.is_some()
    }
}

/// [`GatewayStatus`] over the live gateway session table.
pub struct GatewayOnline(pub GatewayHandle);

impl GatewayStatus for GatewayOnline {
    fn online_count(&self) -> usize {
        self.0.online_count()
    }

    fn is_online(&self, imei: &str) -> bool {
        Imei::new(imei).is_ok_and(|imei| self.0.is_online(&imei))
    }
}
