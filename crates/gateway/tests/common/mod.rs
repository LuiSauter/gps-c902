//! Shared helpers: a gateway on an ephemeral port, a raw GT06 test client and the
//! simulator configuration used by the integration tests.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::time::Duration;

use gateway::{
    AllowAll, CancellationToken, DeviceDirectory, Gateway, GatewayConfig, GatewayEvent,
    GatewayHandle,
};
use gt06::{AlarmCode, FrameDecoder, Imei, Packet, ServerPacket, TerminalAlarm, TerminalInfo};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::Receiver;
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout, timeout_at};

pub const STEP: Duration = Duration::from_secs(5);

/// Vendor examples (`docs/c902-device.md` §5).
pub const LOGIN_HEX: &str = "78780D01035341353215036200022D060D0A";
pub const LOGIN_ACK_HEX: &str = "787805010002EB470D0A";
pub const HEARTBEAT_HEX: &str = "78780A134401040001000508450D0A";
pub const HEARTBEAT_ACK_HEX: &str = "787805130005AFD50D0A";
pub const POSITION_HEX: &str =
    "78781F120B081D112E10CF027AC7EB0C46584900148F01CC00287D001FB8000380810D0A";
pub const ICCID_HEX: &str =
    "79790020940A01234567890666680460085452708410898604D4222280228410000C90730D0A";
pub const ICCID_ACK_HEX: &str = "79790006940A000CE9220D0A";
pub const VENDOR_IMEI: &str = "353413532150362";

pub fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

pub fn imei(n: u64) -> Imei {
    Imei::new(&format!("{n:015}")).expect("valid IMEI")
}

pub fn login(imei: &Imei, serial: u16) -> Vec<u8> {
    Packet::Login {
        imei: imei.clone(),
        type_id: None,
        timezone_language: None,
    }
    .encode(serial)
    .expect("encode login")
}

pub fn heartbeat(serial: u16) -> Vec<u8> {
    Packet::Heartbeat {
        terminal: TerminalInfo::from_byte(0x44),
        voltage_level: 6,
        gsm_level: 4,
        alarm: AlarmCode::Normal,
        language: 2,
    }
    .encode(serial)
    .expect("encode heartbeat")
}

pub fn alarm(serial: u16) -> Vec<u8> {
    let Ok(Some((frame, _))) = gt06::split_frame(&unhex(POSITION_HEX)) else {
        panic!("vendor position")
    };
    let Ok(Packet::Location { gps, lbs }) = Packet::decode(&frame) else {
        panic!("vendor position decodes")
    };
    Packet::Alarm {
        gps,
        lbs_length: 9,
        lbs,
        terminal: TerminalInfo {
            fuel_cut: false,
            gps_tracking: true,
            alarm: TerminalAlarm::Sos,
            charging: true,
            acc: true,
            armed: false,
        },
        voltage_level: 6,
        gsm_level: 4,
        alarm: AlarmCode::Sos,
        language: 2,
    }
    .encode(serial)
    .expect("encode alarm")
}

pub fn reply(server_flag: u32, text: &str, serial: u16) -> Vec<u8> {
    Packet::CommandReply {
        server_flag,
        text: text.into(),
        language: 2,
    }
    .encode(serial)
    .expect("encode reply")
}

pub fn cfg() -> GatewayConfig {
    GatewayConfig {
        listen_addr: "127.0.0.1:0".into(),
        ..GatewayConfig::default()
    }
}

pub struct TestGateway {
    pub addr: SocketAddr,
    pub handle: GatewayHandle,
    pub events: Receiver<GatewayEvent>,
    pub shutdown: CancellationToken,
    pub task: JoinHandle<()>,
}

pub async fn start(cfg: GatewayConfig) -> TestGateway {
    start_with(cfg, AllowAll).await
}

