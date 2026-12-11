//! Raw packets, positions and device status.

use chrono::{DateTime, Duration, Utc};

use sqlx::{FromRow, Row};

use crate::{
    DeviceStatus, NewPosition, NewRawPacket, NewStatus, Position, RawCursor, RawPacket, Result,
    Store, Upserted,
};

/// Decoded position columns rewritten by [`Store::upsert_position`]. `server_time`
/// (arrival) and a stored `address` are kept.
const POSITION_UPSERT_SET: &str = "
    lat = EXCLUDED.lat, lon = EXCLUDED.lon, speed_kmh = EXCLUDED.speed_kmh,
    course = EXCLUDED.course, satellites = EXCLUDED.satellites, valid_fix = EXCLUDED.valid_fix,
    source = EXCLUDED.source, acc = EXCLUDED.acc, mileage_km = EXCLUDED.mileage_km,
    reupload = EXCLUDED.reupload, upload_mode = EXCLUDED.upload_mode, mcc = EXCLUDED.mcc,
    mnc = EXCLUDED.mnc, lac = EXCLUDED.lac, cell_id = EXCLUDED.cell_id,
    address = COALESCE(EXCLUDED.address, positions.address)";

/// Decoded status columns rewritten by [`Store::upsert_status`].
const STATUS_UPSERT_SET: &str = "
    acc = EXCLUDED.acc, fuel_cut = EXCLUDED.fuel_cut, charging = EXCLUDED.charging,
    gps_tracking = EXCLUDED.gps_tracking, armed = EXCLUDED.armed,
    battery_level = EXCLUDED.battery_level, gsm_level = EXCLUDED.gsm_level,
    external_voltage = EXCLUDED.external_voltage";

const RAW_COLUMNS: &str = "id, imei, received_at, remote_addr, direction, bytes, decoded, error";

/// Status columns with the latest 0x94 external voltage (`d`) merged in.
const STATUS_COLUMNS: &str =
    "s.id, s.device_id, s.time, s.acc, s.fuel_cut, s.charging, s.gps_tracking,
     s.armed, s.battery_level, s.gsm_level,
     COALESCE(s.external_voltage, d.external_voltage) AS external_voltage, s.alarm_code";

/// Rows deleted per statement by the retention job, to keep locks short.
const RETENTION_BATCH: i64 = 10_000;

impl Store {
    /// Stores a raw frame and returns its id.
    pub async fn insert_raw_packet(&self, packet: &NewRawPacket) -> Result<i64> {
        let id = sqlx::query_scalar(
            "INSERT INTO raw_packets (imei, received_at, remote_addr, direction, bytes, decoded, error)
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
        )
        .bind(&packet.imei)
        .bind(packet.received_at)
        .bind(&packet.remote_addr)
        .bind(packet.direction)
        .bind(&packet.bytes)
        .bind(packet.decoded)
        .bind(&packet.error)
        .fetch_one(&self.pool)
        .await?;
        Ok(id)
    }

