//! The `fleet-server` binary: `capture`, `migrate`, `create-user`, `import-cells` (and the
//! LBS fallback that uses the imported cells), and the environment file it loads.

mod common;

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use common::*;
use gt06::{DateTime as GtTime, GpsInfo, Imei, Lbs, Packet};
use reqwest::StatusCode;
use simulator::Scenario;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const BIN: &str = env!("CARGO_BIN_EXE_fleet-server");

/// The binary with a clean `FLEET_*` / `ADMIN_*` environment plus `vars`.
fn fleet(args: &[&str], vars: &[(&str, &str)]) -> Command {
    let mut cmd = Command::new(BIN);
    for (k, _) in std::env::vars() {
        if k.starts_with("FLEET_") || k.starts_with("ADMIN_") {
            cmd.env_remove(k);
        }
    }
    cmd.args(args).env("RUST_LOG", "warn");
    for (k, v) in vars {
        cmd.env(k, v);
    }
    cmd
}

async fn output(mut cmd: Command, stdin: Option<&str>) -> Output {
    let stdin = stdin.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        if let Some(input) = stdin {
            pipe.write_all(input.as_bytes()).unwrap();
        }
        drop(pipe);
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_writes_one_line_per_frame_and_stops_on_sigterm() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let dir = TempDir::new("fleet_capture");
    let file = dir.0.join("capture.log");
    let addr = format!("127.0.0.1:{port}");
    let mut child = fleet(
        &["capture", "--out", file.to_str().unwrap()],
        &[("FLEET_GT06_ADDR", &addr)],
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    eventually(10, || async {
        tokio::net::TcpStream::connect(&addr).await.ok().map(|_| ())
    })
    .await;

    let gt06 = addr.parse().unwrap();
    let mut sim = Sim::start(sim_config(gt06, 860_000_000_000_701, Scenario::Normal));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    sim.stop();

    let killed = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let status = tokio::task::spawn_blocking(move || child.wait().unwrap())
        .await
        .unwrap();
    assert!(
        status.success(),
        "capture exits cleanly on SIGTERM: {status}"
    );

    let log = std::fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert!(lines.len() >= 6, "{log}");
    let imei = "860000000000701";
    assert!(
        lines
            .iter()
            .any(|l| l.contains(&format!(" in {imei} 7878")) && l.contains("LOGIN imei=")),
        "{log}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains(&format!(" out {imei} 787805")) && l.contains("ACK proto=0x01")),
        "{log}"
    );
    assert!(lines.iter().any(|l| l.contains("LOCATION")), "{log}");
    // `<UTC time> <peer> <in|out> <imei> <hex> <summary>`
    for line in &lines {
        let mut parts = line.split(' ');
        let time = parts.next().unwrap();
        assert!(time.ends_with('Z') && time.contains('T'), "{line}");
        assert!(parts.next().unwrap().starts_with("127.0.0.1:"), "{line}");
        assert!(matches!(parts.next(), Some("in" | "out")), "{line}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn migrate_and_create_user_read_the_environment_and_stdin() {
    let db = TestDb::new().await;
    let vars = [("FLEET_DATABASE_URL", db.url.as_str())];

    let out = output(fleet(&["migrate"], &vars), None).await;
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "migrations applied");

    let out = output(
        fleet(
            &[
                "create-user",
                "--email",
                "Ana@Example.com",
                "--role",
                "viewer",
            ],
            &vars,
        ),
        Some("una clave segura\n"),
    )
    .await;
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout).trim(),
        "created user ana@example.com (viewer)"
    );
    let store = db.store().await;
    let creds = store
        .user_credentials("ana@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(creds.user.email, "ana@example.com");
    assert_eq!(creds.user.role, store::Role::Viewer);
    assert!(api::verify_password(
        &creds.password_hash,
        "una clave segura"
    ));

    // Same rules as the API: invalid e-mails, short passwords and taken e-mails are refused.
    let out = output(
        fleet(
            &["create-user", "--email", "beto", "--role", "operator"],
            &vars,
        ),
        Some("una clave segura\n"),
    )
    .await;
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("e-mail"),
        "{}",
        text(&out.stderr)
    );
    let out = output(
        fleet(
            &[
                "create-user",
                "--email",
                "beto@example.com",
                "--role",
                "operator",
            ],
            &vars,
        ),
        Some("corta\n"),
    )
    .await;
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("at least 8 characters"),
        "{}",
        text(&out.stderr)
    );
    let out = output(
        fleet(
            &[
                "create-user",
                "--email",
                "ANA@example.com",
                "--role",
                "operator",
            ],
            &vars,
        ),
        Some("otra clave segura\n"),
    )
    .await;
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("taken"), "{}", text(&out.stderr));
    // The old flag is gone.
    let out = output(
        fleet(
            &["create-user", "--username", "carla", "--role", "viewer"],
            &vars,
        ),
        Some("una clave segura\n"),
    )
    .await;
    assert!(!out.status.success());
    assert_eq!(store.count_users().await.unwrap(), 1);

    // Without a database URL every database subcommand fails with a clear message.
    let out = output(fleet(&["migrate"], &[]), None).await;
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("FLEET_DATABASE_URL is required"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_env_file_in_the_working_directory_is_loaded_without_overriding() {
    let db = TestDb::new().await;
    let dir = TempDir::new("fleet_envfile");
    let file = dir.0.join(".env");
    std::fs::write(
        &file,
        format!(
            "# comments and blank lines are fine\n\nFLEET_DATABASE_URL={}\nFLEET_PUBLIC_URL=not-a-url\n",
            db.url
        ),
    )
    .unwrap();
    let in_dir = |vars: &[(&str, &str)]| {
        let mut cmd = fleet(&["migrate"], vars);
        cmd.current_dir(&dir.0);
        cmd
    };

    // Values come from the file when the environment does not set them.
    let out = output(in_dir(&[]), None).await;
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("FLEET_PUBLIC_URL must start with http"),
        "{}",
        text(&out.stderr)
    );

    // A variable already in the environment wins over the file.
    let out = output(
        in_dir(&[("FLEET_PUBLIC_URL", "http://localhost:8080")]),
        None,
    )
    .await;
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout).trim(), "migrations applied");
    let out = output(
        in_dir(&[
            ("FLEET_PUBLIC_URL", "http://localhost:8080"),
            ("FLEET_DATABASE_URL", "postgres://nobody@127.0.0.1:1/none"),
        ]),
        None,
    )
    .await;
    assert!(!out.status.success(), "the environment URL is used");

    // Only the working directory is read, not its parents.
    let child = TempDir(dir.0.join("sub"));
    std::fs::create_dir_all(&child.0).unwrap();
    let mut cmd = fleet(&["migrate"], &[]);
    cmd.current_dir(&child.0);
    let out = output(cmd, None).await;
    assert!(
        text(&out.stderr).contains("FLEET_DATABASE_URL is required"),
        "{}",
        text(&out.stderr)
    );

    // A malformed file stops the binary with a message that names it.
    std::fs::write(&file, "FLEET_PUBLIC_URL='unterminated\n").unwrap();
    let out = output(in_dir(&[]), None).await;
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains(".env"), "{}", text(&out.stderr));
}

