//! `fleet-server` command line (`docs/config.md`).

use std::io::BufRead;
use std::path::PathBuf;
use std::process::ExitCode;

use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand, ValueEnum};
use gateway::{CancellationToken, Capture};
use server::Config;
use store::{Role, Store};

/// Fleet platform server for the dimax C902 trackers.
#[derive(Debug, Parser)]
#[command(name = "fleet-server", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RoleArg {
    Operator,
    Viewer,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Starts the GT06 gateway, the pipeline, the HTTP API, WebSocket and the web app.
    /// Runs pending migrations on start.
    Serve,
    /// Field-test mode: ACKs every device and logs every frame (hex, UTC) to stdout and
    /// to --out. Needs no database.
    Capture {
        /// Also append the lines to this file.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Applies database migrations, then exits.
    Migrate,
    /// Creates a user; reads the password from stdin.
    CreateUser {
        /// Login e-mail (stored in lower case).
        #[arg(long)]
        email: String,
        /// Role.
        #[arg(long, value_enum)]
        role: RoleArg,
    },
    /// Rebuilds positions, status and events from raw_packets received in [from, to).
    Reprocess {
        /// Start (ISO 8601, e.g. 2026-12-01T00:00:00Z). Default: the oldest packet.
        #[arg(long)]
        from: Option<DateTime<Utc>>,
        /// End, exclusive. Default: now.
        #[arg(long)]
        to: Option<DateTime<Utc>>,
    },
    /// Imports an OpenCellID CSV of cell tower locations (LBS fallback).
    ImportCells {
        /// OpenCellID CSV file (uncompressed).
        file: PathBuf,
        /// Mobile country code to keep (Bolivia: 736).
        #[arg(long, default_value_t = 736)]
        mcc: i32,
    },
}

fn init_logging() {
    use std::io::IsTerminal;
    tracing_subscriber::fmt()
        // Plain text for the journal (systemd) and files; colours only on a terminal.
        .with_ansi(std::io::stdout().is_terminal())
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
}

/// SIGINT or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(error = %e, "cannot listen for SIGTERM");
                    let _ = ctrl_c.await;
                    return;
                }
            };
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = ctrl_c.await;
    }
}

async fn connect(config: &Config) -> anyhow::Result<Store> {
    let store = Store::connect(config.require_database_url()?, 4).await?;
    store.migrate().await?;
    Ok(store)
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    let config = Config::from_env()?;
    match cli.command {
        Cmd::Serve => {
            let running = server::start(config).await?;
            let token = running.shutdown_token();
            tokio::spawn(async move {
                shutdown_signal().await;
                token.cancel();
            });
            running.wait().await;
        }
        Cmd::Capture { out } => {
            let capture = Capture::bind_with(config.gateway, out).await?;
            tracing::info!(addr = %capture.local_addr()?, "capture mode");
            let token = CancellationToken::new();
            let stop = token.clone();
            tokio::spawn(async move {
                shutdown_signal().await;
                stop.cancel();
            });
            capture.run(token).await?;
        }
        Cmd::Migrate => {
            connect(&config).await?;
            println!("migrations applied");
        }
        Cmd::CreateUser { email, role } => {
            let mut password = String::new();
            std::io::stdin().lock().read_line(&mut password)?;
            let password = password.trim_end_matches(['\r', '\n']);
            let store = connect(&config).await?;
            let role = match role {
                RoleArg::Operator => Role::Operator,
                RoleArg::Viewer => Role::Viewer,
            };
            let user = server::admin::create_user(&store, &email, password, role).await?;
            println!("created user {} ({})", user.email, user.role);
        }
        Cmd::Reprocess { from, to } => {
            let store = connect(&config).await?;
            let from = from.unwrap_or(DateTime::UNIX_EPOCH);
            let to = to.unwrap_or_else(Utc::now);
            let r = server::reprocess::run(&store, from, to).await?;
            println!(
                "raw packets {}, processed {}, skipped {}, undecodable {}; positions +{} ~{} rejected {}; status +{} ~{}; new events {}",
                r.raw_packets,
                r.processed,
                r.skipped,
                r.undecodable,
                r.stats.positions_inserted,
                r.stats.positions_updated,
                r.stats.positions_rejected,
                r.stats.statuses_inserted,
                r.stats.statuses_updated,
                r.stats.events
            );
        }
        Cmd::ImportCells { file, mcc } => {
            let store = connect(&config).await?;
            let f = tokio::fs::File::open(&file).await?;
            let stats = store
                .import_cell_towers(tokio::io::BufReader::new(f), Some(mcc))
                .await?;
            println!(
                "rows {}, imported {}, other MCC {}, invalid {}",
                stats.rows, stats.imported, stats.filtered, stats.invalid
            );
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    // Before logging starts, so RUST_LOG may come from the file too.
    let env_file = server::envfile::load();
    init_logging();
    match env_file {
        Ok(Some(path)) => tracing::info!(file = %path.display(), "environment file loaded"),
        Ok(None) => {}
        Err(e) => {
            eprintln!("fleet-server: {e:#}");
            return ExitCode::FAILURE;
        }
    }
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fleet-server: {e:#}");
            ExitCode::FAILURE
        }
    }
}
