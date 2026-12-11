//! Authentication: argon2id password hashes, session cookies, the login rate
//! limit, the session middleware and the `AuthUser` / `Operator` extractors.
//!
//! A session token is 32 random bytes (base64url in the `fleet_session`
//! cookie); the store only keeps its SHA-256 hash. Sessions last 30 days and
//! slide: a request more than a day after the last extension moves the expiry
//! to 30 days from now and refreshes the cookie.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::Json;
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{TimeDelta, Utc};
use rand::RngCore;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use store::{Role, Store, StoreError, User};

use crate::error::{ApiError, ApiResult};
use crate::extract::ApiJson;
use crate::{AppState, audit};

/// Session cookie name.
pub const SESSION_COOKIE: &str = "fleet_session";

/// Session lifetime (sliding).
pub const SESSION_TTL: TimeDelta = TimeDelta::days(30);

/// A session is extended at most once per this interval.
const SESSION_REFRESH_EVERY: TimeDelta = TimeDelta::days(1);

/// Minimum password length (`docs/api.md`).
pub const MIN_PASSWORD_LEN: usize = 8;

/// Login attempts allowed per IP + e-mail within a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginRateLimit {
    pub max_attempts: u32,
    pub window: Duration,
}

impl Default for LoginRateLimit {
    /// 5 attempts per minute.
    fn default() -> Self {
        LoginRateLimit {
            max_attempts: 5,
            window: Duration::from_secs(60),
        }
    }
}

/// Password hashing failed (only on a broken random source).
#[derive(Debug, Clone, thiserror::Error)]
#[error("password hashing failed: {0}")]
pub struct PasswordHashError(String);

/// Hashes a password with argon2id (default parameters, random salt), in PHC
/// string format.
pub fn hash_password(password: &str) -> Result<String, PasswordHashError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| PasswordHashError(e.to_string()))
}

/// `true` when `password` matches the PHC `hash`.
pub fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

/// Hash checked for unknown e-mails, so they take as long as known ones.
fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| hash_password("timing-equalizer").unwrap_or_default())
}

/// Hex SHA-256 of a session token, as stored.
pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, value)| *name == SESSION_COOKIE && !value.is_empty())
        .map(|(_, value)| value.to_owned())
}

fn cookie(value: &str, max_age: i64, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    let text = format!(
        "{SESSION_COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
    );
    HeaderValue::from_str(&text).unwrap_or_else(|_| HeaderValue::from_static(""))
}

fn session_cookie(token: &str, secure: bool) -> HeaderValue {
    cookie(token, SESSION_TTL.num_seconds(), secure)
}

fn clear_cookie(secure: bool) -> HeaderValue {
    cookie("", 0, secure)
}

/// Validates a new password (`422 validation_failed`, field `password`).
pub fn check_password(password: &str) -> ApiResult<()> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Err(ApiError::validation(
            "password",
            format!("passwords need at least {MIN_PASSWORD_LEN} characters"),
        ));
    }
    Ok(())
}

/// Longest accepted e-mail address (RFC 5321 path limit).
pub const MAX_EMAIL_LEN: usize = 254;

/// The login form of an e-mail address: surrounding spaces removed, lower case.
pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Validates and normalizes an e-mail address (`422 validation_failed`, field `email`):
/// a basic shape check (`local@domain.tld`, no spaces, one `@`, at most 254
/// characters), the same as the database constraint. Returns [`normalize_email`].
pub fn check_email(email: &str) -> ApiResult<String> {
    let email = normalize_email(email);
    let valid = email.chars().count() <= MAX_EMAIL_LEN
        && !email.chars().any(char::is_whitespace)
        && match email.split_once('@') {
            Some((local, domain)) => {
                !local.is_empty()
                    && !domain.contains('@')
                    && domain
                        .split_once('.')
                        .is_some_and(|_| !domain.starts_with('.') && !domain.ends_with('.'))
            }
            None => false,
        };
    if valid {
        Ok(email)
    } else {
        Err(ApiError::validation(
            "email",
            "a valid e-mail address is required, for example name@example.com",
        ))
    }
}

/// Hashes off the async runtime.
pub(crate) async fn hash_password_blocking(password: String) -> ApiResult<String> {
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)
}

