//! End-to-end simulator tests against an in-test GT06 server that ACKs login and heartbeat.

use std::time::Duration;

use gt06::{AlarmCode, FrameDecoder, Packet, TerminalAlarm, ack, command, split_frame};
use simulator::{Scenario, SimConfig, Tuning, spawn};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const IMEI_BASE: u64 = 860_000_000_000_042;
const STEP: Duration = Duration::from_secs(10);

/// One accepted device connection. ACKs login and heartbeat like the real gateway.
struct ServerConn {
    stream: TcpStream,
    decoder: FrameDecoder,
    ack_login: bool,
}

impl ServerConn {
    async fn accept(listener: &TcpListener) -> Self {
        let (stream, _) = timeout(STEP, listener.accept())
            .await
            .expect("device connects")
            .unwrap();
        ServerConn {
            stream,
            decoder: FrameDecoder::new(),
            ack_login: true,
        }
    }

    /// Next decoded device packet; `None` when the device closed the connection.
    async fn next(&mut self) -> Option<Packet> {
        loop {
            if let Some(frame) = self
                .decoder
                .next_frame()
                .expect("simulator sends valid frames")
            {
                let packet = Packet::decode(&frame).expect("simulator packets decode");
                let must_ack = match packet {
                    Packet::Login { .. } => self.ack_login,
                    Packet::Heartbeat { .. } | Packet::Alarm { .. } => true,
                    _ => false,
                };
                if must_ack {
                    self.stream
                        .write_all(&ack(frame.proto, frame.serial))
                        .await
                        .unwrap();
                }
                return Some(packet);
            }
            let mut buf = [0u8; 512];
            let n = timeout(STEP, self.stream.read(&mut buf))
                .await
                .expect("device keeps talking")
                .unwrap_or(0);
            if n == 0 {
                return None;
            }
            self.decoder.push(buf.get(..n).unwrap());
        }
    }

    async fn next_matching(&mut self, pred: impl Fn(&Packet) -> bool) -> Packet {
        loop {
            let p = self.next().await.expect("connection open");
            if pred(&p) {
                return p;
            }
        }
    }

    async fn send(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).await.unwrap();
    }
}

async fn listener() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

fn config(port: u16, scenario: Scenario) -> SimConfig {
    SimConfig {
        host: "127.0.0.1".into(),
        port,
        devices: 1,
        imei_base: IMEI_BASE,
        interval: Duration::from_millis(40),
        heartbeat: Duration::from_millis(150),
        scenario,
        ack_timeout: Duration::from_millis(500),
        backoff_initial: Duration::from_millis(50),
        backoff_max: Duration::from_millis(200),
        tuning: Tuning {
            alarm_every_ticks: 2,
            online_ticks: 2,
            offline_ticks: 3,
            ..Tuning::default()
        },
        ..SimConfig::default()
    }
}

fn login_imei(p: &Packet) -> String {
    match p {
        Packet::Login { imei, .. } => imei.as_str().to_string(),
        other => panic!("expected login first, got {other:?}"),
    }
}

