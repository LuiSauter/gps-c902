//! Reverse geocoding (F48): fills `positions.address` for the latest position of every
//! device and for the positions of events, from `FLEET_NOMINATIM_URL`.
//!
//! - Results are cached by rounded coordinate (`geocode_cache`); a cache hit costs no
//!   request.
//! - At most one request per [`Timing::geocode_interval`](crate::config::Timing) (1 s, the
//!   public Nominatim usage policy), with a descriptive `User-Agent`.
//! - The pipeline only enqueues with `try_send`: a slow or failing Nominatim never blocks
//!   it. A newer position of the same device replaces an older one that is still waiting.

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use gateway::CancellationToken;
use serde_json::Value;
use store::Store;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// `User-Agent` of every Nominatim request (their policy asks for an identifying one).
pub const USER_AGENT: &str = concat!(
    "fleet-server/",
    env!("CARGO_PKG_VERSION"),
    " (gps.nextlogsrl.com)"
);

/// Queue capacity; jobs beyond it are dropped (the next position brings a new one).
const QUEUE_CAPACITY: usize = 4096;

/// Waiting time after a failed request, in multiples of the request interval.
const FAILURE_BACKOFF: u32 = 10;

/// One position to geocode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Job {
    /// Device (latest-position jobs replace older ones of the same device).
    pub device_id: i64,
    /// `positions.id`.
    pub position_id: i64,
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
    /// `true` for an event position: served before latest positions and never replaced.
    pub event: bool,
}

/// Sending side, held by the pipeline. Cheap to clone.
#[derive(Debug, Clone)]
pub struct GeocodeQueue {
    tx: mpsc::Sender<Job>,
}

impl GeocodeQueue {
    /// Enqueues without waiting; drops the job when the queue is full.
    pub fn push(&self, job: Job) {
        if self.tx.try_send(job).is_err() {
            tracing::debug!(
                position_id = job.position_id,
                "geocode queue full; job dropped"
            );
        }
    }
}

/// The background worker.
pub struct Geocoder {
    store: Store,
    client: reqwest::Client,
    base_url: String,
    interval: Duration,
    rx: mpsc::Receiver<Job>,
    events: VecDeque<Job>,
    latest: BTreeMap<i64, Job>,
}

/// Creates the queue and its worker.
pub fn geocoder(
    store: Store,
    base_url: &str,
    interval: Duration,
) -> anyhow::Result<(GeocodeQueue, Geocoder)> {
    let (tx, rx) = mpsc::channel(QUEUE_CAPACITY);
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?;
    Ok((
        GeocodeQueue { tx },
        Geocoder {
            store,
            client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            interval,
            rx,
            events: VecDeque::new(),
            latest: BTreeMap::new(),
        },
    ))
}

impl Geocoder {
    fn add(&mut self, job: Job) {
        if job.event {
            self.events.push_back(job);
        } else {
            self.latest.insert(job.device_id, job);
        }
    }

    fn next(&mut self) -> Option<Job> {
        self.events
            .pop_front()
            .or_else(|| self.latest.pop_first().map(|(_, j)| j))
    }

