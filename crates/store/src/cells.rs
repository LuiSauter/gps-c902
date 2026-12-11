//! Cell tower locations for the LBS fallback (F03), imported from OpenCellID.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

use crate::{CellImportStats, CellTower, Result, Store};

/// Rows written per `INSERT` during an import.
const CELL_IMPORT_BATCH: usize = 5000;

/// One parsed OpenCellID line.
#[derive(Debug, Clone, PartialEq)]
struct CellRow {
    tower: CellTower,
    updated: Option<DateTime<Utc>>,
}

/// Outcome of parsing one data line.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Cell(CellRow),
    Filtered,
    Invalid,
}

/// Parses `radio,mcc,net,area,cell,unit,lon,lat,range,samples,changeable,created,updated,averageSignal`.
fn parse_line(line: &str, mcc_filter: Option<i32>) -> Line {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    if fields.len() < 10 {
        return Line::Invalid;
    }
    let Ok(mcc) = fields[1].parse::<i32>() else {
        return Line::Invalid;
    };
    if mcc_filter.is_some_and(|wanted| wanted != mcc) {
        return Line::Filtered;
    }
    let parsed = (|| {
        let lat: f64 = fields[7].parse().ok()?;
        let lon: f64 = fields[6].parse().ok()?;
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return None;
        }
        let updated = fields
            .get(12)
            .and_then(|s| s.parse::<i64>().ok())
            .and_then(|secs| DateTime::from_timestamp(secs, 0));
        Some(CellRow {
            tower: CellTower {
                mcc,
                mnc: fields[2].parse().ok()?,
                lac: fields[3].parse().ok()?,
                cell_id: fields[4].parse().ok()?,
                radio: fields[0].to_owned(),
                lat,
                lon,
                range_m: fields[8].parse().ok()?,
                samples: fields[9].parse().ok()?,
            },
            updated,
        })
    })();
    parsed.map_or(Line::Invalid, Line::Cell)
}

impl Store {
    /// The location of a serving cell, if known.
    pub async fn cell_tower(
        &self,
        mcc: i32,
        mnc: i32,
        lac: i32,
        cell_id: i64,
    ) -> Result<Option<CellTower>> {
        let tower = sqlx::query_as::<_, CellTower>(
            "SELECT mcc, mnc, lac, cell_id, radio, lat, lon, range_m, samples FROM cell_towers
             WHERE mcc = $1 AND mnc = $2 AND lac = $3 AND cell_id = $4",
        )
        .bind(mcc)
        .bind(mnc)
        .bind(lac)
        .bind(cell_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(tower)
    }

    /// Imports an OpenCellID CSV (header optional), keeping only rows of
    /// `mcc` when given (Bolivia: 736). Existing cells are updated. Runs in
    /// one transaction with batched multi-row inserts.
    pub async fn import_cell_towers<R: AsyncBufRead + Unpin>(
        &self,
        reader: R,
        mcc: Option<i32>,
    ) -> Result<CellImportStats> {
        let mut stats = CellImportStats::default();
        let mut tx = self.pool.begin().await?;
        let mut batch: BTreeMap<(i32, i32, i32, i64), CellRow> = BTreeMap::new();
        let mut lines = reader.lines();
        let mut first = true;
        while let Some(line) = lines.next_line().await? {
            let line = line.trim();
            let is_header = first && line.starts_with("radio");
            first = false;
            if line.is_empty() || is_header {
                continue;
            }
            stats.rows += 1;
            match parse_line(line, mcc) {
                Line::Cell(row) => {
                    let t = &row.tower;
                    batch.insert((t.mcc, t.mnc, t.lac, t.cell_id), row);
                    if batch.len() >= CELL_IMPORT_BATCH {
                        stats.imported += write_batch(&mut tx, std::mem::take(&mut batch)).await?;
                    }
                }
                Line::Filtered => stats.filtered += 1,
                Line::Invalid => stats.invalid += 1,
            }
        }
        if !batch.is_empty() {
            stats.imported += write_batch(&mut tx, batch).await?;
        }
        tx.commit().await?;
        Ok(stats)
    }
}

/// Upserts one batch (unique keys, so `ON CONFLICT` touches each row once).
async fn write_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    batch: BTreeMap<(i32, i32, i32, i64), CellRow>,
) -> Result<u64> {
    let rows: Vec<CellRow> = batch.into_values().collect();
    let col = |f: fn(&CellRow) -> i32| rows.iter().map(f).collect::<Vec<_>>();
    let done = sqlx::query(
        "INSERT INTO cell_towers (mcc, mnc, lac, cell_id, radio, lat, lon, range_m, samples, updated_at)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::int[], $4::bigint[], $5::text[],
                              $6::float8[], $7::float8[], $8::int[], $9::int[], $10::timestamptz[])
         ON CONFLICT (mcc, mnc, lac, cell_id) DO UPDATE SET
             radio = EXCLUDED.radio, lat = EXCLUDED.lat, lon = EXCLUDED.lon,
             range_m = EXCLUDED.range_m, samples = EXCLUDED.samples, updated_at = EXCLUDED.updated_at",
    )
    .bind(col(|r| r.tower.mcc))
    .bind(col(|r| r.tower.mnc))
    .bind(col(|r| r.tower.lac))
    .bind(rows.iter().map(|r| r.tower.cell_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.tower.radio.clone()).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.tower.lat).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.tower.lon).collect::<Vec<_>>())
    .bind(col(|r| r.tower.range_m))
    .bind(col(|r| r.tower.samples))
    .bind(rows.iter().map(|r| r.updated).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_filters_and_rejects_lines() {
        let line = "LTE,736,2,1001,123456,0,-68.15,-16.5,1000,12,1,1459813394,1600000000,0";
        let Line::Cell(row) = parse_line(line, Some(736)) else {
            panic!("cell")
        };
        assert_eq!(
            (
                row.tower.mcc,
                row.tower.mnc,
                row.tower.lac,
                row.tower.cell_id
            ),
            (736, 2, 1001, 123_456)
        );
        assert_eq!(
            (row.tower.lat, row.tower.lon, row.tower.range_m),
            (-16.5, -68.15, 1000)
        );
        assert_eq!(row.updated, DateTime::from_timestamp(1_600_000_000, 0));
        assert_eq!(parse_line(line, Some(724)), Line::Filtered);
        assert!(matches!(parse_line(line, None), Line::Cell(_)));
        assert_eq!(parse_line("LTE,736,2,1001", None), Line::Invalid);
        assert_eq!(
            parse_line("LTE,736,2,1001,1,0,-68,-95,1,1", None),
            Line::Invalid,
            "latitude out of range"
        );
    }
}