#[tokio::test]
async fn logs_in_reports_bolivian_positions_and_obeys_fuel_cut() {
    let (listener, port) = listener().await;
    let handles = spawn(config(port, Scenario::Normal)).unwrap();
    let mut conn = ServerConn::accept(&listener).await;

    let login = conn.next().await.unwrap();
    assert_eq!(login_imei(&login), "860000000000042");

    let Packet::LocationV3 { gps, reupload, .. } = conn
        .next_matching(|p| matches!(p, Packet::LocationV3 { .. }))
        .await
    else {
        unreachable!()
    };
    assert!(
        gps.latitude < -16.0 && gps.latitude > -17.0,
        "{}",
        gps.latitude
    );
    assert!(
        gps.longitude < -68.0 && gps.longitude > -68.3,
        "{}",
        gps.longitude
    );
    assert!(gps.fixed);
    assert!(!reupload);

    conn.send(&command(0xCAFE_BABE, "DYD,000000#", 1).unwrap())
        .await;
    let reply = conn
        .next_matching(|p| matches!(p, Packet::CommandReply { .. }))
        .await;
    assert_eq!(
        reply,
        Packet::CommandReply {
            server_flag: 0xCAFE_BABE,
            text: "DYD=Success!".into(),
            language: 2
        }
    );

    // Heartbeat reflects the cut in terminal-info bit 7.
    let Packet::Heartbeat { terminal, .. } = conn
        .next_matching(|p| matches!(p, Packet::Heartbeat { .. }))
        .await
    else {
        unreachable!()
    };
    assert!(terminal.fuel_cut);

    // A second DYD answers like the vendor firmware.
    conn.send(&command(0x0000_0002, "DYD,000000#", 2).unwrap())
        .await;
    let Packet::CommandReply {
        server_flag, text, ..
    } = conn
        .next_matching(|p| matches!(p, Packet::CommandReply { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(server_flag, 2);
    assert_eq!(
        text,
        "Already in the state of fuel supply cut off,the command is not running!"
    );

    conn.send(&command(0x0000_0003, "HFYD,000000#", 3).unwrap())
        .await;
    let Packet::CommandReply { text, .. } = conn
        .next_matching(|p| matches!(p, Packet::CommandReply { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(text, "HFYD=Success!");
    let Packet::Heartbeat { terminal, .. } = conn
        .next_matching(|p| matches!(p, Packet::Heartbeat { .. }))
        .await
    else {
        unreachable!()
    };
    assert!(!terminal.fuel_cut);

    // Other commands: "<CMD>=OK"; protocol settings answer like the appendix.
    conn.send(&command(4, "STATUS#", 4).unwrap()).await;
    let Packet::CommandReply { text, .. } = conn
        .next_matching(|p| matches!(p, Packet::CommandReply { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(text, "STATUS=OK");
    conn.send(&command(5, "SZCS#GT06SEL=1", 5).unwrap()).await;
    let Packet::CommandReply { text, .. } = conn
        .next_matching(|p| matches!(p, Packet::CommandReply { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(text, "SETOK: GT06SEL=1,SZCS");

    for h in handles {
        h.abort();
    }
}

#[tokio::test]
async fn offline_points_are_reuploaded_after_reconnect() {
    let (listener, port) = listener().await;
    let handles = spawn(config(port, Scenario::Offline)).unwrap();

    // Connection 1: live points until coverage is lost (the device closes the socket).
    let mut first = ServerConn::accept(&listener).await;
    login_imei(&first.next().await.unwrap());
    let mut live = Vec::new();
    while let Some(p) = first.next().await {
        if let Packet::LocationV3 { reupload, gps, .. } = p {
            assert!(!reupload);
            live.push(gps.datetime);
        }
    }
    assert_eq!(live.len(), 2, "online_ticks live points before the gap");

    // Connection 2: login, then the buffered points flagged reupload=true, then live again.
    let mut second = ServerConn::accept(&listener).await;
    assert_eq!(login_imei(&second.next().await.unwrap()), "860000000000042");
    let mut buffered = Vec::new();
    loop {
        let p = second
            .next_matching(|p| matches!(p, Packet::LocationV3 { .. }))
            .await;
        let Packet::LocationV3 { reupload, gps, .. } = p else {
            unreachable!()
        };
        if !reupload {
            assert!(gps.latitude < 0.0 && gps.longitude < 0.0);
            break;
        }
        buffered.push(gps.datetime);
    }
    assert_eq!(buffered.len(), 3, "offline_ticks buffered points");
    assert!(
        buffered.windows(2).all(|w| w[0] <= w[1]),
        "device-time order"
    );
    assert!(live.last().unwrap() <= buffered.first().unwrap());

    for h in handles {
        h.abort();
    }
}

#[tokio::test]
async fn alarms_scenario_sends_sos_power_cut_and_shock() {
    let (listener, port) = listener().await;
    let handles = spawn(config(port, Scenario::Alarms)).unwrap();
    let mut conn = ServerConn::accept(&listener).await;
    login_imei(&conn.next().await.unwrap());
    let mut seen = Vec::new();
    while seen.len() < 3 {
        if let Packet::Alarm {
            alarm,
            terminal,
            gps,
            ..
        } = conn
            .next_matching(|p| matches!(p, Packet::Alarm { .. }))
            .await
        {
            assert!(gps.latitude < 0.0 && gps.longitude < 0.0);
            seen.push((alarm, terminal.alarm));
        }
    }
    assert_eq!(
        seen,
        vec![
            (AlarmCode::Sos, TerminalAlarm::Sos),
            (AlarmCode::PowerCut, TerminalAlarm::PowerCut),
            (AlarmCode::Shock, TerminalAlarm::Shock),
        ]
    );
    for h in handles {
        h.abort();
    }
}

#[tokio::test]
async fn missing_login_ack_makes_the_device_reconnect() {
    let (listener, port) = listener().await;
    let mut cfg = config(port, Scenario::Normal);
    cfg.ack_timeout = Duration::from_millis(150);
    let handles = spawn(cfg).unwrap();

    let mut silent = ServerConn::accept(&listener).await;
    silent.ack_login = false;
    login_imei(&silent.next().await.unwrap());
    // No ACK: the device gives up on this connection and logs in again.
    let mut retry = ServerConn::accept(&listener).await;
    assert_eq!(login_imei(&retry.next().await.unwrap()), "860000000000042");
    drop(silent);
    for h in handles {
        h.abort();
    }
}

#[tokio::test]
async fn several_devices_use_consecutive_imeis() {
    let (listener, port) = listener().await;
    let mut cfg = config(port, Scenario::Normal);
    cfg.devices = 3;
    let handles = spawn(cfg).unwrap();
    let mut imeis = Vec::new();
    let mut conns = Vec::new();
    for _ in 0..3 {
        let mut c = ServerConn::accept(&listener).await;
        imeis.push(login_imei(&c.next().await.unwrap()));
        conns.push(c);
    }
    imeis.sort();
    assert_eq!(
        imeis,
        vec!["860000000000042", "860000000000043", "860000000000044"]
    );
    for h in handles {
        h.abort();
    }
}

#[test]
fn imei_overflow_is_rejected() {
    let cfg = SimConfig {
        imei_base: 999_999_999_999_999,
        devices: 2,
        ..SimConfig::default()
    };
    assert!(cfg.validate().is_err());
    let ok = SimConfig {
        imei_base: 999_999_999_999_998,
        devices: 2,
        ..SimConfig::default()
    };
    assert!(ok.validate().is_ok());
}

#[test]
fn route_frames_are_valid_gt06() {
    // The default route encodes to frames the splitter accepts.
    let route = simulator::Route::la_paz();
    assert!(route.length_m() > 3_000.0);
    let p = route.position_at(route.length_m() * 1.5);
    assert!(p.latitude < 0.0 && p.longitude < 0.0);
    let pkt = Packet::Location {
        gps: gt06::GpsInfo {
            datetime: gt06::DateTime::new(2026, 1, 1, 0, 0, 0).unwrap(),
            gps_info_len: 12,
            satellites: 8,
            latitude: p.latitude,
            longitude: p.longitude,
            speed_kmh: 30,
            course: p.course,
            fixed: true,
            differential: false,
        },
        lbs: gt06::Lbs {
            mcc: 736,
            mnc: 2,
            lac: 1,
            cell_id: 1,
        },
    };
    let raw = pkt.encode(1).unwrap();
    assert!(split_frame(&raw).unwrap().is_some());
}