    /// Runs until `shutdown`.
    pub async fn run(mut self, shutdown: CancellationToken) {
        let mut next_request = Instant::now();
        loop {
            while let Ok(job) = self.rx.try_recv() {
                self.add(job);
            }
            let Some(job) = self.next() else {
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    job = self.rx.recv() => match job {
                        Some(job) => { self.add(job); continue; }
                        None => return,
                    },
                }
            };
            match self.store.geocode_lookup(job.lat, job.lon).await {
                Ok(Some(address)) => {
                    self.set_address(job.position_id, &address).await;
                    continue;
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "geocode cache lookup failed");
                    continue;
                }
            }
            tokio::select! {
                () = shutdown.cancelled() => return,
                () = tokio::time::sleep_until(next_request) => {}
            }
            // Another job may have filled the cache for this coordinate meanwhile.
            if let Ok(Some(address)) = self.store.geocode_lookup(job.lat, job.lon).await {
                self.set_address(job.position_id, &address).await;
                continue;
            }
            next_request = Instant::now() + self.interval;
            match self.request(job.lat, job.lon).await {
                Ok(Some(address)) => {
                    if let Err(e) = self.store.geocode_store(job.lat, job.lon, &address).await {
                        tracing::warn!(error = %e, "geocode cache write failed");
                    }
                    self.set_address(job.position_id, &address).await;
                }
                Ok(None) => {
                    tracing::debug!(lat = job.lat, lon = job.lon, "no address found");
                }
                Err(e) => {
                    tracing::warn!(error = %e, "reverse geocoding failed");
                    next_request = Instant::now() + self.interval * FAILURE_BACKOFF;
                }
            }
        }
    }

    async fn set_address(&self, position_id: i64, address: &str) {
        if let Err(e) = self.store.set_position_address(position_id, address).await {
            tracing::warn!(error = %e, position_id, "storing the address failed");
        }
    }

    async fn request(&self, lat: f64, lon: f64) -> anyhow::Result<Option<String>> {
        let response = self
            .client
            .get(format!("{}/reverse", self.base_url))
            .query(&[
                ("format", "jsonv2".to_owned()),
                ("lat", format!("{lat:.6}")),
                ("lon", format!("{lon:.6}")),
                ("zoom", "18".to_owned()),
                ("addressdetails", "1".to_owned()),
            ])
            .header(reqwest::header::ACCEPT_LANGUAGE, "es")
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            anyhow::bail!("nominatim answered {status}");
        }
        let body: Value = serde_json::from_str(&response.text().await?)?;
        Ok(short_address(&body))
    }
}

/// A short address from a Nominatim `jsonv2` answer: "road number, neighbourhood, city",
/// or the first three parts of `display_name`.
pub fn short_address(body: &Value) -> Option<String> {
    if body.get("error").is_some() {
        return None;
    }
    let a = body.get("address");
    let field = |keys: &[&str]| {
        keys.iter().find_map(|k| {
            a.and_then(|a| a.get(*k))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
    };
    let road = field(&["road", "pedestrian", "footway", "path"]).map(|road| {
        match field(&["house_number"]) {
            Some(n) => format!("{road} {n}"),
            None => road,
        }
    });
    let area = field(&["neighbourhood", "suburb", "quarter", "city_district"]);
    let city = field(&["city", "town", "village", "municipality"]);
    let parts: Vec<String> = [road, area, city].into_iter().flatten().collect();
    if !parts.is_empty() {
        return Some(parts.join(", "));
    }
    let display = body.get("display_name")?.as_str()?;
    let short: Vec<&str> = display.split(',').map(str::trim).take(3).collect();
    (!short.is_empty() && !short[0].is_empty()).then(|| short.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn user_agent_identifies_the_service_without_a_personal_address() {
        assert!(USER_AGENT.starts_with("fleet-server/"));
        assert!(USER_AGENT.ends_with("(gps.nextlogsrl.com)"));
        assert!(!USER_AGENT.contains('@'));
    }

    #[test]
    fn short_addresses() {
        let body = json!({
            "display_name": "Avenida 16 de Julio, Centro, La Paz, Bolivia",
            "address": {"road": "Avenida 16 de Julio", "house_number": "1490",
                        "suburb": "Centro", "city": "La Paz", "country": "Bolivia"}
        });
        assert_eq!(
            short_address(&body).as_deref(),
            Some("Avenida 16 de Julio 1490, Centro, La Paz")
        );
        let body = json!({"display_name": "Calle 21, San Miguel, La Paz, Bolivia"});
        assert_eq!(
            short_address(&body).as_deref(),
            Some("Calle 21, San Miguel, La Paz")
        );
        assert_eq!(short_address(&json!({"error": "Unable to geocode"})), None);
        assert_eq!(short_address(&json!({})), None);
    }
}
