//! Runtime configuration from the environment variables of `docs/config.md`: the `FLEET_*`
//! variables plus `ADMIN_EMAIL` / `ADMIN_PASSWORD`.
//!
//! Empty values count as unset, like in the gateway. Invalid values stop the server with a
//! message that names the variable. The binary first loads `.env` from the working
//! directory ([`crate::envfile`]) without overriding variables that are already set.

use std::path::PathBuf;
use std::time::Duration;

use api::VapidConfig;
use gateway::GatewayConfig;

/// `FLEET_DATABASE_URL`.
pub const ENV_DATABASE_URL: &str = "FLEET_DATABASE_URL";
/// `FLEET_HTTP_ADDR`.
pub const ENV_HTTP_ADDR: &str = "FLEET_HTTP_ADDR";
/// `FLEET_WEB_DIR`.
pub const ENV_WEB_DIR: &str = "FLEET_WEB_DIR";
/// `FLEET_PUBLIC_URL`.
pub const ENV_PUBLIC_URL: &str = "FLEET_PUBLIC_URL";
/// `ADMIN_EMAIL`: e-mail of the first operator (no `FLEET_` prefix).
pub const ENV_ADMIN_EMAIL: &str = "ADMIN_EMAIL";
/// `ADMIN_PASSWORD`: initial password of the first operator (no `FLEET_` prefix).
pub const ENV_ADMIN_PASSWORD: &str = "ADMIN_PASSWORD";
/// `FLEET_VAPID_PUBLIC_KEY`.
pub const ENV_VAPID_PUBLIC_KEY: &str = "FLEET_VAPID_PUBLIC_KEY";
/// `FLEET_VAPID_PRIVATE_KEY`.
pub const ENV_VAPID_PRIVATE_KEY: &str = "FLEET_VAPID_PRIVATE_KEY";
/// `FLEET_VAPID_SUBJECT`.
pub const ENV_VAPID_SUBJECT: &str = "FLEET_VAPID_SUBJECT";
/// `FLEET_NOMINATIM_URL`.
pub const ENV_NOMINATIM_URL: &str = "FLEET_NOMINATIM_URL";
/// `FLEET_RAW_RETENTION_DAYS`.
pub const ENV_RAW_RETENTION_DAYS: &str = "FLEET_RAW_RETENTION_DAYS";
/// `FLEET_COMMAND_EXPIRY_HOURS`.
pub const ENV_COMMAND_EXPIRY_HOURS: &str = "FLEET_COMMAND_EXPIRY_HOURS";

/// Default of `FLEET_HTTP_ADDR`.
pub const DEFAULT_HTTP_ADDR: &str = "0.0.0.0:8080";
/// Default of `FLEET_WEB_DIR`.
pub const DEFAULT_WEB_DIR: &str = "./web/dist";
/// Default of `FLEET_PUBLIC_URL`.
pub const DEFAULT_PUBLIC_URL: &str = "https://gps.nextlogsrl.com";
/// Default of `FLEET_VAPID_SUBJECT`.
pub const DEFAULT_VAPID_SUBJECT: &str = "mailto:admin@nextlogsrl.com";
/// Default of `FLEET_NOMINATIM_URL`.
pub const DEFAULT_NOMINATIM_URL: &str = "https://nominatim.openstreetmap.org";
/// Default of `FLEET_RAW_RETENTION_DAYS` (plan D9).
pub const DEFAULT_RAW_RETENTION_DAYS: u32 = 180;
/// Default of `FLEET_COMMAND_EXPIRY_HOURS`.
pub const DEFAULT_COMMAND_EXPIRY_HOURS: u64 = 24;

/// Invalid configuration.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("configuration: {0}")]
pub struct ConfigError(pub String);

/// Intervals of the background work. Not environment variables: tests shorten them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timing {
    /// Reload of geofences for the rules (the API publishes no geofence changes).
    pub geofence_refresh: Duration,
    /// Reload of the navigation thresholds of the settings for the rules (the API
    /// publishes no settings changes).
    pub settings_refresh: Duration,
    /// Full reload of the registered-device cache (live messages keep it current between
    /// reloads).
    pub directory_refresh: Duration,
    /// Minimum time between two Nominatim requests (1 s: the public usage policy).
    pub geocode_interval: Duration,
    /// Check for expired commands.
    pub command_expiry_check: Duration,
    /// Raw packet retention job.
    pub retention_interval: Duration,
    /// Expired login session cleanup.
    pub session_cleanup_interval: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            geofence_refresh: Duration::from_secs(5),
            settings_refresh: Duration::from_secs(5),
            directory_refresh: Duration::from_secs(60),
            geocode_interval: Duration::from_secs(1),
            command_expiry_check: Duration::from_secs(60),
            retention_interval: Duration::from_secs(24 * 3600),
            session_cleanup_interval: Duration::from_secs(3600),
        }
    }
}