    /// Records the decoding outcome of a raw frame (pipeline or reprocess).
    pub async fn set_raw_packet_result(
        &self,
        id: i64,
        decoded: bool,
        error: Option<&str>,
    ) -> Result<bool> {
        let done = sqlx::query("UPDATE raw_packets SET decoded = $2, error = $3 WHERE id = $1")
            .bind(id)
            .bind(decoded)
            .bind(error)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// One page of raw frames received in `[from, to)`, ordered by
    /// `(received_at, id)`, starting after `after`. Pass the last packet's
    /// [`RawPacket::cursor`] to read the next page; an empty page is the end.
    pub async fn raw_packets_page(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        after: Option<RawCursor>,
        limit: i64,
    ) -> Result<Vec<RawPacket>> {
        let packets = match after {
            None => {
                sqlx::query_as::<_, RawPacket>(&format!(
                    "SELECT {RAW_COLUMNS} FROM raw_packets
                     WHERE received_at >= $1 AND received_at < $2
                     ORDER BY received_at, id LIMIT $3"
                ))
                .bind(from)
                .bind(to)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
            Some(cursor) => {
                sqlx::query_as::<_, RawPacket>(&format!(
                    "SELECT {RAW_COLUMNS} FROM raw_packets
                     WHERE received_at >= $1 AND received_at < $2 AND (received_at, id) > ($3, $4)
                     ORDER BY received_at, id LIMIT $5"
                ))
                .bind(from)
                .bind(to)
                .bind(cursor.received_at)
                .bind(cursor.id)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
        };
        Ok(packets)
    }

    /// Retention (D9): deletes raw frames received more than `days` days
    /// before `now`, in batches. Returns the number deleted.
    pub async fn delete_raw_packets_older_than(
        &self,
        days: u32,
        now: DateTime<Utc>,
    ) -> Result<u64> {
        let cutoff = now - Duration::days(i64::from(days));
        let mut total = 0;
        loop {
            let done = sqlx::query(
                "DELETE FROM raw_packets WHERE id IN (
                     SELECT id FROM raw_packets WHERE received_at < $1
                     ORDER BY received_at LIMIT $2)",
            )
            .bind(cutoff)
            .bind(RETENTION_BATCH)
            .execute(&self.pool)
            .await?;
            total += done.rows_affected();
            if done.rows_affected() < RETENTION_BATCH as u64 {
                return Ok(total);
            }
        }
    }

    /// Stores a position. Idempotent on `(device_id, device_time, serial)`:
    /// returns the new row, or `None` when it was already stored (replay).
    pub async fn insert_position(&self, p: &NewPosition) -> Result<Option<Position>> {
        let position = sqlx::query_as::<_, Position>(
            "INSERT INTO positions (device_id, device_time, server_time, lat, lon, speed_kmh, course,
                 satellites, valid_fix, source, acc, mileage_km, reupload, upload_mode, mcc, mnc, lac,
                 cell_id, address, serial)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                     $19, $20)
             ON CONFLICT ON CONSTRAINT positions_idempotency_key DO NOTHING
             RETURNING *",
        )
        .bind(p.device_id)
        .bind(p.device_time)
        .bind(p.server_time)
        .bind(p.lat)
        .bind(p.lon)
        .bind(p.speed_kmh)
        .bind(p.course)
        .bind(p.satellites)
        .bind(p.valid_fix)
        .bind(p.source)
        .bind(p.acc)
        .bind(p.mileage_km)
        .bind(p.reupload)
        .bind(p.upload_mode)
        .bind(p.mcc)
        .bind(p.mnc)
        .bind(p.lac)
        .bind(p.cell_id)
        .bind(&p.address)
        .bind(p.serial)
        .fetch_optional(&self.pool)
        .await?;
        Ok(position)
    }