/// Creates `email` as an operator when no user has that e-mail yet (the
/// `ADMIN_EMAIL` / `ADMIN_PASSWORD` bootstrap). An existing user is never changed, so
/// a password changed from the web is kept. Returns the new user, or `None` when the
/// e-mail already exists. Invalid values are `validation_failed` (field `email` or
/// `password`).
pub async fn bootstrap_admin(
    store: &Store,
    email: &str,
    password: &str,
) -> Result<Option<User>, ApiError> {
    let email = check_email(email)?;
    check_password(password)?;
    if store.user_by_email(&email).await?.is_some() {
        return Ok(None);
    }
    let hash = hash_password_blocking(password.to_owned()).await?;
    match store.create_user(&email, &hash, Role::Operator).await {
        Ok(user) => {
            audit::record(
                store,
                None,
                "user.bootstrap",
                Some(format!("user:{}", user.id)),
                json!({"email": user.email}),
            )
            .await;
            Ok(Some(user))
        }
        // Another process created it concurrently.
        Err(StoreError::Conflict { .. }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

// ------------------------------------------------------------------ rate limit

/// In-memory sliding-window limiter of login attempts per IP + lower-cased e-mail.
#[derive(Debug)]
pub(crate) struct LoginLimiter {
    limit: LoginRateLimit,
    attempts: Mutex<HashMap<(String, String), Vec<Instant>>>,
}

impl LoginLimiter {
    pub(crate) fn new(limit: LoginRateLimit) -> Self {
        LoginLimiter {
            limit,
            attempts: Mutex::new(HashMap::new()),
        }
    }

    /// Counts an attempt; `Err(retry_after)` when the limit is reached.
    fn attempt(&self, ip: &str, email: &str) -> Result<(), Duration> {
        let now = Instant::now();
        let window = self.limit.window;
        let mut map = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > 10_000 {
            map.retain(|_, times| times.iter().any(|t| now.duration_since(*t) < window));
        }
        let times = map
            .entry((ip.to_owned(), normalize_email(email)))
            .or_default();
        times.retain(|t| now.duration_since(*t) < window);
        if times.len() >= self.limit.max_attempts as usize {
            let oldest = times.first().copied().unwrap_or(now);
            return Err(window.saturating_sub(now.duration_since(oldest)));
        }
        times.push(now);
        Ok(())
    }

    fn reset(&self, ip: &str, email: &str) {
        let mut map = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&(ip.to_owned(), normalize_email(email)));
    }
}

/// The client address: the last `X-Forwarded-For` entry (added by Caddy) when
/// trusted, else the TCP peer, else `"unknown"`.
pub(crate) struct ClientIp(pub String);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        if state.config.trust_forwarded_for
            && let Some(ip) = parts
                .headers
                .get_all("x-forwarded-for")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(','))
                .map(str::trim)
                .rfind(|v| !v.is_empty())
        {
            return Ok(ClientIp(ip.to_owned()));
        }
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip().to_string());
        Ok(ClientIp(peer.unwrap_or_else(|| "unknown".to_owned())))
    }
}

// ------------------------------------------------------------------ extractors

/// The user of the current session (any role). Answers `401` without one.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user: User,
    pub(crate) token_hash: String,
}

impl<S: Send + Sync> FromRequestParts<S> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, ApiError> {
        parts
            .extensions
            .get::<AuthUser>()
            .cloned()
            .ok_or_else(ApiError::unauthorized)
    }
}

/// A session user with the operator role. Answers `403` for viewers.
#[derive(Debug, Clone)]
pub struct Operator(pub AuthUser);

impl Operator {
    pub fn user(&self) -> &User {
        &self.0.user
    }

    /// The operator's e-mail, recorded as the actor of audit entries and commands.
    pub fn email(&self) -> &str {
        &self.0.user.email
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Operator {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if user.user.role == Role::Operator {
            Ok(Operator(user))
        } else {
            Err(ApiError::forbidden())
        }
    }
}

/// Middleware of every protected route: resolves the session cookie, slides
/// the expiry and stores the [`AuthUser`]; `401` without a valid session.
pub async fn require_session(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = session_token(req.headers()) else {
        return ApiError::unauthorized().into_response();
    };
    let hash = token_hash(&token);
    let now = Utc::now();
    let found = match state.store.session_by_token_hash(&hash, now).await {
        Ok(Some(found)) => found,
        Ok(None) => return ApiError::unauthorized().into_response(),
        Err(e) => return ApiError::from(e).into_response(),
    };
    let mut refreshed = false;
    if found.session.expires_at - now < SESSION_TTL - SESSION_REFRESH_EVERY {
        match state.store.extend_session(&hash, now + SESSION_TTL).await {
            Ok(done) => refreshed = done,
            Err(e) => tracing::warn!(error = %e, "session extension failed"),
        }
    }
    req.extensions_mut().insert(AuthUser {
        user: found.user,
        token_hash: hash,
    });
    let mut res = next.run(req).await;
    if refreshed && !res.headers().contains_key(SET_COOKIE) {
        res.headers_mut().insert(
            SET_COOKIE,
            session_cookie(&token, state.config.secure_cookies),
        );
    }
    res
}

// ------------------------------------------------------------------ handlers

#[derive(Deserialize)]
pub(crate) struct LoginBody {
    email: String,
    password: String,
}

/// `POST /api/auth/login`.
pub(crate) async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(body): ApiJson<LoginBody>,
) -> ApiResult<Response> {
    if let Err(retry) = state.login_limiter.attempt(&ip, &body.email) {
        let mut err = ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many login attempts; try again later",
        );
        err.retry_after = Some(retry.as_secs().max(1));
        return Err(err);
    }
    let creds = state.store.user_credentials(body.email.trim()).await?;
    let hash = creds
        .as_ref()
        .map_or_else(|| dummy_hash().to_owned(), |c| c.password_hash.clone());
    let password = body.password;
    let valid = tokio::task::spawn_blocking(move || verify_password(&hash, &password))
        .await
        .map_err(ApiError::internal)?;
    let user = match creds {
        Some(c) if valid => c.user,
        _ => {
            let attempted: String = normalize_email(&body.email).chars().take(64).collect();
            audit::record(
                &state.store,
                Some(&attempted),
                "auth.login_failed",
                None,
                json!({"ip": ip}),
            )
            .await;
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "wrong e-mail or password",
            ));
        }
    };
    state.login_limiter.reset(&ip, &body.email);

    let token = new_token();
    let now = Utc::now();
    if let Err(e) = state.store.delete_expired_sessions(now).await {
        tracing::warn!(error = %e, "expired session cleanup failed");
    }
    state
        .store
        .create_session(user.id, &token_hash(&token), now, now + SESSION_TTL)
        .await?;
    audit::record(
        &state.store,
        Some(&user.email),
        "auth.login",
        Some(format!("user:{}", user.id)),
        json!({"ip": ip}),
    )
    .await;
    let mut res = Json(user).into_response();
    res.headers_mut().insert(
        SET_COOKIE,
        session_cookie(&token, state.config.secure_cookies),
    );
    Ok(res)
}