/// Everything `fleet-server serve` needs.
#[derive(Debug, Clone)]
pub struct Config {
    /// `FLEET_DATABASE_URL` (required except for `capture`).
    pub database_url: Option<String>,
    /// `FLEET_HTTP_ADDR`.
    pub http_addr: String,
    /// `FLEET_WEB_DIR`.
    pub web_dir: PathBuf,
    /// `FLEET_PUBLIC_URL`.
    pub public_url: String,
    /// `ADMIN_EMAIL` (first operator; see [`crate::admin::ensure_first_admin`]).
    pub admin_email: Option<String>,
    /// `ADMIN_PASSWORD`.
    pub admin_password: Option<String>,
    /// `FLEET_VAPID_*`, when both keys are set.
    pub vapid: Option<VapidConfig>,
    /// `FLEET_NOMINATIM_URL` without a trailing `/`.
    pub nominatim_url: String,
    /// `FLEET_RAW_RETENTION_DAYS`.
    pub raw_retention_days: u32,
    /// `FLEET_COMMAND_EXPIRY_HOURS`.
    pub command_expiry: Duration,
    /// `FLEET_GT06_ADDR`, `FLEET_TEE_ADDR`, `FLEET_COMMAND_TIMEOUT_SECS`.
    pub gateway: GatewayConfig,
    /// Background intervals.
    pub timing: Timing,
}

impl Config {
    /// Reads the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Like [`from_env`](Self::from_env) with an explicit lookup (tests).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |k: &str| {
            get(k)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let gateway = GatewayConfig::from_lookup(get).map_err(|e| ConfigError(e.to_string()))?;

