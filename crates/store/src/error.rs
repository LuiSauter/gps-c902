//! Store error type.

/// Result alias used by every [`crate::Store`] method.
pub type Result<T, E = StoreError> = std::result::Result<T, E>;

/// Errors returned by the store. Constraint violations are classified so the
/// API layer can map them to HTTP status codes (`409`, `422`) without parsing
/// database messages.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A unique constraint was violated (HTTP `409`). `constraint` names it,
    /// for example `users_username_key` or `devices_imei_key`.
    #[error("conflict on {constraint}")]
    Conflict { constraint: String },
    /// A check, not-null, foreign-key or format constraint rejected the data
    /// (HTTP `422`/`400`).
    #[error("invalid data: {0}")]
    Invalid(String),
    /// A row that must exist was not found.
    #[error("not found")]
    NotFound,
    /// Applying migrations failed.
    #[error("migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// Reading an import file failed.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// Any other database error (connection, decode, ...).
    #[error("database error: {0}")]
    Database(sqlx::Error),
}

impl From<sqlx::Error> for StoreError {
    fn from(err: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &err {
            match db.code().as_deref() {
                // unique_violation
                Some("23505") => {
                    return StoreError::Conflict {
                        constraint: db.constraint().unwrap_or("unique").to_owned(),
                    };
                }
                // check, not-null, foreign-key violations, bad text representation,
                // numeric out of range, string too long
                Some("23514" | "23502" | "23503" | "22P02" | "22003" | "22001") => {
                    return StoreError::Invalid(db.message().to_owned());
                }
                _ => {}
            }
        }
        if matches!(err, sqlx::Error::RowNotFound) {
            return StoreError::NotFound;
        }
        StoreError::Database(err)
    }
}
