//! `fleet-server serve`: wires the gateway, the pipeline, the command dispatcher, the HTTP
//! API (+ WebSocket, web app and `/metrics`) and the background jobs, and shuts them down
//! gracefully.
//!
//! Shutdown order: the gateway stops accepting and closes its sessions, the pipeline
//! drains every queued event, then the dispatcher and the background jobs stop, the live
//! sockets close and the HTTP server finishes its open requests.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use api::{ApiConfig, AppState, CommandBus, LiveHub, PushSender};
use axum::routing::get;
use gateway::{CancellationToken, Gateway, GatewayHandle};
use store::Store;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::config::Config;
use crate::directory::{DeviceCache, GatewayOnline};
use crate::dispatcher::{self, Dispatcher};
use crate::events::EventSink;
use crate::metrics::{self, MetricsSources};
use crate::pipeline::{self, Context, PipelineMetrics};
use crate::processor::{Geofences, RuleSettings, Shared};
use crate::{admin, geocode, jobs};

/// Database pool size of the server.
const POOL_SIZE: u32 = 20;

/// Longest wait for the pipeline to drain at shutdown.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(25);

/// A started server.
pub struct Running {
    /// Bound HTTP address.
    pub http_addr: SocketAddr,
    /// Bound device (GT06) address.
    pub gt06_addr: SocketAddr,
    /// The server's store.
    pub store: Store,
    /// Gateway handle (online state, metrics).
    pub gateway: GatewayHandle,
    shutdown: CancellationToken,
    task: JoinHandle<()>,
}

impl Running {
    /// Starts the graceful shutdown and waits for it.
    pub async fn stop(self) {
        self.shutdown.cancel();
        let _ = self.task.await;
    }

    /// Waits until the shutdown token is cancelled and everything stopped.
    pub async fn wait(self) {
        let _ = self.task.await;
    }

    /// The token that stops the server.
    pub fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }
}

/// Connects, migrates and starts everything. Returns once every listener is bound.
pub async fn start(config: Config) -> anyhow::Result<Running> {
    let store = Store::connect(config.require_database_url()?, POOL_SIZE).await?;
    store.migrate().await?;
    admin::ensure_first_admin(&store, &config).await?;
    let offline = store.mark_all_devices_offline().await?;
    let interrupted = dispatcher::fail_interrupted(&store).await?;
    let engine_expired = dispatcher::expire_undelivered_engine_commands(&store).await?;
    tracing::info!(
        offline,
        interrupted_commands = interrupted,
        expired_engine_commands = engine_expired,
        "database ready"
    );

    let cache = DeviceCache::new(store.clone());
    let devices = cache.reload().await?;
    let geofences = Geofences::default();
    geofences.reload(&store).await?;
    let rule_settings = RuleSettings::default();
    rule_settings.reload(&store).await?;

    let http = TcpListener::bind(config.http_addr.as_str()).await?;
    let http_addr = http.local_addr()?;
    let (gw, gw_events) = Gateway::bind(config.gateway.clone(), cache.clone()).await?;
    let gt06_addr = gw.local_addr()?;
    let gw_handle = gw.handle();

    let shutdown = CancellationToken::new();
    let gw_stop = CancellationToken::new();
    let http_stop = CancellationToken::new();
    let background = CancellationToken::new();

    let live = LiveHub::default();
    let push = match &config.vapid {
        Some(vapid) => Some(PushSender::new(store.clone(), vapid.clone())?),
        None => None,
    };
    let (geocode_queue, geocoder) = geocode::geocoder(
        store.clone(),
        &config.nominatim_url,
        config.timing.geocode_interval,
    )?;
    let events = EventSink::live(
        store.clone(),
        live.clone(),
        push.clone(),
        Some(geocode_queue.clone()),
    );
    let dispatcher = Dispatcher::new(
        store.clone(),
        gw_handle.clone(),
        live.clone(),
        events.clone(),
        config.gateway.command_timeout.as_secs(),
        background.clone(),
    );
    let mut api_config = ApiConfig::new(config.public_url.clone(), config.web_dir.clone());
    api_config.command_expiry = config.command_expiry;
    api_config.command_timeout = config.gateway.command_timeout;
    let bus: Arc<dyn CommandBus> = Arc::new(dispatcher::Bus(dispatcher.clone()));
    let state = AppState::new(
        store.clone(),
        live.clone(),
        bus,
        Arc::new(GatewayOnline(gw_handle.clone())),
        push,
        api_config,
    );
    let pipeline_metrics = Arc::new(PipelineMetrics::default());
    let ctx = Arc::new(Context {
        state: state.clone(),
        cache: cache.clone(),
        dispatcher: dispatcher.clone(),
        shared: Shared {
            store: store.clone(),
            events,
            live: Some(live.clone()),
            geofences: geofences.clone(),
            settings: rule_settings.clone(),
            geocode: Some(geocode_queue),
        },
        metrics: pipeline_metrics.clone(),
    });

    let sources = MetricsSources {
        gateway: gw_handle.clone(),
        pipeline: pipeline_metrics,
        store: store.clone(),
        live: live.clone(),
    };
    let app = api::router(state).route("/metrics", get(move || metrics::handler(sources.clone())));

    // Tasks.
    let gateway_task = tokio::spawn(gw.run(gw_stop.clone()));
    let pipeline_task = tokio::spawn(pipeline::run(ctx, gw_events));
    let stop = http_stop.clone();
    let http_task = tokio::spawn(async move {
        let served = axum::serve(
            http,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(stop.cancelled_owned())
        .await;
        if let Err(e) = served {
            tracing::error!(error = %e, "HTTP server failed");
        }
    });
    let t = &config.timing;
    let mut background_tasks = vec![
        tokio::spawn(
            cache
                .clone()
                .follow(live.clone(), t.directory_refresh, background.clone()),
        ),
        tokio::spawn(geofences.follow(store.clone(), t.geofence_refresh, background.clone())),
        tokio::spawn(rule_settings.follow(store.clone(), t.settings_refresh, background.clone())),
        tokio::spawn(geocoder.run(background.clone())),
        tokio::spawn(jobs::command_expiry(
            store.clone(),
            live.clone(),
            t.command_expiry_check,
            background.clone(),
        )),
        tokio::spawn(jobs::raw_retention(
            store.clone(),
            config.raw_retention_days,
            t.retention_interval,
            background.clone(),
        )),
        tokio::spawn(jobs::session_cleanup(
            store.clone(),
            t.session_cleanup_interval,
            background.clone(),
        )),
    ];
    tracing::info!(%http_addr, %gt06_addr, devices, "fleet-server started");

    let running_store = store.clone();
    let token = shutdown.clone();
    let task = tokio::spawn(async move {
        token.cancelled().await;
        tracing::info!("shutting down");
        gw_stop.cancel();
        let _ = gateway_task.await;
        if tokio::time::timeout(DRAIN_TIMEOUT, pipeline_task)
            .await
            .is_err()
        {
            tracing::warn!("pipeline did not drain in time");
        }
        background.cancel();
        dispatcher.stopped().await;
        for task in background_tasks.drain(..) {
            let _ = task.await;
        }
        live.shutdown();
        http_stop.cancel();
        if tokio::time::timeout(Duration::from_secs(10), http_task)
            .await
            .is_err()
        {
            tracing::warn!("HTTP server did not stop in time");
        }
        store.pool().close().await;
        tracing::info!("fleet-server stopped");
    });

    Ok(Running {
        http_addr,
        gt06_addr,
        store: running_store,
        gateway: gw_handle,
        shutdown,
        task,
    })
}
