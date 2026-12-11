//! First operator and the `create-user` subcommand.
//!
//! The first-operator bootstrap lives only in [`ensure_first_admin`] so the way it is
//! configured can change in one place.

use store::{Role, Store, StoreError, User};

use crate::config::Config;

/// Creates the operator from `FLEET_ADMIN_USERNAME` / `FLEET_ADMIN_PASSWORD` when both are
/// set and no user exists yet (an existing user is never changed). Returns the created
/// user.
pub async fn ensure_first_admin(store: &Store, config: &Config) -> anyhow::Result<Option<User>> {
    let Some((username, password)) = &config.admin else {
        return Ok(None);
    };
    let created = api::bootstrap_admin(store, username, password)
        .await
        .map_err(|e| anyhow::anyhow!("first operator from FLEET_ADMIN_*: {}", e.message))?;
    if let Some(user) = &created {
        tracing::info!(username = %user.username, "first operator created from FLEET_ADMIN_USERNAME");
    }
    Ok(created)
}

/// `fleet-server create-user`: validates like the API (username 3–32 letters, digits,
/// `.`, `_`, `-`; password at least 8 characters) and stores an argon2id hash.
pub async fn create_user(
    store: &Store,
    username: &str,
    password: &str,
    role: Role,
) -> anyhow::Result<User> {
    api::check_username(username).map_err(|e| anyhow::anyhow!(e.message))?;
    api::check_password(password).map_err(|e| anyhow::anyhow!(e.message))?;
    let password = password.to_owned();
    let hash = tokio::task::spawn_blocking(move || api::hash_password(&password)).await??;
    match store.create_user(username, &hash, role).await {
        Ok(user) => Ok(user),
        Err(StoreError::Conflict { .. }) => anyhow::bail!("username {username:?} is taken"),
        Err(e) => Err(e.into()),
    }
}
