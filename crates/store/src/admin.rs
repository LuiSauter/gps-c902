//! Settings, push subscriptions, the geocoding cache and the audit log.

use chrono::{DateTime, Utc};

use crate::{AuditEntry, NewAudit, PushSubscription, Result, Settings, SettingsPatch, Store};

const SETTINGS_COLUMNS: &str = "engine_cut_max_speed_kmh, command_password, apn, server_domain,
     server_port, harsh_accel_kmh_per_s, harsh_brake_kmh_per_s, stop_speed_kmh,
     min_stop_minutes, idle_minutes, continuous_driving_minutes, maintenance_interval_km";
const PUSH_COLUMNS: &str = "id, user_id, endpoint, p256dh, auth, created_at";
const AUDIT_COLUMNS: &str = "id, time, username, action, target, details";

/// Decimal places of the geocoding cache key (4 = about 11 m).
pub const GEOCODE_DECIMALS: i32 = 4;

/// Cache key of a coordinate: lat/lon rounded to [`GEOCODE_DECIMALS`].
pub fn geocode_key(lat: f64, lon: f64) -> (i32, i32) {
    let scale = 10f64.powi(GEOCODE_DECIMALS);
    // Rounded values are within ±1.8e6, far inside i32.
    ((lat * scale).round() as i32, (lon * scale).round() as i32)
}

impl Store {
    /// The single settings row.
    pub async fn settings(&self) -> Result<Settings> {
        let settings =
            sqlx::query_as::<_, Settings>(&format!("SELECT {SETTINGS_COLUMNS} FROM settings"))
                .fetch_one(&self.pool)
                .await?;
        Ok(settings)
    }

    /// Applies a partial update; a rejected value changes nothing.
    pub async fn update_settings(&self, patch: &SettingsPatch) -> Result<Settings> {
        let settings = sqlx::query_as::<_, Settings>(&format!(
            "UPDATE settings SET
                 engine_cut_max_speed_kmh = COALESCE($1, engine_cut_max_speed_kmh),
                 command_password = COALESCE($2, command_password),
                 apn = COALESCE($3, apn),
                 server_domain = COALESCE($4, server_domain),
                 server_port = COALESCE($5, server_port),
                 harsh_accel_kmh_per_s = COALESCE($6, harsh_accel_kmh_per_s),
                 harsh_brake_kmh_per_s = COALESCE($7, harsh_brake_kmh_per_s),
                 stop_speed_kmh = COALESCE($8, stop_speed_kmh),
                 min_stop_minutes = COALESCE($9, min_stop_minutes),
                 idle_minutes = COALESCE($10, idle_minutes),
                 continuous_driving_minutes = COALESCE($11, continuous_driving_minutes),
                 maintenance_interval_km = COALESCE($12, maintenance_interval_km),
                 updated_at = now()
             RETURNING {SETTINGS_COLUMNS}"
        ))
        .bind(patch.engine_cut_max_speed_kmh)
        .bind(&patch.command_password)
        .bind(&patch.apn)
        .bind(&patch.server_domain)
        .bind(patch.server_port)
        .bind(patch.harsh_accel_kmh_per_s)
        .bind(patch.harsh_brake_kmh_per_s)
        .bind(patch.stop_speed_kmh)
        .bind(patch.min_stop_minutes)
        .bind(patch.idle_minutes)
        .bind(patch.continuous_driving_minutes)
        .bind(patch.maintenance_interval_km)
        .fetch_one(&self.pool)
        .await?;
        Ok(settings)
    }

