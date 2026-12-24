//! End-to-end harness: a fresh PostgreSQL database per test (`FLEET_TEST_DATABASE_URL`,
//! default `postgres://localhost:5432/postgres`), the full server in-process on ephemeral
//! ports, an HTTP + WebSocket client, a fake Nominatim and the device simulator.
//! Databases and temporary directories are removed on drop, also when a test panics.

#![allow(dead_code)]

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{SecondsFormat, Utc};
use futures_util::StreamExt;
use reqwest::StatusCode;
use serde_json::Value;
use server::{Config, Running, Timing};
use simulator::{Route, Scenario, SimConfig, Tuning};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{ConnectOptions, Connection, Executor, PgConnection};
use store::Store;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// The operator created from `ADMIN_EMAIL` / `ADMIN_PASSWORD` when the server starts.
pub const ADMIN: &str = "admin@example.com";
pub const PASSWORD: &str = "correct horse battery";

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

fn base_url() -> String {
    std::env::var("FLEET_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://localhost:5432/postgres".to_owned())
}

/// A scratch database, dropped with the value.
pub struct TestDb {
    pub url: String,
    name: String,
    admin: PgConnectOptions,
}

impl TestDb {
    pub async fn new() -> TestDb {
        let base = base_url();
        let admin = base
            .parse::<PgConnectOptions>()
            .expect("FLEET_TEST_DATABASE_URL")
            .disable_statement_logging();
        let name = unique("fleet_e2e");
        let mut conn = PgConnection::connect_with(&admin)
            .await
            .expect("connect to the test server");
        conn.execute(format!("CREATE DATABASE {name}").as_str())
            .await
            .expect("create database");
        conn.execute(format!("ALTER DATABASE {name} SET timezone TO 'America/La_Paz'").as_str())
            .await
            .expect("set time zone");
        conn.close().await.ok();
        let (head, query) = match base.split_once('?') {
            Some((h, q)) => (h.to_owned(), format!("?{q}")),
            None => (base.clone(), String::new()),
        };
        let root = head.rsplit_once('/').map_or(head.as_str(), |(r, _)| r);
        TestDb {
            url: format!("{root}/{name}{query}"),
            name,
            admin,
        }
    }