/// `POST /api/auth/logout`.
pub(crate) async fn logout(State(state): State<AppState>, user: AuthUser) -> ApiResult<Response> {
    state.store.delete_session(&user.token_hash).await?;
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut()
        .insert(SET_COOKIE, clear_cookie(state.config.secure_cookies));
    Ok(res)
}

/// `GET /api/auth/me`.
pub(crate) async fn me(user: AuthUser) -> Json<User> {
    Json(user.user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hashes_are_argon2id_and_verify() {
        let hash = hash_password("correct horse").unwrap();
        assert!(hash.starts_with("$argon2id$"), "{hash}");
        assert!(verify_password(&hash, "correct horse"));
        assert!(!verify_password(&hash, "wrong horse"));
        assert!(!verify_password("not a hash", "correct horse"));
    }

    #[test]
    fn limiter_counts_per_ip_and_email() {
        let limiter = LoginLimiter::new(LoginRateLimit {
            max_attempts: 2,
            window: Duration::from_secs(60),
        });
        assert!(limiter.attempt("1.2.3.4", "Admin@Example.com").is_ok());
        assert!(limiter.attempt("1.2.3.4", " admin@example.com").is_ok());
        assert!(
            limiter.attempt("1.2.3.4", "admin@example.com").is_err(),
            "case-insensitive"
        );
        assert!(
            limiter.attempt("5.6.7.8", "admin@example.com").is_ok(),
            "other IP"
        );
        assert!(
            limiter.attempt("1.2.3.4", "otro@example.com").is_ok(),
            "other e-mail"
        );
        limiter.reset("1.2.3.4", "ADMIN@example.com");
        assert!(limiter.attempt("1.2.3.4", "admin@example.com").is_ok());
    }

    #[test]
    fn emails_are_checked_and_normalized() {
        assert_eq!(
            check_email(" Ana.Lopez@Example.COM ").unwrap(),
            "ana.lopez@example.com"
        );
        assert_eq!(check_email("a@b.bo").unwrap(), "a@b.bo");
        for bad in [
            "",
            "ana",
            "ana@",
            "@example.com",
            "ana@example",
            "ana@.com",
            "ana@example.",
            "ana lopez@example.com",
            "ana@@example.com",
            "ana@exa@mple.com",
        ] {
            let err = check_email(bad).unwrap_err();
            assert_eq!(err.code, "validation_failed", "{bad:?}");
            assert_eq!(err.details, Some(json!({"field": "email"})), "{bad:?}");
        }
        let long = format!("{}@example.com", "a".repeat(250));
        assert!(check_email(&long).is_err());
    }

    #[test]
    fn cookie_parsing_and_attributes() {
        let mut headers = HeaderMap::new();
        headers.insert(
            COOKIE,
            HeaderValue::from_static("a=1; fleet_session=tok; b=2"),
        );
        assert_eq!(session_token(&headers).as_deref(), Some("tok"));
        let set = session_cookie("tok", true);
        assert_eq!(
            set.to_str().unwrap(),
            "fleet_session=tok; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000; Secure"
        );
        assert!(!clear_cookie(false).to_str().unwrap().contains("Secure"));
        assert_eq!(token_hash("abc").len(), 64);
        assert_eq!(new_token().len(), 43);
    }
}
