//! Devices, connection state and the quarantine of unknown IMEIs.

use chrono::{DateTime, Utc};
use sqlx::types::Json;

use crate::{Device, DevicePatch, NewDevice, QuarantineEntry, Result, Store};

/// Device columns plus the latest position (by device time) and the latest
/// status (by time, with the latest 0x94 external voltage merged in), each as
/// JSON. Both subqueries are single index probes per device.
const DEVICE_SELECT: &str = "
    SELECT d.id, d.imei, d.name, d.plate, d.sim_phone, d.iccid, d.imsi, d.operator, d.notes,
           d.online, d.last_seen_at, d.last_login_at, d.firmware_version, d.profile,
           d.profile_updated_at, d.profile_applied_at, d.created_at,
           (SELECT to_jsonb(p) FROM positions p
             WHERE p.device_id = d.id
             ORDER BY p.device_time DESC, p.serial DESC LIMIT 1) AS last_position,
           (SELECT to_jsonb(s) || jsonb_build_object(
                       'external_voltage', COALESCE(s.external_voltage, d.external_voltage))
              FROM device_status s
             WHERE s.device_id = d.id
             ORDER BY s.time DESC, s.id DESC LIMIT 1) AS status
      FROM devices d";

impl Store {
    /// Registers a device. Its IMEI leaves the quarantine. An IMEI that is not
    /// 15 digits is [`crate::StoreError::Invalid`]; a registered one is
    /// [`crate::StoreError::Conflict`] (`devices_imei_key`).
    pub async fn create_device(&self, new: &NewDevice) -> Result<Device> {
        let mut tx = self.pool.begin().await?;
        let sql = match new.profile {
            Some(_) => {
                "INSERT INTO devices (imei, name, plate, sim_phone, operator, notes, profile)
                 VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id"
            }
            // Column default = ConfigProfile::default().
            None => {
                "INSERT INTO devices (imei, name, plate, sim_phone, operator, notes)
                 VALUES ($1, $2, $3, $4, $5, $6) RETURNING id"
            }
        };
        let mut query = sqlx::query_scalar::<_, i64>(sql)
            .bind(&new.imei)
            .bind(&new.name)
            .bind(&new.plate)
            .bind(&new.sim_phone)
            .bind(&new.operator)
            .bind(&new.notes);
        if let Some(profile) = &new.profile {
            query = query.bind(Json(profile));
        }
        let id = query.fetch_one(&mut *tx).await?;
        sqlx::query("DELETE FROM quarantine WHERE imei = $1")
            .bind(&new.imei)
            .execute(&mut *tx)
            .await?;
        let device = sqlx::query_as::<_, Device>(&format!("{DEVICE_SELECT} WHERE d.id = $1"))
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(device)
    }