    /// Stores a position or, when its `(device_id, device_time, serial)` key
    /// exists, rewrites the decoded fields of that row (reprocess after a
    /// parser fix, decision L18). The row id, `server_time` and a stored
    /// address are kept, so events and acknowledgements stay untouched.
    pub async fn upsert_position(&self, p: &NewPosition) -> Result<Upserted<Position>> {
        let row = sqlx::query(&format!(
            "INSERT INTO positions (device_id, device_time, server_time, lat, lon, speed_kmh, course,
                 satellites, valid_fix, source, acc, mileage_km, reupload, upload_mode, mcc, mnc, lac,
                 cell_id, address, serial)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                     $19, $20)
             ON CONFLICT ON CONSTRAINT positions_idempotency_key DO UPDATE SET {POSITION_UPSERT_SET}
             RETURNING *, (xmax = 0) AS inserted"
        ))
        .bind(p.device_id)
        .bind(p.device_time)
        .bind(p.server_time)
        .bind(p.lat)
        .bind(p.lon)
        .bind(p.speed_kmh)
        .bind(p.course)
        .bind(p.satellites)
        .bind(p.valid_fix)
        .bind(p.source)
        .bind(p.acc)
        .bind(p.mileage_km)
        .bind(p.reupload)
        .bind(p.upload_mode)
        .bind(p.mcc)
        .bind(p.mnc)
        .bind(p.lac)
        .bind(p.cell_id)
        .bind(&p.address)
        .bind(p.serial)
        .fetch_one(&self.pool)
        .await?;
        Ok(Upserted {
            row: Position::from_row(&row)?,
            inserted: row.try_get("inserted")?,
        })
    }

    /// `true` when the device has at least one stored position (its history;
    /// `DELETE /api/devices/{id}` refuses such devices, decision L18).
    pub async fn device_has_positions(&self, device_id: i64) -> Result<bool> {
        let exists =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM positions WHERE device_id = $1)")
                .bind(device_id)
                .fetch_one(&self.pool)
                .await?;
        Ok(exists)
    }

    /// Positions of a device with `device_time` in `[from, to)`, ordered by
    /// device time (design rule 3), so re-uploaded points fall into place.
    pub async fn positions(
        &self,
        device_id: i64,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<Position>> {
        let positions = sqlx::query_as::<_, Position>(
            "SELECT * FROM positions
             WHERE device_id = $1 AND device_time >= $2 AND device_time < $3
             ORDER BY device_time, serial",
        )
        .bind(device_id)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await?;
        Ok(positions)
    }

    /// The position with the newest device time.
    pub async fn latest_position(&self, device_id: i64) -> Result<Option<Position>> {
        let position = sqlx::query_as::<_, Position>(
            "SELECT * FROM positions WHERE device_id = $1
             ORDER BY device_time DESC, serial DESC LIMIT 1",
        )
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(position)
    }

    /// The latest position of every device that has one (live map); one
    /// index probe per device.
    pub async fn latest_positions(&self) -> Result<Vec<Position>> {
        let positions = sqlx::query_as::<_, Position>(
            "SELECT p.* FROM devices d
             CROSS JOIN LATERAL (
                 SELECT * FROM positions p WHERE p.device_id = d.id
                 ORDER BY p.device_time DESC, p.serial DESC LIMIT 1) p
             ORDER BY d.id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(positions)
    }

    /// Stores the reverse-geocoded address of a position.
    pub async fn set_position_address(&self, position_id: i64, address: &str) -> Result<bool> {
        let done = sqlx::query("UPDATE positions SET address = $2 WHERE id = $1")
            .bind(position_id)
            .bind(address)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Stores a status. Idempotent on `(device_id, time, alarm_code)`: returns
    /// the new row (external voltage merged as in [`Store::latest_status`]) or
    /// `None` on replay.
    pub async fn insert_status(&self, s: &NewStatus) -> Result<Option<DeviceStatus>> {
        let status = sqlx::query_as::<_, DeviceStatus>(&format!(
            "WITH s AS (
                 INSERT INTO device_status (device_id, time, acc, fuel_cut, charging, gps_tracking,
                     armed, battery_level, gsm_level, external_voltage, alarm_code)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                 ON CONFLICT (device_id, time, (COALESCE(alarm_code, -1))) DO NOTHING
                 RETURNING *)
             SELECT {STATUS_COLUMNS} FROM s JOIN devices d ON d.id = s.device_id"
        ))
        .bind(s.device_id)
        .bind(s.time)
        .bind(s.acc)
        .bind(s.fuel_cut)
        .bind(s.charging)
        .bind(s.gps_tracking)
        .bind(s.armed)
        .bind(s.battery_level)
        .bind(s.gsm_level)
        .bind(s.external_voltage)
        .bind(s.alarm_code)
        .fetch_optional(&self.pool)
        .await?;
        Ok(status)
    }

    /// Stores a status or, when its `(device_id, time, alarm_code)` key exists,
    /// rewrites the decoded fields of that row (reprocess, decision L18).
    pub async fn upsert_status(&self, s: &NewStatus) -> Result<Upserted<DeviceStatus>> {
        let row = sqlx::query(&format!(
            "WITH s AS (
                 INSERT INTO device_status (device_id, time, acc, fuel_cut, charging, gps_tracking,
                     armed, battery_level, gsm_level, external_voltage, alarm_code)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                 ON CONFLICT (device_id, time, (COALESCE(alarm_code, -1))) DO UPDATE SET {STATUS_UPSERT_SET}
                 RETURNING *, (xmax = 0) AS inserted)
             SELECT {STATUS_COLUMNS}, s.inserted FROM s JOIN devices d ON d.id = s.device_id"
        ))
        .bind(s.device_id)
        .bind(s.time)
        .bind(s.acc)
        .bind(s.fuel_cut)
        .bind(s.charging)
        .bind(s.gps_tracking)
        .bind(s.armed)
        .bind(s.battery_level)
        .bind(s.gsm_level)
        .bind(s.external_voltage)
        .bind(s.alarm_code)
        .fetch_one(&self.pool)
        .await?;
        Ok(Upserted {
            row: DeviceStatus::from_row(&row)?,
            inserted: row.try_get("inserted")?,
        })
    }

    /// The newest status of a device. When the row has no external voltage,
    /// the latest 0x94 report is used.
    pub async fn latest_status(&self, device_id: i64) -> Result<Option<DeviceStatus>> {
        let status = sqlx::query_as::<_, DeviceStatus>(&format!(
            "SELECT {STATUS_COLUMNS} FROM devices d
             CROSS JOIN LATERAL (
                 SELECT * FROM device_status s WHERE s.device_id = d.id
                 ORDER BY s.time DESC, s.id DESC LIMIT 1) s
             WHERE d.id = $1"
        ))
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(status)
    }

    /// The newest status of every device that has one.
    pub async fn latest_statuses(&self) -> Result<Vec<DeviceStatus>> {
        let statuses = sqlx::query_as::<_, DeviceStatus>(&format!(
            "SELECT {STATUS_COLUMNS} FROM devices d
             CROSS JOIN LATERAL (
                 SELECT * FROM device_status s WHERE s.device_id = d.id
                 ORDER BY s.time DESC, s.id DESC LIMIT 1) s
             ORDER BY d.id"
        ))
        .fetch_all(&self.pool)
        .await?;
        Ok(statuses)
    }
}