fn location(fixed: bool, cell_id: u32) -> Packet {
    let now = chrono::Utc::now().timestamp();
    Packet::Location {
        gps: GpsInfo {
            datetime: GtTime::from_unix(now).unwrap(),
            gps_info_len: 12,
            satellites: 0,
            latitude: 0.0,
            longitude: 0.0,
            speed_kmh: 0,
            course: 0,
            fixed,
            differential: false,
        },
        lbs: Lbs {
            mcc: 736,
            mnc: 2,
            lac: 2560,
            cell_id,
        },
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn import_cells_feeds_the_lbs_fallback() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000801";
    let id = s.register(imei, "Sin GPS").await;

    let dir = TempDir::new("fleet_cells");
    let csv = dir.0.join("cells.csv");
    std::fs::write(
        &csv,
        "radio,mcc,net,area,cell,unit,lon,lat,range,samples,changeable,created,updated,averageSignal\n\
         LTE,736,2,2560,4096,0,-68.1500,-16.5000,1000,12,1,1600000000,1700000000,0\n\
         GSM,724,5,1,1,0,-46.6,-23.5,1000,3,1,1600000000,1700000000,0\n",
    )
    .unwrap();
    let out = output(
        fleet(
            &["import-cells", csv.to_str().unwrap()],
            &[("FLEET_DATABASE_URL", srv.db.url.as_str())],
        ),
        None,
    )
    .await;
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout).trim(),
        "rows 2, imported 1, other MCC 1, invalid 0"
    );

    // A scripted device without a GPS fix: one known cell, one unknown cell.
    let mut tcp = tokio::net::TcpStream::connect(srv.gt06).await.unwrap();
    let login = Packet::Login {
        imei: Imei::new(imei).unwrap(),
        type_id: None,
        timezone_language: None,
    };
    tcp.write_all(&login.encode(1).unwrap()).await.unwrap();
    let mut ack = [0u8; 10];
    tcp.read_exact(&mut ack).await.unwrap();
    assert_eq!(&ack[..4], &[0x78, 0x78, 0x05, 0x01]);
    tcp.write_all(&location(false, 4096).encode(2).unwrap())
        .await
        .unwrap();
    tcp.write_all(&location(false, 9999).encode(3).unwrap())
        .await
        .unwrap();

    let positions = eventually(10, || async {
        let list = s
            .get(&format!("/api/devices/{id}/positions?from={}", hour_ago()))
            .await
            .body;
        let list = list.as_array()?.clone();
        (!list.is_empty()).then_some(list)
    })
    .await;
    let store = srv.db.store().await;
    let rejected = eventually(10, || async {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM raw_packets
              WHERE imei = $1 AND error = 'position rejected: invalid_coordinates'",
        )
        .bind(imei)
        .fetch_one(store.pool())
        .await
        .unwrap();
        (n > 0).then_some(n)
    })
    .await;
    assert_eq!(
        rejected, 1,
        "the unknown cell has no location; (0, 0) is refused"
    );
    assert_eq!(positions.len(), 1);
    let p = &positions[0];
    assert_eq!(p["source"], "lbs");
    assert_eq!(p["valid_fix"], false);
    assert_eq!(p["lat"], -16.5);
    assert_eq!(p["lon"], -68.15);
    let res = s.get(&format!("/api/devices/{id}")).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.body["last_position"]["source"], "lbs");
    drop(tcp);
    srv.stop().await;
}
