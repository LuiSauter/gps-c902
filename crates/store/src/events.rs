//! Events (device alarms and server rules).

use chrono::{DateTime, Utc};

use crate::{Event, EventFilter, NewEvent, Result, Store};

const EVENT_COLUMNS: &str =
    "id, device_id, time, type, severity, lat, lon, details, dedup_key, created_at,
     acknowledged_at, acknowledged_by";

impl Store {
    /// Stores an event with the severity of its type. Returns `None` when an
    /// event of the same device with the same `dedup_key` already exists.
    pub async fn insert_event(&self, e: &NewEvent) -> Result<Option<Event>> {
        let event = sqlx::query_as::<_, Event>(&format!(
            "INSERT INTO events (device_id, time, type, severity, lat, lon, details, dedup_key)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT ON CONSTRAINT events_dedup_key DO NOTHING
             RETURNING {EVENT_COLUMNS}"
        ))
        .bind(e.device_id)
        .bind(e.time)
        .bind(e.event_type)
        .bind(e.event_type.severity())
        .bind(e.lat)
        .bind(e.lon)
        .bind(&e.details)
        .bind(&e.dedup_key)
        .fetch_optional(&self.pool)
        .await?;
        Ok(event)
    }

    pub async fn event(&self, id: i64) -> Result<Option<Event>> {
        let event = sqlx::query_as::<_, Event>(&format!(
            "SELECT {EVENT_COLUMNS} FROM events WHERE id = $1"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(event)
    }

    /// Events in `[from, to)` matching the filter, newest first.
    pub async fn list_events(&self, f: &EventFilter) -> Result<Vec<Event>> {
        let events = sqlx::query_as::<_, Event>(&format!(
            "SELECT {EVENT_COLUMNS} FROM events
             WHERE time >= $1 AND time < $2
               AND ($3::bigint IS NULL OR device_id = $3)
               AND ($4::text IS NULL OR type = $4)
               AND (NOT $5 OR acknowledged_at IS NULL)
             ORDER BY time DESC, id DESC
             LIMIT $6"
        ))
        .bind(f.from)
        .bind(f.to)
        .bind(f.device_id)
        .bind(f.event_type)
        .bind(f.unacknowledged_only)
        .bind(f.limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(events)
    }

    /// Acknowledges an event. The first acknowledgement wins; acknowledging
    /// again returns the event unchanged. `by` is the e-mail of the user.
    /// `None` if no such event.
    pub async fn acknowledge_event(
        &self,
        id: i64,
        by: &str,
        at: DateTime<Utc>,
    ) -> Result<Option<Event>> {
        let event = sqlx::query_as::<_, Event>(&format!(
            "UPDATE events SET acknowledged_at = COALESCE(acknowledged_at, $2),
                               acknowledged_by = COALESCE(acknowledged_by, $3)
             WHERE id = $1 RETURNING {EVENT_COLUMNS}"
        ))
        .bind(id)
        .bind(at)
        .bind(by)
        .fetch_optional(&self.pool)
        .await?;
        Ok(event)
    }
}
