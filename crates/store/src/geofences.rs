//! Geofences (geometry checks run in Rust, D13) and per-device inside/outside state.

use chrono::{DateTime, Utc};
use sqlx::types::Json;

use crate::{Geofence, GeofenceInput, GeofenceState, Result, Store};

const GEOFENCE_COLUMNS: &str =
    "id, name, kind, coordinates, center_lat, center_lon, radius_m, color, device_ids";

impl Store {
    /// Creates a geofence. A polygon needs at least 3 points and no center; a
    /// circle needs a center and a positive radius (else
    /// [`crate::StoreError::Invalid`]).
    pub async fn create_geofence(&self, g: &GeofenceInput) -> Result<Geofence> {
        let geofence = sqlx::query_as::<_, Geofence>(&format!(
            "INSERT INTO geofences (name, kind, coordinates, center_lat, center_lon, radius_m, color, device_ids)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING {GEOFENCE_COLUMNS}"
        ))
        .bind(&g.name)
        .bind(g.kind)
        .bind(Json(&g.coordinates))
        .bind(g.center.map(|c| c.lat))
        .bind(g.center.map(|c| c.lon))
        .bind(g.radius_m)
        .bind(&g.color)
        .bind(&g.device_ids)
        .fetch_one(&self.pool)
        .await?;
        Ok(geofence)
    }

    pub async fn geofence(&self, id: i64) -> Result<Option<Geofence>> {
        let geofence = sqlx::query_as::<_, Geofence>(&format!(
            "SELECT {GEOFENCE_COLUMNS} FROM geofences WHERE id = $1"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(geofence)
    }

    /// All geofences ordered by name.
    pub async fn list_geofences(&self) -> Result<Vec<Geofence>> {
        let geofences = sqlx::query_as::<_, Geofence>(&format!(
            "SELECT {GEOFENCE_COLUMNS} FROM geofences ORDER BY name, id"
        ))
        .fetch_all(&self.pool)
        .await?;
        Ok(geofences)
    }

    /// Replaces every field of a geofence (merge a partial `PATCH` into the
    /// current [`GeofenceInput`] first). `None` if no such geofence.
    pub async fn update_geofence(&self, id: i64, g: &GeofenceInput) -> Result<Option<Geofence>> {
        let geofence = sqlx::query_as::<_, Geofence>(&format!(
            "UPDATE geofences SET name = $2, kind = $3, coordinates = $4, center_lat = $5, center_lon = $6,
                 radius_m = $7, color = $8, device_ids = $9, updated_at = now()
             WHERE id = $1 RETURNING {GEOFENCE_COLUMNS}"
        ))
        .bind(id)
        .bind(&g.name)
        .bind(g.kind)
        .bind(Json(&g.coordinates))
        .bind(g.center.map(|c| c.lat))
        .bind(g.center.map(|c| c.lon))
        .bind(g.radius_m)
        .bind(&g.color)
        .bind(&g.device_ids)
        .fetch_optional(&self.pool)
        .await?;
        Ok(geofence)
    }

    /// Deletes a geofence and its per-device state.
    pub async fn delete_geofence(&self, id: i64) -> Result<bool> {
        let done = sqlx::query("DELETE FROM geofences WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Inside/outside state of a device for every geofence it was checked against.
    pub async fn geofence_states(&self, device_id: i64) -> Result<Vec<GeofenceState>> {
        let states = sqlx::query_as::<_, GeofenceState>(
            "SELECT device_id, geofence_id, inside, since FROM geofence_state
             WHERE device_id = $1 ORDER BY geofence_id",
        )
        .bind(device_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(states)
    }

    /// Records whether a device is inside a geofence and returns the previous
    /// value (`None` = first observation). `since` only moves on a change, so
    /// `Some(prev) != inside` is an enter/exit transition.
    pub async fn set_geofence_state(
        &self,
        device_id: i64,
        geofence_id: i64,
        inside: bool,
        at: DateTime<Utc>,
    ) -> Result<Option<bool>> {
        let previous: Option<bool> = sqlx::query_scalar(
            "WITH prev AS (
                 SELECT inside FROM geofence_state WHERE device_id = $1 AND geofence_id = $2),
             up AS (
                 INSERT INTO geofence_state (device_id, geofence_id, inside, since)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (device_id, geofence_id) DO UPDATE SET
                     since = CASE WHEN geofence_state.inside = EXCLUDED.inside
                                  THEN geofence_state.since ELSE EXCLUDED.since END,
                     inside = EXCLUDED.inside
                 RETURNING 1)
             SELECT (SELECT inside FROM prev) FROM up",
        )
        .bind(device_id)
        .bind(geofence_id)
        .bind(inside)
        .bind(at)
        .fetch_one(&self.pool)
        .await?;
        Ok(previous)
    }
}
