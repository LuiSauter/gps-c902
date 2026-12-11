//! Every new event goes through [`EventSink::emit`]: insert (de-duplicated by its key) →
//! publish `event` on the live hub → browser push for critical and warning events.

use api::{LiveHub, LiveMessage, PushSender};
use store::{Event, EventType, NewEvent, Severity, Store};

use crate::geocode::{GeocodeQueue, Job};

/// Converts a `rules` event type to the store's (same snake_case names).
pub fn store_event_type(t: rules::EventType) -> EventType {
    t.as_str().parse().unwrap_or(EventType::Other)
}

/// A `rules` event as a store event with a de-duplication key.
pub fn from_rules(e: &rules::NewEvent, dedup_key: Option<String>) -> NewEvent {
    NewEvent {
        device_id: e.device_id,
        time: e.time,
        event_type: store_event_type(e.event_type),
        lat: e.lat,
        lon: e.lon,
        details: e.details.clone(),
        dedup_key,
    }
}

/// Stores events and fans them out. Cheap to clone.
#[derive(Clone)]
pub struct EventSink {
    store: Store,
    /// `None` while reprocessing (no live clients, no push).
    live: Option<LiveHub>,
    push: Option<PushSender>,
    geocode: Option<GeocodeQueue>,
}

impl EventSink {
    /// The sink of the running server.
    pub fn live(
        store: Store,
        live: LiveHub,
        push: Option<PushSender>,
        geocode: Option<GeocodeQueue>,
    ) -> Self {
        EventSink {
            store,
            live: Some(live),
            push,
            geocode,
        }
    }

    /// A sink that only stores (reprocess).
    pub fn store_only(store: Store) -> Self {
        EventSink {
            store,
            live: None,
            push: None,
            geocode: None,
        }
    }

    /// Inserts the event; when it is new, publishes it, sends push for critical and
    /// warning events (in the background) and geocodes `position_id` if given. Returns
    /// `None` for a duplicate.
    pub async fn emit(
        &self,
        event: &NewEvent,
        position_id: Option<i64>,
    ) -> store::Result<Option<Event>> {
        let Some(stored) = self.store.insert_event(event).await? else {
            return Ok(None);
        };
        tracing::info!(device_id = stored.device_id, event = %stored.event_type,
            severity = %stored.severity, "event");
        if let Some(live) = &self.live {
            live.publish(LiveMessage::Event(stored.clone()));
        }
        if let Some(push) = &self.push
            && stored.severity != Severity::Info
        {
            let push = push.clone();
            let event = stored.clone();
            tokio::spawn(async move {
                let report = push.notify_event(&event).await;
                tracing::debug!(event_id = event.id, ?report, "push sent");
            });
        }
        if let (Some(geocode), Some(position_id), Some(lat), Some(lon)) =
            (&self.geocode, position_id, stored.lat, stored.lon)
        {
            geocode.push(Job {
                device_id: stored.device_id,
                position_id,
                lat,
                lon,
                event: true,
            });
        }
        Ok(Some(stored))
    }
}
