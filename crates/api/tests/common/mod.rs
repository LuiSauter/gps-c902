//! Test harness: a fresh, uniquely named PostgreSQL database per test, the API
//! router over it, a recording command bus, a fake gateway and a temporary web
//! directory. Everything is removed when the [`TestApp`] is dropped.

#![allow(dead_code)]

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use api::{ApiConfig, AppState, CommandBus, GatewayStatus, LiveHub, LoginRateLimit, PushSender};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{ConnectOptions, Connection, Executor, PgConnection};
use store::{Command, NewDevice, NewPosition, PositionSource, Role, Store, User};
use tower::ServiceExt;

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub const PASSWORD: &str = "correct horse battery";
/// E-mail of the user created by [`TestApp::operator`].
pub const OPERATOR_EMAIL: &str = "admin@example.com";
/// E-mail of the user created by [`TestApp::viewer`].
pub const VIEWER_EMAIL: &str = "viewer@example.com";

/// Records every command handed to the bus.
#[derive(Default)]
pub struct RecordingBus {
    pub commands: Mutex<Vec<Command>>,
}

#[async_trait::async_trait]
impl CommandBus for RecordingBus {
    async fn command_created(&self, command: &Command) {
        self.commands.lock().unwrap().push(command.clone());
    }
}

impl RecordingBus {
    pub fn texts(&self) -> Vec<String> {
        self.commands
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.text.clone())
            .collect()
    }
}

/// Gateway with a configurable set of online IMEIs.
#[derive(Default)]
pub struct FakeGateway {
    pub online: Mutex<HashSet<String>>,
    pub extra_count: AtomicUsize,
}

impl GatewayStatus for FakeGateway {
    fn online_count(&self) -> usize {
        self.online.lock().unwrap().len() + self.extra_count.load(Ordering::Relaxed)
    }

    fn is_online(&self, imei: &str) -> bool {
        self.online.lock().unwrap().contains(imei)
    }
}

pub struct TestDb {
    pub store: Store,
    name: String,
    admin: PgConnectOptions,
}

fn admin_options() -> PgConnectOptions {
    let url = std::env::var("FLEET_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://localhost:5432/postgres".to_owned());
    url.parse::<PgConnectOptions>()
        .expect("FLEET_TEST_DATABASE_URL")
        .disable_statement_logging()
}

fn unique(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!(
        "{prefix}_{}_{}_{}",
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

impl TestDb {
    pub async fn new() -> TestDb {
        let name = unique("fleet_api_test");
        let admin = admin_options();
        let mut conn = PgConnection::connect_with(&admin)
            .await
            .expect("connect to test server");
        conn.execute(format!("CREATE DATABASE {name}").as_str())
            .await
            .expect("create database");
        conn.close().await.ok();
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect_with(admin.clone().database(&name))
            .await
            .expect("connect to test database");
        let store = Store::from_pool(pool);
        store.migrate().await.expect("migrations apply");
        TestDb { store, name, admin }
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let admin = self.admin.clone();
        let name = self.name.clone();
        let result = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(async move {
                let mut conn = PgConnection::connect_with(&admin).await?;
                conn.execute(format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)").as_str())
                    .await?;
                conn.close().await?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
            })
            .map_err(|e| std::io::Error::other(e.to_string()))
        })
        .join();
        if !matches!(result, Ok(Ok(()))) {
            eprintln!(
                "warning: could not drop test database {}: {result:?}",
                self.name
            );
        }
    }
}

/// Temporary web directory with an `index.html`.
pub struct WebDir {
    pub path: PathBuf,
}

impl WebDir {
    fn new() -> WebDir {
        let path = std::env::temp_dir().join(unique("fleet_api_web"));
        std::fs::create_dir_all(path.join("assets")).unwrap();
        std::fs::write(path.join("index.html"), INDEX_HTML).unwrap();
        std::fs::write(path.join("assets/app.js"), "console.log('app');").unwrap();
        WebDir { path }
    }
}

impl Drop for WebDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub const INDEX_HTML: &str = "<!doctype html><title>Flota</title><div id=root></div>";

pub struct TestApp {
    pub router: Router,
    pub state: AppState,
    pub bus: Arc<RecordingBus>,
    pub gateway: Arc<FakeGateway>,
    pub web: WebDir,
    pub db: TestDb,
}

pub struct Options {
    pub live_capacity: usize,
    pub push: Option<api::VapidConfig>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            live_capacity: 256,
            push: None,
        }
    }
}

impl TestApp {
    pub async fn new() -> TestApp {
        TestApp::with(Options::default()).await
    }

    pub async fn with(options: Options) -> TestApp {
        let db = TestDb::new().await;
        let web = WebDir::new();
        let bus = Arc::new(RecordingBus::default());
        let gateway = Arc::new(FakeGateway::default());
        let mut config = ApiConfig::new("https://gps.example.test", web.path.clone());
        config.login_rate_limit = LoginRateLimit {
            max_attempts: 5,
            window: Duration::from_secs(60),
        };
        let push = options
            .push
            .map(|vapid| PushSender::new(db.store.clone(), vapid).expect("valid VAPID keys"));
        let state = AppState::new(
            db.store.clone(),
            LiveHub::new(options.live_capacity),
            bus.clone(),
            gateway.clone(),
            push,
            config,
        );
        let router = api::router(state.clone());
        TestApp {
            router,
            state,
            bus,
            gateway,
            web,
            db,
        }
    }