    /// Stores a browser subscription; an existing endpoint is reassigned to
    /// `user_id` with the new keys.
    pub async fn upsert_push_subscription(
        &self,
        user_id: i64,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
    ) -> Result<PushSubscription> {
        let sub = sqlx::query_as::<_, PushSubscription>(&format!(
            "INSERT INTO push_subscriptions (user_id, endpoint, p256dh, auth) VALUES ($1, $2, $3, $4)
             ON CONFLICT (endpoint) DO UPDATE SET
                 user_id = EXCLUDED.user_id, p256dh = EXCLUDED.p256dh, auth = EXCLUDED.auth
             RETURNING {PUSH_COLUMNS}"
        ))
        .bind(user_id)
        .bind(endpoint)
        .bind(p256dh)
        .bind(auth)
        .fetch_one(&self.pool)
        .await?;
        Ok(sub)
    }

    /// Removes a subscription (unsubscribe, or the push service answered 404/410).
    pub async fn delete_push_subscription(&self, endpoint: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM push_subscriptions WHERE endpoint = $1")
            .bind(endpoint)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn list_push_subscriptions(&self) -> Result<Vec<PushSubscription>> {
        let subs = sqlx::query_as::<_, PushSubscription>(&format!(
            "SELECT {PUSH_COLUMNS} FROM push_subscriptions ORDER BY id"
        ))
        .fetch_all(&self.pool)
        .await?;
        Ok(subs)
    }

    pub async fn user_push_subscriptions(&self, user_id: i64) -> Result<Vec<PushSubscription>> {
        let subs = sqlx::query_as::<_, PushSubscription>(&format!(
            "SELECT {PUSH_COLUMNS} FROM push_subscriptions WHERE user_id = $1 ORDER BY id"
        ))
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(subs)
    }

    /// Cached address for the rounded coordinate ([`geocode_key`]).
    pub async fn geocode_lookup(&self, lat: f64, lon: f64) -> Result<Option<String>> {
        let (lat_key, lon_key) = geocode_key(lat, lon);
        let address = sqlx::query_scalar(
            "SELECT address FROM geocode_cache WHERE lat_key = $1 AND lon_key = $2",
        )
        .bind(lat_key)
        .bind(lon_key)
        .fetch_optional(&self.pool)
        .await?;
        Ok(address)
    }

    /// Caches an address for the rounded coordinate (replaces an older one).
    pub async fn geocode_store(&self, lat: f64, lon: f64, address: &str) -> Result<()> {
        let (lat_key, lon_key) = geocode_key(lat, lon);
        sqlx::query(
            "INSERT INTO geocode_cache (lat_key, lon_key, address) VALUES ($1, $2, $3)
             ON CONFLICT (lat_key, lon_key) DO UPDATE SET address = EXCLUDED.address, created_at = now()",
        )
        .bind(lat_key)
        .bind(lon_key)
        .bind(address)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn insert_audit(&self, entry: &NewAudit) -> Result<AuditEntry> {
        let entry = sqlx::query_as::<_, AuditEntry>(&format!(
            "INSERT INTO audit_log (time, username, action, target, details) VALUES ($1, $2, $3, $4, $5)
             RETURNING {AUDIT_COLUMNS}"
        ))
        .bind(entry.time)
        .bind(&entry.username)
        .bind(&entry.action)
        .bind(&entry.target)
        .bind(&entry.details)
        .fetch_one(&self.pool)
        .await?;
        Ok(entry)
    }

    /// Audit entries in `[from, to)`, newest first.
    pub async fn list_audit(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<AuditEntry>> {
        let entries = sqlx::query_as::<_, AuditEntry>(&format!(
            "SELECT {AUDIT_COLUMNS} FROM audit_log WHERE time >= $1 AND time < $2
             ORDER BY time DESC, id DESC LIMIT $3"
        ))
        .bind(from)
        .bind(to)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geocode_key_rounds_to_four_decimals() {
        assert_eq!(geocode_key(-16.500_01, -68.150_04), (-165_000, -681_500));
        assert_eq!(geocode_key(-16.499_96, -68.149_96), (-165_000, -681_500));
        assert_ne!(geocode_key(-16.5001, -68.15), geocode_key(-16.5, -68.15));
    }
}