        let vapid = match (get(ENV_VAPID_PUBLIC_KEY), get(ENV_VAPID_PRIVATE_KEY)) {
            (Some(public_key), Some(private_key)) => Some(VapidConfig {
                public_key,
                private_key,
                subject: get(ENV_VAPID_SUBJECT).unwrap_or_else(|| DEFAULT_VAPID_SUBJECT.into()),
            }),
            (None, None) => None,
            _ => {
                return Err(ConfigError(format!(
                    "{ENV_VAPID_PUBLIC_KEY} and {ENV_VAPID_PRIVATE_KEY} must be set together"
                )));
            }
        };
        let raw_retention_days = match get(ENV_RAW_RETENTION_DAYS) {
            Some(v) => v.parse::<u32>().ok().filter(|d| *d > 0).ok_or_else(|| {
                ConfigError(format!(
                    "{ENV_RAW_RETENTION_DAYS} must be a whole number of days > 0, got {v:?}"
                ))
            })?,
            None => DEFAULT_RAW_RETENTION_DAYS,
        };
        let expiry_hours = match get(ENV_COMMAND_EXPIRY_HOURS) {
            Some(v) => v.parse::<u64>().ok().filter(|h| *h > 0).ok_or_else(|| {
                ConfigError(format!(
                    "{ENV_COMMAND_EXPIRY_HOURS} must be a whole number of hours > 0, got {v:?}"
                ))
            })?,
            None => DEFAULT_COMMAND_EXPIRY_HOURS,
        };
        let public_url = get(ENV_PUBLIC_URL).unwrap_or_else(|| DEFAULT_PUBLIC_URL.into());
        if !(public_url.starts_with("http://") || public_url.starts_with("https://")) {
            return Err(ConfigError(format!(
                "{ENV_PUBLIC_URL} must start with http:// or https://, got {public_url:?}"
            )));
        }
        let nominatim_url = get(ENV_NOMINATIM_URL)
            .unwrap_or_else(|| DEFAULT_NOMINATIM_URL.into())
            .trim_end_matches('/')
            .to_owned();
        Ok(Config {
            database_url: get(ENV_DATABASE_URL),
            http_addr: get(ENV_HTTP_ADDR).unwrap_or_else(|| DEFAULT_HTTP_ADDR.into()),
            web_dir: PathBuf::from(get(ENV_WEB_DIR).unwrap_or_else(|| DEFAULT_WEB_DIR.into())),
            public_url,
            admin_email: get(ENV_ADMIN_EMAIL),
            admin_password: get(ENV_ADMIN_PASSWORD),
            vapid,
            nominatim_url,
            raw_retention_days,
            command_expiry: Duration::from_secs(expiry_hours * 3600),
            gateway,
            timing: Timing::default(),
        })
    }

    /// The database URL or an error naming the variable.
    pub fn require_database_url(&self) -> Result<&str, ConfigError> {
        self.database_url
            .as_deref()
            .ok_or_else(|| ConfigError(format!("{ENV_DATABASE_URL} is required")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn defaults_match_docs_config() {
        let c = config(&[]).unwrap();
        assert_eq!(c.database_url, None);
        assert_eq!(c.http_addr, "0.0.0.0:8080");
        assert_eq!(c.gateway.listen_addr, "0.0.0.0:5023");
        assert_eq!(c.web_dir, PathBuf::from("./web/dist"));
        assert_eq!(c.public_url, "https://gps.nextlogsrl.com");
        assert_eq!(c.admin_email, None);
        assert_eq!(c.admin_password, None);
        assert_eq!(c.vapid, None);
        assert_eq!(c.nominatim_url, "https://nominatim.openstreetmap.org");
        assert_eq!(c.raw_retention_days, 180);
        assert_eq!(c.gateway.tee_addr, None);
        assert_eq!(c.gateway.command_timeout, Duration::from_secs(60));
        assert_eq!(c.command_expiry, Duration::from_secs(24 * 3600));
        assert!(c.require_database_url().is_err());
    }

    #[test]
    fn every_variable_is_read() {
        let c = config(&[
            ("FLEET_DATABASE_URL", "postgres://x@localhost/fleet"),
            ("FLEET_HTTP_ADDR", "127.0.0.1:9090"),
            ("FLEET_GT06_ADDR", "127.0.0.1:6023"),
            ("FLEET_WEB_DIR", "/opt/web"),
            ("FLEET_PUBLIC_URL", "http://localhost:8080"),
            ("ADMIN_EMAIL", "jefe@example.com"),
            ("ADMIN_PASSWORD", "secret-password"),
            ("FLEET_VAPID_PUBLIC_KEY", "pub"),
            ("FLEET_VAPID_PRIVATE_KEY", "priv"),
            ("FLEET_NOMINATIM_URL", "http://127.0.0.1:7070/"),
            ("FLEET_RAW_RETENTION_DAYS", "30"),
            ("FLEET_TEE_ADDR", "traccar.lan:5023"),
            ("FLEET_COMMAND_TIMEOUT_SECS", "15"),
            ("FLEET_COMMAND_EXPIRY_HOURS", "2"),
        ])
        .unwrap();
        assert_eq!(
            c.require_database_url().unwrap(),
            "postgres://x@localhost/fleet"
        );
        assert_eq!(c.http_addr, "127.0.0.1:9090");
        assert_eq!(c.gateway.listen_addr, "127.0.0.1:6023");
        assert_eq!(c.web_dir, PathBuf::from("/opt/web"));
        assert_eq!(c.public_url, "http://localhost:8080");
        assert_eq!(c.admin_email.as_deref(), Some("jefe@example.com"));
        assert_eq!(c.admin_password.as_deref(), Some("secret-password"));
        let vapid = c.vapid.unwrap();
        assert_eq!(vapid.public_key, "pub");
        assert_eq!(vapid.subject, "mailto:admin@nextlogsrl.com");
        assert_eq!(c.nominatim_url, "http://127.0.0.1:7070");
        assert_eq!(c.raw_retention_days, 30);
        assert_eq!(c.gateway.tee_addr.as_deref(), Some("traccar.lan:5023"));
        assert_eq!(c.gateway.command_timeout, Duration::from_secs(15));
        assert_eq!(c.command_expiry, Duration::from_secs(2 * 3600));
    }

    #[test]
    fn invalid_values_name_the_variable() {
        for (vars, needle) in [
            (
                vec![("FLEET_RAW_RETENTION_DAYS", "x")],
                "FLEET_RAW_RETENTION_DAYS",
            ),
            (
                vec![("FLEET_RAW_RETENTION_DAYS", "0")],
                "FLEET_RAW_RETENTION_DAYS",
            ),
            (
                vec![("FLEET_COMMAND_EXPIRY_HOURS", "-1")],
                "FLEET_COMMAND_EXPIRY_HOURS",
            ),
            (
                vec![("FLEET_COMMAND_TIMEOUT_SECS", "soon")],
                "FLEET_COMMAND_TIMEOUT_SECS",
            ),
            (
                vec![("FLEET_VAPID_PRIVATE_KEY", "k")],
                "FLEET_VAPID_PUBLIC_KEY",
            ),
            (
                vec![("FLEET_PUBLIC_URL", "gps.nextlogsrl.com")],
                "FLEET_PUBLIC_URL",
            ),
        ] {
            let err = config(&vars).unwrap_err();
            assert!(err.0.contains(needle), "{err}");
        }
        // Empty values count as unset.
        assert!(config(&[("ADMIN_EMAIL", " "), ("FLEET_TEE_ADDR", "")]).is_ok());
        // Only one ADMIN_* variable is not a configuration error: the start logs a warning
        // and skips the first operator (`admin::ensure_first_admin`).
        let c = config(&[("ADMIN_EMAIL", "jefe@example.com")]).unwrap();
        assert_eq!(c.admin_email.as_deref(), Some("jefe@example.com"));
        assert_eq!(c.admin_password, None);
    }
}
