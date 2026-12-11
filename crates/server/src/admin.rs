//! First operator and the `create-user` subcommand.
//!
//! The first-operator bootstrap lives only in [`ensure_first_admin`] so the way it is
//! configured can change in one place.

use store::{Role, Store, StoreError, User};

use crate::config::{Config, ENV_ADMIN_EMAIL, ENV_ADMIN_PASSWORD};

/// What [`ensure_first_admin`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstAdmin {
    /// Neither `ADMIN_EMAIL` nor `ADMIN_PASSWORD` is set.
    NotConfigured,
    /// Only one of the two is set: a warning was logged and nothing was created.
    Incomplete {
        /// The variable that is missing.
        missing: &'static str,
    },
    /// A user with that e-mail already exists; it was left unchanged.
    Exists,
    /// The operator was created.
    Created(User),
}

/// Creates the operator `ADMIN_EMAIL` with the password `ADMIN_PASSWORD` when no user
/// has that e-mail yet (letter case ignored). An existing user is never changed, so a
/// password changed from the web survives restarts. With only one of the two variables
/// set it logs a warning and skips. An invalid e-mail or a password shorter than 8
/// characters is an error that names the variable.
pub async fn ensure_first_admin(store: &Store, config: &Config) -> anyhow::Result<FirstAdmin> {
    let (email, password) = match (&config.admin_email, &config.admin_password) {
        (None, None) => return Ok(FirstAdmin::NotConfigured),
        (Some(_), None) | (None, Some(_)) => {
            let missing = if config.admin_email.is_none() {
                ENV_ADMIN_EMAIL
            } else {
                ENV_ADMIN_PASSWORD
            };
            tracing::warn!(
                missing,
                "{ENV_ADMIN_EMAIL} and {ENV_ADMIN_PASSWORD} must be set together; first operator skipped"
            );
            return Ok(FirstAdmin::Incomplete { missing });
        }
        (Some(email), Some(password)) => (email, password),
    };
    api::check_email(email).map_err(|e| anyhow::anyhow!("{ENV_ADMIN_EMAIL}: {}", e.message))?;
    api::check_password(password)
        .map_err(|e| anyhow::anyhow!("{ENV_ADMIN_PASSWORD}: {}", e.message))?;
    let created = api::bootstrap_admin(store, email, password)
        .await
        .map_err(|e| anyhow::anyhow!("first operator from {ENV_ADMIN_EMAIL}: {}", e.message))?;
    Ok(match created {
        Some(user) => {
            tracing::info!(email = %user.email, "first operator created from {ENV_ADMIN_EMAIL}");
            FirstAdmin::Created(user)
        }
        None => {
            tracing::info!(
                email = %api::normalize_email(email),
                "{ENV_ADMIN_EMAIL} already exists; left unchanged"
            );
            FirstAdmin::Exists
        }
    })
}

/// `fleet-server create-user`: validates like the API (a valid e-mail, stored in lower
/// case; password at least 8 characters) and stores an argon2id hash.
pub async fn create_user(
    store: &Store,
    email: &str,
    password: &str,
    role: Role,
) -> anyhow::Result<User> {
    let email = api::check_email(email).map_err(|e| anyhow::anyhow!(e.message))?;
    api::check_password(password).map_err(|e| anyhow::anyhow!(e.message))?;
    let password = password.to_owned();
    let hash = tokio::task::spawn_blocking(move || api::hash_password(&password)).await??;
    match store.create_user(&email, &hash, role).await {
        Ok(user) => Ok(user),
        Err(StoreError::Conflict { .. }) => anyhow::bail!("e-mail {email:?} is taken"),
        Err(e) => Err(e.into()),
    }
}