    pub async fn store(&self) -> Store {
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect_with(self.admin.clone().database(&self.name))
            .await
            .expect("connect to the test database");
        Store::from_pool(pool)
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

/// A temporary directory removed on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(prefix: &str) -> TempDir {
        let dir = std::env::temp_dir().join(unique(prefix));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Fake Nominatim: answers every `/reverse` with a fixed address and records the
/// `User-Agent` headers it saw.
pub struct FakeNominatim {
    pub url: String,
    pub user_agents: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

pub const FAKE_ADDRESS: &str = "Calle Prueba 1, Centro, La Paz";

impl FakeNominatim {
    pub async fn start() -> FakeNominatim {
        use axum::http::HeaderMap;
        let user_agents: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = user_agents.clone();
        let app = axum::Router::new().route(
            "/reverse",
            axum::routing::get(move |headers: HeaderMap| {
                let seen = seen.clone();
                async move {
                    let ua = headers
                        .get("user-agent")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_owned();
                    seen.lock().unwrap().push(ua);
                    axum::Json(serde_json::json!({
                        "display_name": "Calle Prueba 1, Centro, La Paz, Bolivia",
                        "address": {"road": "Calle Prueba", "house_number": "1",
                                    "suburb": "Centro", "city": "La Paz"}
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        FakeNominatim {
            url: format!("http://{addr}"),
            user_agents,
            task,
        }
    }
}

impl Drop for FakeNominatim {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The full server over a scratch database.
pub struct TestServer {
    pub running: Option<Running>,
    pub http: SocketAddr,
    pub gt06: SocketAddr,
    pub nominatim: FakeNominatim,
    pub web: TempDir,
    /// The configuration the server was started with (reused by [`TestServer::restart`]).
    pub config: Config,
    // Dropped last: the database outlives the server.
    pub db: TestDb,
}

impl TestServer {
    pub async fn start() -> TestServer {
        let db = TestDb::new().await;
        let web = TempDir::new("fleet_e2e_web");
        std::fs::write(
            web.0.join("index.html"),
            "<!doctype html><title>fleet</title>",
        )
        .unwrap();
        let nominatim = FakeNominatim::start().await;
        let vars: HashMap<&str, String> = HashMap::from([
            ("FLEET_DATABASE_URL", db.url.clone()),
            ("FLEET_HTTP_ADDR", "127.0.0.1:0".into()),
            ("FLEET_GT06_ADDR", "127.0.0.1:0".into()),
            ("FLEET_WEB_DIR", web.0.display().to_string()),
            ("FLEET_PUBLIC_URL", "http://localhost".into()),
            ("ADMIN_EMAIL", ADMIN.into()),
            ("ADMIN_PASSWORD", PASSWORD.into()),
            ("FLEET_NOMINATIM_URL", nominatim.url.clone()),
            ("FLEET_COMMAND_TIMEOUT_SECS", "5".into()),
        ]);
        let mut config = Config::from_lookup(|k| vars.get(k).cloned()).unwrap();
        config.timing = Timing {
            geofence_refresh: Duration::from_millis(200),
            settings_refresh: Duration::from_millis(200),
            geocode_interval: Duration::from_millis(50),
            command_expiry_check: Duration::from_millis(500),
            ..Timing::default()
        };
        let running = server::start(config.clone()).await.expect("server starts");
        TestServer {
            http: running.http_addr,
            gt06: running.gt06_addr,
            running: Some(running),
            nominatim,
            web,
            config,
            db,
        }
    }

    /// Graceful shutdown, then a new server process over the same database (new ports).
    pub async fn restart(&mut self) {
        self.stop().await;
        let running = server::start(self.config.clone())
            .await
            .expect("server restarts");
        self.http = running.http_addr;
        self.gt06 = running.gt06_addr;
        self.running = Some(running);
    }

    pub fn base(&self) -> String {
        format!("http://{}", self.http)
    }

    /// Graceful shutdown (gateway, pipeline drain, HTTP).
    pub async fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.stop().await;
        }
    }

    pub async fn login(&self) -> Session {
        let client = reqwest::Client::new();
        let res = client
            .post(format!("{}/api/auth/login", self.base()))
            .header("content-type", "application/json")
            .body(serde_json::json!({"email": ADMIN, "password": PASSWORD}).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let cookie = res
            .headers()
            .get("set-cookie")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .expect("session cookie")
            .to_owned();
        Session {
            client,
            base: self.base(),
            http: self.http,
            cookie,
        }
    }
}

/// A logged-in client.
#[derive(Clone)]
pub struct Session {
    pub client: reqwest::Client,
    pub base: String,
    pub http: SocketAddr,
    pub cookie: String,
}

pub struct Answer {
    pub status: StatusCode,
    pub body: Value,
    pub text: String,
}

impl Session {
    async fn send(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Answer {
        let mut req = self
            .client
            .request(method, format!("{}{path}", self.base))
            .header("cookie", &self.cookie);
        if let Some(body) = body {
            req = req
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        let res = req.send().await.unwrap();
        let status = res.status();
        let text = res.text().await.unwrap();
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        Answer { status, body, text }
    }

    pub async fn get(&self, path: &str) -> Answer {
        self.send(reqwest::Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Answer {
        self.send(reqwest::Method::POST, path, Some(body)).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Answer {
        self.send(reqwest::Method::PATCH, path, Some(body)).await
    }

    /// Registers a device and returns its id.
    pub async fn register(&self, imei: &str, name: &str) -> i64 {
        let res = self
            .post(
                "/api/devices",
                serde_json::json!({"imei": imei, "name": name, "plate": "1234-ABC"}),
            )
            .await;
        assert_eq!(res.status, StatusCode::CREATED, "{}", res.text);
        res.body["id"].as_i64().unwrap()
    }

    /// Opens `GET /api/ws` and collects every message in the background.
    pub async fn live(&self) -> Live {
        let mut request = format!("ws://{}/api/ws", self.http)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("cookie", self.cookie.parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        let messages: Arc<Mutex<Vec<Value>>> = Arc::default();
        let sink = messages.clone();
        let task = tokio::spawn(async move {
            while let Some(Ok(message)) = ws.next().await {
                if let Message::Text(text) = message
                    && let Ok(v) = serde_json::from_str::<Value>(&text)
                {
                    sink.lock().unwrap().push(v);
                }
            }
        });
        Live { messages, task }
    }
}

/// Messages received on a live socket.
pub struct Live {
    pub messages: Arc<Mutex<Vec<Value>>>,
    task: JoinHandle<()>,
}

impl Live {
    pub fn of_type(&self, kind: &str) -> Vec<Value> {
        self.messages
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m["type"] == kind)
            .map(|m| m["data"].clone())
            .collect()
    }

    /// Waits for a message of `kind` whose data matches `pred`.
    pub async fn wait(&self, kind: &str, secs: u64, pred: impl Fn(&Value) -> bool) -> Value {
        eventually(secs, || async {
            self.of_type(kind).into_iter().find(|d| pred(d))
        })
        .await
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Polls `f` every 100 ms until it returns `Some`, failing after `secs` seconds.
pub async fn eventually<T, F, Fut>(secs: u64, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition not met within {secs} s"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `from` query value one hour ago.
pub fn hour_ago() -> String {
    (Utc::now() - chrono::Duration::hours(1)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Simulated devices, aborted on drop.
pub struct Sim(Vec<JoinHandle<()>>);

impl Sim {
    pub fn start(cfg: SimConfig) -> Sim {
        Sim(simulator::spawn(cfg).expect("simulator config"))
    }

    pub fn stop(&mut self) {
        for h in self.0.drain(..) {
            h.abort();
        }
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A fast simulator configuration against the test server (ACC always on unless tuned).
pub fn sim_config(gt06: SocketAddr, imei_base: u64, scenario: Scenario) -> SimConfig {
    SimConfig {
        host: gt06.ip().to_string(),
        port: gt06.port(),
        devices: 1,
        imei_base,
        interval: Duration::from_millis(150),
        heartbeat: Duration::from_millis(400),
        scenario,
        tuning: Tuning {
            acc_on_ticks: 100_000,
            ..Tuning::default()
        },
        ack_timeout: Duration::from_secs(5),
        backoff_initial: Duration::from_millis(100),
        backoff_max: Duration::from_secs(1),
        route: Route::la_paz(),
    }
}