    pub fn store(&self) -> &Store {
        &self.db.store
    }

    pub async fn user(&self, email: &str, role: Role) -> User {
        let hash = api::hash_password(PASSWORD).unwrap();
        self.store().create_user(email, &hash, role).await.unwrap()
    }

    /// Creates a user and logs in; returns the `Cookie` header value.
    pub async fn login_as(&self, email: &str, role: Role) -> String {
        self.user(email, role).await;
        self.login(email, PASSWORD).await
    }

    pub async fn login(&self, email: &str, password: &str) -> String {
        let res = self
            .call(
                Method::POST,
                "/api/auth/login",
                None,
                Some(serde_json::json!({"email": email, "password": password})),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK, "login: {}", res.text());
        cookie_pair(&res.headers)
    }

    pub async fn operator(&self) -> String {
        self.login_as(OPERATOR_EMAIL, Role::Operator).await
    }

    pub async fn viewer(&self) -> String {
        self.login_as(VIEWER_EMAIL, Role::Viewer).await
    }

    pub async fn call(
        &self,
        method: Method,
        uri: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> TestResponse {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        TestResponse {
            status,
            headers,
            body,
        }
    }

    pub async fn get(&self, uri: &str, cookie: &str) -> TestResponse {
        self.call(Method::GET, uri, Some(cookie), None).await
    }

    pub async fn post(&self, uri: &str, cookie: &str, body: Value) -> TestResponse {
        self.call(Method::POST, uri, Some(cookie), Some(body)).await
    }

    pub async fn patch(&self, uri: &str, cookie: &str, body: Value) -> TestResponse {
        self.call(Method::PATCH, uri, Some(cookie), Some(body))
            .await
    }

    pub async fn delete(&self, uri: &str, cookie: &str) -> TestResponse {
        self.call(Method::DELETE, uri, Some(cookie), None).await
    }

    pub async fn device(&self, imei: &str) -> i64 {
        self.store()
            .create_device(&NewDevice {
                imei: imei.to_owned(),
                name: format!("Camión {}", &imei[13..]),
                sim_phone: "+59170000000".into(),
                ..NewDevice::default()
            })
            .await
            .expect("create device")
            .id
    }

    pub async fn audit_actions(&self) -> Vec<String> {
        let from = Utc::now() - chrono::Duration::days(1);
        let to = Utc::now() + chrono::Duration::days(1);
        let mut entries = self.store().list_audit(from, to, 1000).await.unwrap();
        entries.reverse();
        entries.into_iter().map(|e| e.action).collect()
    }
}

pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl TestResponse {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.text()))
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn header(&self, name: &str) -> String {
        self.headers
            .get(name)
            .map(|v| v.to_str().unwrap().to_owned())
            .unwrap_or_default()
    }

    /// Asserts the status and the `{"error": {"code", "message"}}` shape.
    #[track_caller]
    pub fn assert_error(&self, status: StatusCode, code: &str) {
        assert_eq!(self.status, status, "body: {}", self.text());
        let body = self.json();
        assert_eq!(body["error"]["code"], code, "body: {body}");
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty()),
            "message: {body}"
        );
        assert_eq!(body.as_object().unwrap().len(), 1, "only the error key");
    }

    /// Asserts `422 validation_failed` with `details.field`.
    #[track_caller]
    pub fn assert_validation(&self, field: &str) {
        self.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "validation_failed");
        assert_eq!(
            self.json()["error"]["details"]["field"],
            field,
            "{}",
            self.text()
        );
    }
}

/// `fleet_session=<token>` from a `Set-Cookie` header.
pub fn cookie_pair(headers: &HeaderMap) -> String {
    let set = headers
        .get(header::SET_COOKIE)
        .expect("Set-Cookie")
        .to_str()
        .unwrap();
    set.split(';').next().unwrap().trim().to_owned()
}

pub fn position(
    device_id: i64,
    device_time: DateTime<Utc>,
    serial: i32,
    speed: i16,
) -> NewPosition {
    NewPosition {
        device_id,
        device_time,
        server_time: device_time,
        lat: -16.5,
        lon: -68.15,
        speed_kmh: speed,
        course: 90,
        satellites: 9,
        valid_fix: true,
        source: PositionSource::Gps,
        acc: Some(speed > 0),
        mileage_km: None,
        reupload: false,
        upload_mode: None,
        mcc: None,
        mnc: None,
        lac: None,
        cell_id: None,
        address: None,
        serial,
    }
}

/// `2026-12-01T12:00:00Z` plus `secs`.
pub fn t(secs: i64) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-01T12:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
        + chrono::Duration::seconds(secs)
}

pub fn iso(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Percent-encodes `+` and `:` so a time survives a query string.
pub fn q(time: DateTime<Utc>) -> String {
    iso(time).replace(':', "%3A").replace('+', "%2B")
}