    pub async fn device(&self, id: i64) -> Result<Option<Device>> {
        let device = sqlx::query_as::<_, Device>(&format!("{DEVICE_SELECT} WHERE d.id = $1"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(device)
    }

    pub async fn device_by_imei(&self, imei: &str) -> Result<Option<Device>> {
        let device = sqlx::query_as::<_, Device>(&format!("{DEVICE_SELECT} WHERE d.imei = $1"))
            .bind(imei)
            .fetch_optional(&self.pool)
            .await?;
        Ok(device)
    }

    /// Every device with its latest position and status, ordered by name.
    pub async fn list_devices(&self) -> Result<Vec<Device>> {
        let devices =
            sqlx::query_as::<_, Device>(&format!("{DEVICE_SELECT} ORDER BY d.name, d.id"))
                .fetch_all(&self.pool)
                .await?;
        Ok(devices)
    }

    /// Applies a partial update. A changed profile moves `profile_updated_at`,
    /// which makes [`Device::profile_pending`] true. `None` if no such device.
    pub async fn update_device(&self, id: i64, patch: &DevicePatch) -> Result<Option<Device>> {
        let done = sqlx::query(
            "UPDATE devices SET
                 imei = COALESCE($2, imei),
                 name = COALESCE($3, name),
                 plate = COALESCE($4, plate),
                 sim_phone = COALESCE($5, sim_phone),
                 operator = COALESCE($6, operator),
                 notes = COALESCE($7, notes),
                 profile_updated_at = CASE WHEN $8::jsonb IS NOT NULL AND $8::jsonb IS DISTINCT FROM profile
                                           THEN now() ELSE profile_updated_at END,
                 profile = COALESCE($8, profile)
             WHERE id = $1",
        )
        .bind(id)
        .bind(&patch.imei)
        .bind(&patch.name)
        .bind(&patch.plate)
        .bind(&patch.sim_phone)
        .bind(&patch.operator)
        .bind(&patch.notes)
        .bind(patch.profile.as_ref().map(Json))
        .execute(&self.pool)
        .await?;
        if done.rows_affected() == 0 {
            return Ok(None);
        }
        self.device(id).await
    }

    /// Deletes a device with its positions, status, events, commands and
    /// geofence state, and removes it from geofence device lists. Raw packets
    /// are kept (they are keyed by IMEI).
    pub async fn delete_device(&self, id: i64) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE geofences SET device_ids = array_remove(device_ids, $1), updated_at = now()
             WHERE $1 = ANY (device_ids)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        let done = sqlx::query("DELETE FROM devices WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(done.rows_affected() > 0)
    }

    /// A login packet: online, `last_login_at = at`, `last_seen_at` advanced.
    pub async fn record_device_login(&self, id: i64, at: DateTime<Utc>) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE devices SET online = true, last_login_at = $2,
                    last_seen_at = GREATEST(last_seen_at, $2)
             WHERE id = $1",
        )
        .bind(id)
        .bind(at)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Sets the online flag; going online also advances `last_seen_at`.
    pub async fn set_device_online(
        &self,
        id: i64,
        online: bool,
        at: DateTime<Utc>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE devices SET online = $2,
                    last_seen_at = CASE WHEN $2 THEN GREATEST(last_seen_at, $3) ELSE last_seen_at END
             WHERE id = $1",
        )
        .bind(id)
        .bind(online)
        .bind(at)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Advances `last_seen_at` (never moves it back).
    pub async fn touch_device(&self, id: i64, at: DateTime<Utc>) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE devices SET last_seen_at = GREATEST(last_seen_at, $2) WHERE id = $1",
        )
        .bind(id)
        .bind(at)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Marks every device offline (server start). Returns how many were online.
    pub async fn mark_all_devices_offline(&self) -> Result<u64> {
        let done = sqlx::query("UPDATE devices SET online = false WHERE online")
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Stores the ICCID / IMSI reported by the device; `None` keeps the value.
    pub async fn set_device_sim_info(
        &self,
        id: i64,
        iccid: Option<&str>,
        imsi: Option<&str>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE devices SET iccid = COALESCE($2, iccid), imsi = COALESCE($3, imsi) WHERE id = $1",
        )
        .bind(id)
        .bind(iccid)
        .bind(imsi)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn set_device_firmware(&self, id: i64, version: &str) -> Result<bool> {
        let done = sqlx::query("UPDATE devices SET firmware_version = $2 WHERE id = $1")
            .bind(id)
            .bind(version)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Records that the whole current profile was applied at `at`.
    pub async fn mark_profile_applied(&self, id: i64, at: DateTime<Utc>) -> Result<bool> {
        let done = sqlx::query("UPDATE devices SET profile_applied_at = $2 WHERE id = $1")
            .bind(id)
            .bind(at)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Stores a 0x94 external voltage report (volts). Older reports than the
    /// stored one are ignored (returns `false`). The latest status read
    /// merges this value when the status row itself has none.
    pub async fn record_external_voltage(
        &self,
        id: i64,
        volts: f64,
        at: DateTime<Utc>,
    ) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE devices SET external_voltage = $2, external_voltage_at = $3
             WHERE id = $1 AND (external_voltage_at IS NULL OR external_voltage_at <= $3)",
        )
        .bind(id)
        .bind(volts)
        .bind(at)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Counts a packet from an unknown IMEI.
    pub async fn quarantine_packet(
        &self,
        imei: &str,
        remote_addr: Option<&str>,
        at: DateTime<Utc>,
    ) -> Result<QuarantineEntry> {
        let entry = sqlx::query_as::<_, QuarantineEntry>(
            "INSERT INTO quarantine (imei, first_seen, last_seen, packet_count, remote_addr)
             VALUES ($1, $2, $2, 1, $3)
             ON CONFLICT (imei) DO UPDATE SET
                 first_seen = LEAST(quarantine.first_seen, EXCLUDED.first_seen),
                 last_seen = GREATEST(quarantine.last_seen, EXCLUDED.last_seen),
                 packet_count = quarantine.packet_count + 1,
                 remote_addr = COALESCE(EXCLUDED.remote_addr, quarantine.remote_addr)
             RETURNING imei, first_seen, last_seen, packet_count, remote_addr",
        )
        .bind(imei)
        .bind(at)
        .bind(remote_addr)
        .fetch_one(&self.pool)
        .await?;
        Ok(entry)
    }

    /// Like [`Store::quarantine_packet`], but only while the IMEI is not
    /// registered (`None` otherwise). The check and the write are one
    /// statement, so a packet processed while the device is being registered
    /// does not put a registered IMEI back into the quarantine.
    pub async fn quarantine_unregistered_packet(
        &self,
        imei: &str,
        remote_addr: Option<&str>,
        at: DateTime<Utc>,
    ) -> Result<Option<QuarantineEntry>> {
        let entry = sqlx::query_as::<_, QuarantineEntry>(
            "INSERT INTO quarantine (imei, first_seen, last_seen, packet_count, remote_addr)
             SELECT $1, $2, $2, 1, $3
              WHERE NOT EXISTS (SELECT 1 FROM devices WHERE imei = $1)
             ON CONFLICT (imei) DO UPDATE SET
                 first_seen = LEAST(quarantine.first_seen, EXCLUDED.first_seen),
                 last_seen = GREATEST(quarantine.last_seen, EXCLUDED.last_seen),
                 packet_count = quarantine.packet_count + 1,
                 remote_addr = COALESCE(EXCLUDED.remote_addr, quarantine.remote_addr)
             RETURNING imei, first_seen, last_seen, packet_count, remote_addr",
        )
        .bind(imei)
        .bind(at)
        .bind(remote_addr)
        .fetch_optional(&self.pool)
        .await?;
        Ok(entry)
    }

    /// Quarantined IMEIs, most recently seen first.
    pub async fn list_quarantine(&self) -> Result<Vec<QuarantineEntry>> {
        let entries = sqlx::query_as::<_, QuarantineEntry>(
            "SELECT imei, first_seen, last_seen, packet_count, remote_addr
             FROM quarantine ORDER BY last_seen DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(entries)
    }

    pub async fn delete_quarantine(&self, imei: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM quarantine WHERE imei = $1")
            .bind(imei)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
