//! Users and login sessions. Password and token hashing happen in the server.

use chrono::{DateTime, Utc};
use sqlx::Row;

use crate::{Result, Role, Session, SessionWithUser, Store, User, UserCredentials};

const USER_COLUMNS: &str = "id, email, role, created_at";

impl Store {
    /// Creates a user. An e-mail that is already taken (in any letter case) is
    /// [`crate::StoreError::Conflict`] (`users_email_key`); one without the basic
    /// e-mail shape is [`crate::StoreError::Invalid`]. The API normalizes the address
    /// before calling this.
    pub async fn create_user(&self, email: &str, password_hash: &str, role: Role) -> Result<User> {
        let user = sqlx::query_as::<_, User>(&format!(
            "INSERT INTO users (email, password_hash, role) VALUES ($1, $2, $3)
             RETURNING {USER_COLUMNS}"
        ))
        .bind(email)
        .bind(password_hash)
        .bind(role)
        .fetch_one(&self.pool)
        .await?;
        Ok(user)
    }

    pub async fn user(&self, id: i64) -> Result<Option<User>> {
        let user =
            sqlx::query_as::<_, User>(&format!("SELECT {USER_COLUMNS} FROM users WHERE id = $1"))
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(user)
    }

    /// The user with this e-mail, ignoring letter case.
    pub async fn user_by_email(&self, email: &str) -> Result<Option<User>> {
        let user = sqlx::query_as::<_, User>(&format!(
            "SELECT {USER_COLUMNS} FROM users WHERE lower(email) = lower($1)"
        ))
        .bind(email)
        .fetch_optional(&self.pool)
        .await?;
        Ok(user)
    }

    /// The user and its password hash, for login. The e-mail is matched ignoring
    /// letter case.
    pub async fn user_credentials(&self, email: &str) -> Result<Option<UserCredentials>> {
        let creds = sqlx::query_as::<_, UserCredentials>(&format!(
            "SELECT {USER_COLUMNS}, password_hash FROM users WHERE lower(email) = lower($1)"
        ))
        .bind(email)
        .fetch_optional(&self.pool)
        .await?;
        Ok(creds)
    }

    /// All users ordered by e-mail.
    pub async fn list_users(&self) -> Result<Vec<User>> {
        let users = sqlx::query_as::<_, User>(&format!(
            "SELECT {USER_COLUMNS} FROM users ORDER BY lower(email), id"
        ))
        .fetch_all(&self.pool)
        .await?;
        Ok(users)
    }

    /// Number of users.
    pub async fn count_users(&self) -> Result<i64> {
        let n = sqlx::query_scalar("SELECT count(*) FROM users")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    /// Changes the password hash and/or role. `None` if the user does not exist.
    pub async fn update_user(
        &self,
        id: i64,
        password_hash: Option<&str>,
        role: Option<Role>,
    ) -> Result<Option<User>> {
        let user = sqlx::query_as::<_, User>(&format!(
            "UPDATE users SET password_hash = COALESCE($2, password_hash), role = COALESCE($3, role)
             WHERE id = $1 RETURNING {USER_COLUMNS}"
        ))
        .bind(id)
        .bind(password_hash)
        .bind(role)
        .fetch_optional(&self.pool)
        .await?;
        Ok(user)
    }

    /// Deletes a user with its sessions and push subscriptions.
    pub async fn delete_user(&self, id: i64) -> Result<bool> {
        let done = sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn create_session(
        &self,
        user_id: i64,
        token_hash: &str,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Session> {
        let row = sqlx::query(
            "INSERT INTO sessions (token_hash, user_id, created_at, expires_at, last_seen_at)
             VALUES ($1, $2, $3, $4, $3)
             RETURNING id, user_id, created_at, expires_at, last_seen_at",
        )
        .bind(token_hash)
        .bind(user_id)
        .bind(now)
        .bind(expires_at)
        .fetch_one(&self.pool)
        .await?;
        Ok(Session {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            created_at: row.try_get("created_at")?,
            expires_at: row.try_get("expires_at")?,
            last_seen_at: row.try_get("last_seen_at")?,
        })
    }

    /// The unexpired session with this token hash and its user; records
    /// `now` as `last_seen_at`. `None` when unknown or expired.
    pub async fn session_by_token_hash(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<SessionWithUser>> {
        let found = sqlx::query_as::<_, SessionWithUser>(
            "UPDATE sessions s SET last_seen_at = $2
             FROM users u
             WHERE s.token_hash = $1 AND s.expires_at > $2 AND u.id = s.user_id
             RETURNING s.id AS session_id, s.user_id, s.created_at AS session_created_at,
                       s.expires_at, s.last_seen_at, u.email, u.role,
                       u.created_at AS user_created_at",
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        Ok(found)
    }

    /// Moves the expiry of a session (sliding expiry). `false` if unknown.
    pub async fn extend_session(
        &self,
        token_hash: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<bool> {
        let done = sqlx::query("UPDATE sessions SET expires_at = $2 WHERE token_hash = $1")
            .bind(token_hash)
            .bind(expires_at)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Logout.
    pub async fn delete_session(&self, token_hash: &str) -> Result<bool> {
        let done = sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(token_hash)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Ends every session of a user (password change, role change).
    pub async fn delete_user_sessions(&self, user_id: i64) -> Result<u64> {
        let done = sqlx::query("DELETE FROM sessions WHERE user_id = $1")
            .bind(user_id)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Removes sessions that expired at or before `now`.
    pub async fn delete_expired_sessions(&self, now: DateTime<Utc>) -> Result<u64> {
        let done = sqlx::query("DELETE FROM sessions WHERE expires_at <= $1")
            .bind(now)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }
}