pub async fn start_with<D: DeviceDirectory>(cfg: GatewayConfig, dir: D) -> TestGateway {
    let (gw, events) = Gateway::bind(cfg, dir).await.expect("bind");
    let addr = gw.local_addr().expect("local addr");
    let handle = gw.handle();
    let shutdown = CancellationToken::new();
    let task = tokio::spawn(gw.run(shutdown.clone()));
    TestGateway {
        addr,
        handle,
        events,
        shutdown,
        task,
    }
}

/// Next event matching `pred` within `t` (panics otherwise).
pub async fn wait_event(
    rx: &mut Receiver<GatewayEvent>,
    t: Duration,
    mut pred: impl FnMut(&GatewayEvent) -> bool,
) -> GatewayEvent {
    timeout(t, async {
        loop {
            let ev = rx.recv().await.expect("event stream open");
            if pred(&ev) {
                return ev;
            }
        }
    })
    .await
    .expect("expected event in time")
}

#[derive(Debug)]
pub enum Read {
    Packet(ServerPacket, Vec<u8>),
    Closed,
    Timeout,
}

/// A hand-driven device connection.
pub struct RawDevice {
    pub stream: TcpStream,
    decoder: FrameDecoder,
}

impl RawDevice {
    pub async fn connect(addr: SocketAddr) -> Self {
        let stream = timeout(STEP, TcpStream::connect(addr))
            .await
            .expect("connect in time")
            .expect("connect");
        stream.set_nodelay(true).expect("nodelay");
        RawDevice {
            stream,
            decoder: FrameDecoder::new(),
        }
    }

    pub async fn send(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).await.expect("write");
    }

    pub async fn read(&mut self, t: Duration) -> Read {
        let deadline = Instant::now() + t;
        loop {
            if let Some(frame) = self.decoder.next_frame().expect("server frames are valid") {
                let raw = frame.encode().expect("re-encode");
                return Read::Packet(ServerPacket::decode(&frame).expect("decode"), raw);
            }
            let mut buf = [0u8; 1024];
            match timeout_at(deadline, self.stream.read(&mut buf)).await {
                Err(_) => return Read::Timeout,
                Ok(Ok(0)) | Ok(Err(_)) => return Read::Closed,
                Ok(Ok(n)) => self.decoder.push(&buf[..n]),
            }
        }
    }

    /// Next server frame (raw bytes); panics on close or timeout.
    pub async fn expect_frame(&mut self) -> (ServerPacket, Vec<u8>) {
        match self.read(STEP).await {
            Read::Packet(p, raw) => (p, raw),
            other => panic!("expected a server frame, got {other:?}"),
        }
    }

    /// Sends a login and returns the time until its ACK arrived.
    pub async fn login(&mut self, imei: &Imei) -> Duration {
        let t0 = Instant::now();
        self.send(&login(imei, 1)).await;
        match self.expect_frame().await {
            (ServerPacket::Ack { proto: 0x01, .. }, _) => t0.elapsed(),
            other => panic!("expected login ACK, got {other:?}"),
        }
    }

    /// `true` if the server closes the connection within `t`.
    pub async fn closed_within(&mut self, t: Duration) -> bool {
        let deadline = Instant::now() + t;
        loop {
            match self
                .read(deadline.saturating_duration_since(Instant::now()))
                .await
            {
                Read::Closed => return true,
                Read::Timeout => return false,
                Read::Packet(..) => {}
            }
        }
    }
}

/// Simulator fleet with fast timings, pointed at `addr`.
pub fn sim(addr: SocketAddr, imei_base: u64, devices: u32) -> simulator::SimConfig {
    simulator::SimConfig {
        host: addr.ip().to_string(),
        port: addr.port(),
        devices,
        imei_base,
        interval: Duration::from_millis(200),
        heartbeat: Duration::from_millis(300),
        ack_timeout: Duration::from_secs(1),
        backoff_initial: Duration::from_millis(100),
        backoff_max: Duration::from_secs(1),
        ..simulator::SimConfig::default()
    }
}

pub fn abort_all(handles: Vec<JoinHandle<()>>) {
    for h in handles {
        h.abort();
    }
}
