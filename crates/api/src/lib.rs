//! HTTP layer of the fleet platform (task T9): the REST API of `docs/api.md`,
//! the `GET /api/ws` live stream, browser push and the static web app.
//!
//! The server binary builds an [`AppState`] and serves [`router`]:
//!
//! ```ignore
//! let state = AppState::new(store, live.clone(), bus, gateway, push, ApiConfig::new(url, web_dir));
//! axum::serve(listener, api::router(state).into_make_service_with_connect_info::<SocketAddr>()).await?;
//! ```
//!
//! The pipeline publishes [`LiveMessage`]s on the [`LiveHub`], delivers the
//! commands it receives through its [`CommandBus`] implementation, applies a
//! pending profile on first login with [`queue_profile`] and pushes events
//! with [`PushSender::notify_event`]. [`bootstrap_admin`] creates the first
//! operator.
//!
//! Every `/api` response carries `Cache-Control: no-store`. Unknown `/api`
//! paths answer a JSON `404`; every other path serves `web_dir` with a
//! fallback to `index.html` (single-page app).

mod audit;
mod auth;
mod bus;
mod commands;
mod devices;
mod error;
mod events;
mod extract;
mod geofences;
mod live;
mod push;
mod reports;
mod settings;
mod users;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use serde_json::{Value, json};
use store::Store;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

pub use auth::{
    AuthUser, LoginRateLimit, MAX_EMAIL_LEN, MIN_PASSWORD_LEN, Operator, PasswordHashError,
    SESSION_COOKIE, SESSION_TTL, bootstrap_admin, check_email, check_password, hash_password,
    normalize_email, verify_password,
};
pub use bus::{CommandBus, GatewayStatus, NoGateway, NoopCommandBus};
pub use commands::{
    COMMAND_TYPES, JAMMER_OFF_KIND, POWER_ALARM_DETECT_SECS, POWER_ALARM_MIN_CHARGE_SECS,
    PlannedCommand, VEHICLE_CONTROL_WORDS, is_vehicle_control_text, mask_command_text,
    plan_command, profile_commands, queue_commands, queue_profile, validate_profile,
};
pub use devices::present as present_device;
pub use error::{ApiError, ApiResult};
pub use live::{DEFAULT_LIVE_CAPACITY, DeviceDeleted, DeviceLive, LiveHub, LiveMessage};
pub use push::{PushError, PushReport, PushSender, VapidConfig, push_payload};
pub use settings::navigation_config;

/// Runtime configuration of the HTTP layer.
#[derive(Debug, Clone)]
pub struct ApiConfig {
    /// `FLEET_PUBLIC_URL`.
    pub public_url: String,
    /// Adds `Secure` to the session cookie (default: `public_url` is https).
    pub secure_cookies: bool,
    /// `FLEET_WEB_DIR`: the built web app.
    pub web_dir: PathBuf,
    /// Login attempts per IP + e-mail (default 5 per minute).
    pub login_rate_limit: LoginRateLimit,
    /// Pending commands expire after this (`FLEET_COMMAND_EXPIRY_HOURS`, 24 h).
    pub command_expiry: Duration,
    /// Engine commands expire after this when not yet written to the device
    /// (`FLEET_COMMAND_TIMEOUT_SECS`, 60 s).
    pub command_timeout: Duration,
    /// Take the client IP of the login rate limit from the last
    /// `X-Forwarded-For` entry (Caddy in front; default `true`).
    pub trust_forwarded_for: bool,
}

impl ApiConfig {
    pub fn new(public_url: impl Into<String>, web_dir: impl Into<PathBuf>) -> Self {
        let public_url = public_url.into();
        ApiConfig {
            secure_cookies: public_url.starts_with("https://"),
            public_url,
            web_dir: web_dir.into(),
            login_rate_limit: LoginRateLimit::default(),
            command_expiry: Duration::from_secs(24 * 3600),
            command_timeout: Duration::from_secs(60),
            trust_forwarded_for: true,
        }
    }
}

impl Default for ApiConfig {
    fn default() -> Self {
        ApiConfig::new("https://gps.nextlogsrl.com", "./web/dist")
    }
}

/// Shared state of every handler. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub live: LiveHub,
    pub commands: Arc<dyn CommandBus>,
    pub gateway: Arc<dyn GatewayStatus>,
    pub push: Option<PushSender>,
    pub config: Arc<ApiConfig>,
    login_limiter: Arc<auth::LoginLimiter>,
}

impl AppState {
    pub fn new(
        store: Store,
        live: LiveHub,
        commands: Arc<dyn CommandBus>,
        gateway: Arc<dyn GatewayStatus>,
        push: Option<PushSender>,
        config: ApiConfig,
    ) -> Self {
        AppState {
            login_limiter: Arc::new(auth::LoginLimiter::new(config.login_rate_limit)),
            store,
            live,
            commands,
            gateway,
            push,
            config: Arc::new(config),
        }
    }
}

/// `GET /api/health` (no session): `{"status": "ok", "connected_devices": N}`,
/// or `503` when the database does not answer.
async fn health(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    if let Err(e) = sqlx_ping(&state.store).await {
        tracing::error!(error = %e, "health: database unavailable");
        return Err(ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "internal_error",
            "database unavailable",
        ));
    }
    Ok(Json(json!({
        "status": "ok",
        "connected_devices": state.gateway.online_count(),
    })))
}

async fn sqlx_ping(store: &Store) -> Result<(), store::StoreError> {
    store.count_users().await.map(|_| ())
}

/// The whole HTTP application: `/api` routes and the static web app.
pub fn router(state: AppState) -> Router {
    use axum::routing::{delete as del, patch};

    let protected = Router::new()
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/devices", get(devices::list).post(devices::create))
        .route(
            "/devices/{id}",
            get(devices::get)
                .patch(devices::update)
                .delete(devices::delete),
        )
        .route("/devices/{id}/setup-sms", get(devices::setup_sms))
        .route("/devices/{id}/positions", get(devices::positions))
        .route("/devices/{id}/trips", get(devices::trips))
        .route("/devices/{id}/stops", get(devices::stops))
        .route(
            "/devices/{id}/commands",
            get(commands::list).post(commands::create),
        )
        .route("/commands/{id}", get(commands::get))
        .route("/events", get(events::list))
        .route("/events/{id}/ack", post(events::ack))
        .route("/geofences", get(geofences::list).post(geofences::create))
        .route(
            "/geofences/{id}",
            patch(geofences::update).delete(geofences::delete),
        )
        .route("/reports/{kind}", get(reports::report))
        .route("/settings", get(settings::get).patch(settings::update))
        .route("/users", get(users::list).post(users::create))
        .route("/users/{id}", patch(users::update).delete(users::delete))
        .route("/push/vapid-public-key", get(push::vapid_public_key))
        .route(
            "/push/subscribe",
            post(push::subscribe).merge(del(push::unsubscribe)),
        )
        .route("/ws", get(live::ws_handler))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_session,
        ));

    let api = Router::new()
        .route("/auth/login", post(auth::login))
        .route("/health", get(health))
        .merge(protected)
        .fallback(error::api_not_found)
        .method_not_allowed_fallback(error::api_not_found)
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .with_state(state.clone());

    let web_dir = &state.config.web_dir;
    let spa = ServeDir::new(web_dir).fallback(ServeFile::new(web_dir.join("index.html")));

    Router::new().nest("/api", api).fallback_service(spa)
}
