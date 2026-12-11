//! PostgreSQL storage for the fleet platform (task T4).
//!
//! [`Store`] wraps a connection pool and exposes a typed, async repository.
//! Queries are checked at runtime (`sqlx::query`/`query_as`), so building the
//! crate needs no database. The schema lives in `migrations/` and is embedded
//! in the binary; apply it with [`Store::migrate`].
//!
//! All times are `DateTime<Utc>`. Time ranges are half-open: `from` inclusive,
//! `to` exclusive.

mod admin;
mod cells;
mod commands;
mod devices;
mod error;
mod events;
mod geofences;
pub mod models;
mod telemetry;
mod users;

use sqlx::PgPool;
use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;

pub use admin::{GEOCODE_DECIMALS, geocode_key};
pub use error::{Result, StoreError};
pub use models::*;

/// The embedded schema migrations.
pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Typed repository over a PostgreSQL pool. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Store {
    pool: PgPool,
}

impl Store {
    /// Connects a pool of up to `max_connections` to `database_url`.
    pub async fn connect(database_url: &str, max_connections: u32) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .connect(database_url)
            .await?;
        Ok(Store { pool })
    }

    /// Wraps an existing pool.
    pub fn from_pool(pool: PgPool) -> Self {
        Store { pool }
    }

    /// The underlying pool, for health checks and tests.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Applies pending migrations. Safe to run on every start.
    pub async fn migrate(&self) -> Result<()> {
        MIGRATOR.run(&self.pool).await?;
        Ok(())
    }
}
