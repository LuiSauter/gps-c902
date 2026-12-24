//! Commands as records (design rule 5): pending → sent → acknowledged,
//! failed or expired.

use chrono::{DateTime, Utc};

use crate::{
    Command, CommandOutcome, CommandStatus, ENGINE_COMMAND_KINDS, NewCommand, Result, Store,
    StoreError,
};

const COMMAND_COLUMNS: &str =
    "id, device_id, type, params, text, status, server_flag, requested_by, requested_at,
     sent_at, replied_at, reply, error, expires_at";

impl Store {
    /// Queues a command as `pending`.
    pub async fn create_command(&self, c: &NewCommand) -> Result<Command> {
        let command = sqlx::query_as::<_, Command>(&format!(
            "INSERT INTO commands (device_id, type, params, text, requested_by, requested_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(c.device_id)
        .bind(&c.kind)
        .bind(&c.params)
        .bind(&c.text)
        .bind(&c.requested_by)
        .bind(c.requested_at)
        .bind(c.expires_at)
        .fetch_one(&self.pool)
        .await?;
        Ok(command)
    }

    pub async fn command(&self, id: i64) -> Result<Option<Command>> {
        let command = sqlx::query_as::<_, Command>(&format!(
            "SELECT {COMMAND_COLUMNS} FROM commands WHERE id = $1"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(command)
    }

    /// The latest `limit` commands of a device, newest first.
    pub async fn list_device_commands(&self, device_id: i64, limit: i64) -> Result<Vec<Command>> {
        let commands = sqlx::query_as::<_, Command>(&format!(
            "SELECT {COMMAND_COLUMNS} FROM commands WHERE device_id = $1
             ORDER BY requested_at DESC, id DESC LIMIT $2"
        ))
        .bind(device_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(commands)
    }

    /// The oldest pending, unexpired command of a device (delivery order).
    pub async fn next_pending_command(
        &self,
        device_id: i64,
        now: DateTime<Utc>,
    ) -> Result<Option<Command>> {
        let command = sqlx::query_as::<_, Command>(&format!(
            "SELECT {COMMAND_COLUMNS} FROM commands
             WHERE device_id = $1 AND status = 'pending' AND expires_at > $2
             ORDER BY requested_at, id LIMIT 1"
        ))
        .bind(device_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        Ok(command)
    }

    /// A fresh GT06 server flag from a database sequence (1..=u32::MAX,
    /// cycling), so flags stay unique across restarts.
    pub async fn next_server_flag(&self) -> Result<u32> {
        let value: i64 = sqlx::query_scalar("SELECT nextval('command_server_flag_seq')")
            .fetch_one(&self.pool)
            .await?;
        u32::try_from(value)
            .map_err(|_| StoreError::Invalid(format!("server flag out of range: {value}")))
    }

    /// `pending` → `sent` with the server flag of the `0x80` packet. `None`
    /// if the command is not pending. A flag already used by another in-flight
    /// command is [`StoreError::Conflict`].
    pub async fn mark_command_sent(
        &self,
        id: i64,
        server_flag: u32,
        at: DateTime<Utc>,
    ) -> Result<Option<Command>> {
        let command = sqlx::query_as::<_, Command>(&format!(
            "UPDATE commands SET status = 'sent', server_flag = $2, sent_at = $3
             WHERE id = $1 AND status = 'pending' RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(id)
        .bind(i64::from(server_flag))
        .bind(at)
        .fetch_optional(&self.pool)
        .await?;
        Ok(command)
    }

    /// Matches a `0x15` reply to the in-flight command of this device with
    /// this server flag and completes it. `None` if none matches.
    pub async fn complete_command_by_flag(
        &self,
        device_id: i64,
        server_flag: u32,
        outcome: CommandOutcome,
        reply: Option<&str>,
        at: DateTime<Utc>,
    ) -> Result<Option<Command>> {
        let command = sqlx::query_as::<_, Command>(&format!(
            "UPDATE commands SET status = $3, reply = $4, replied_at = $5
             WHERE device_id = $1 AND server_flag = $2 AND status = 'sent'
             RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(device_id)
        .bind(i64::from(server_flag))
        .bind(outcome.status())
        .bind(reply)
        .bind(at)
        .fetch_optional(&self.pool)
        .await?;
        Ok(command)
    }

    /// Fails a pending or sent command (reply timeout, send error). `None` if
    /// the command is already final.
    pub async fn fail_command(&self, id: i64, error: &str) -> Result<Option<Command>> {
        let command = sqlx::query_as::<_, Command>(&format!(
            "UPDATE commands SET status = $2, error = $3
             WHERE id = $1 AND status IN ('pending', 'sent') RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(id)
        .bind(CommandStatus::Failed)
        .bind(error)
        .fetch_optional(&self.pool)
        .await?;
        Ok(command)
    }

    /// Fails every `sent` command with `error` and returns them. Called on
    /// server start: replies to commands sent by a previous process can no
    /// longer be matched (the gateway's reply waiters are gone).
    pub async fn fail_sent_commands(&self, error: &str) -> Result<Vec<Command>> {
        let commands = sqlx::query_as::<_, Command>(&format!(
            "UPDATE commands SET status = $1, error = $2
             WHERE status = 'sent' RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(CommandStatus::Failed)
        .bind(error)
        .fetch_all(&self.pool)
        .await?;
        Ok(commands)
    }

    /// Number of commands per status (every status, zero included), for
    /// `/metrics`.
    pub async fn count_commands_by_status(&self) -> Result<Vec<(CommandStatus, i64)>> {
        let rows: Vec<(CommandStatus, i64)> =
            sqlx::query_as("SELECT status, count(*) FROM commands GROUP BY status")
                .fetch_all(&self.pool)
                .await?;
        Ok(CommandStatus::ALL
            .iter()
            .map(|s| {
                let n = rows.iter().find(|(r, _)| r == s).map_or(0, |(_, n)| *n);
                (*s, n)
            })
            .collect())
    }

    /// Expires pending commands whose `expires_at` is at or before `now` and
    /// returns them (for live updates).
    pub async fn expire_commands(&self, now: DateTime<Utc>) -> Result<Vec<Command>> {
        let commands = sqlx::query_as::<_, Command>(&format!(
            "UPDATE commands SET status = 'expired'
             WHERE status = 'pending' AND expires_at <= $1 RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        Ok(commands)
    }

    /// Expires the `pending` engine commands ([`ENGINE_COMMAND_KINDS`]) requested at or
    /// before `requested_until`, of one device or of every device (`None`), with `error`
    /// as the reason, and returns them. They must never reach the device later.
    pub async fn expire_engine_commands(
        &self,
        device_id: Option<i64>,
        requested_until: DateTime<Utc>,
        error: &str,
    ) -> Result<Vec<Command>> {
        let kinds: Vec<String> = ENGINE_COMMAND_KINDS
            .iter()
            .map(|k| (*k).to_owned())
            .collect();
        let commands = sqlx::query_as::<_, Command>(&format!(
            "UPDATE commands SET status = 'expired', error = $4
             WHERE status = 'pending' AND type = ANY($1)
               AND ($2::bigint IS NULL OR device_id = $2) AND requested_at <= $3
             RETURNING {COMMAND_COLUMNS}"
        ))
        .bind(&kinds)
        .bind(device_id)
        .bind(requested_until)
        .bind(error)
        .fetch_all(&self.pool)
        .await?;
        Ok(commands)
    }
}
