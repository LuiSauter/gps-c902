//! The real C902 answers commands with `0x21` and sends alarms with `0x26`
//! (odd/tasks/gt06-replies.md L2/L3): queued commands end `acknowledged` (or `failed`
//! for error replies, exactly as with `0x15`) and the `0x26` shock alarm becomes a
//! `vibration` event.

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use chrono::Utc;
use common::*;
use gt06::{Frame, FrameDecoder, Imei, Packet, ServerPacket};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout_at};

/// Production `0x26` shock alarm (2026-12-26 15:30:13 UTC, serial `09af`), verbatim.
const ALARM_26: &str =
    "787825261a0c1a0f1e0dcf01e817c206c76eaf3158fd080000000000000000cd0604030209afb0dc0d0a";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// A hand-driven C902: logs in, reads server frames and writes raw frames.
struct C902 {
    stream: TcpStream,
    decoder: FrameDecoder,
}

impl C902 {
    async fn login(addr: SocketAddr, imei: &str) -> C902 {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let login = Packet::Login {
            imei: Imei::new(imei).unwrap(),
            type_id: None,
            timezone_language: None,
        };
        stream.write_all(&login.encode(1).unwrap()).await.unwrap();
        let mut device = C902 {
            stream,
            decoder: FrameDecoder::new(),
        };
        match device.next().await {
            (ServerPacket::Ack { proto: 0x01, .. }, _) => device,
            other => panic!("expected the login ACK, got {other:?}"),
        }
    }

    /// The next server frame within 10 s, decoded and raw.
    async fn next(&mut self) -> (ServerPacket, Vec<u8>) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(frame) = self.decoder.next_frame().unwrap() {
                let raw = frame.encode().unwrap();
                return (ServerPacket::decode(&frame).unwrap(), raw);
            }
            let mut buf = [0u8; 1024];
            match timeout_at(deadline, self.stream.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => self.decoder.push(&buf[..n]),
                other => panic!("no server frame: {other:?}"),
            }
        }
    }

    /// The next command (flag, text).
    async fn command(&mut self) -> (u32, String) {
        loop {
            if let (ServerPacket::Command { server_flag, text }, _) = self.next().await {
                return (server_flag, text);
            }
        }
    }

    /// Answers with a `0x21` in the C902's shape: `79 79` frame, flag, encoding `01`, text.
    async fn reply_0x21(&mut self, server_flag: u32, text: &str, serial: u16) {
        let mut content = server_flag.to_be_bytes().to_vec();
        content.push(0x01);
        content.extend_from_slice(text.as_bytes());
        let raw = Frame {
            extended: true,
            proto: 0x21,
            content,
            serial,
        }
        .encode()
        .unwrap();
        self.stream.write_all(&raw).await.unwrap();
    }
}

/// A registered device whose profile counts as applied (no profile commands on login).
async fn applied_device(srv: &TestServer, s: &Session, imei: &str) -> i64 {
    let id = s.register(imei, "C902").await;
    srv.db
        .store()
        .await
        .mark_profile_applied(id, Utc::now() + chrono::Duration::seconds(1))
        .await
        .unwrap();
    id
}

async fn post_raw(s: &Session, id: i64, text: &str) -> i64 {
    let res = s
        .post(
            &format!("/api/devices/{id}/commands"),
            json!({"type": "raw", "params": {"text": text}}),
        )
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text);
    res.body["id"].as_i64().unwrap()
}

async fn finished(s: &Session, cid: i64) -> Value {
    eventually(15, || async {
        let c = s.get(&format!("/api/commands/{cid}")).await.body;
        let status = c["status"].as_str()?;
        (status != "pending" && status != "sent").then_some(c)
    })
    .await
}

/// L3.1/L3.3: `0x21` replies flow through the same flag matching as `0x15`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_commands_answered_with_0x21_end_acknowledged_or_failed() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "869890085227852";
    let id = applied_device(&srv, &s, imei).await;
    let mut dev = C902::login(srv.gt06, imei).await;
    eventually(10, || async {
        let d = s.get(&format!("/api/devices/{id}")).await.body;
        (d["online"] == true).then_some(())
    })
    .await;

    let cid = post_raw(&s, id, "CENTER,A,+59170829053#").await;
    let (flag, text) = dev.command().await;
    assert_eq!(text, "CENTER,A,+59170829053#");
    dev.reply_0x21(flag, "CENTER,A:+59170829053", 0x09f6).await;
    let c = finished(&s, cid).await;
    assert_eq!(c["status"], "acknowledged", "{c}");
    assert_eq!(c["reply"], "CENTER,A:+59170829053");
    assert_eq!(c["error"], Value::Null);

    // An error word in the reply fails the command, exactly as with 0x15.
    let cid = post_raw(&s, id, "TIMER,5,300#").await;
    let (flag2, text) = dev.command().await;
    assert_eq!(text, "TIMER,5,300#");
    assert_ne!(flag2, flag);
    dev.reply_0x21(flag2, "TIMER:Format error!", 0x0a2a).await;
    let c = finished(&s, cid).await;
    assert_eq!(c["status"], "failed", "{c}");
    assert_eq!(c["reply"], "TIMER:Format error!");
    srv.stop().await;
}

/// L3.2/L3.3: the production `0x26` frame is ACKed like `0x16` and becomes `vibration`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_production_0x26_alarm_creates_a_vibration_event() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "869890085227852";
    let id = applied_device(&srv, &s, imei).await;
    let mut dev = C902::login(srv.gt06, imei).await;

    dev.stream.write_all(&unhex(ALARM_26)).await.unwrap();
    let (ack, raw) = dev.next().await;
    assert!(
        matches!(ack, ServerPacket::Ack { proto: 0x26, .. }),
        "{ack:?}"
    );
    assert_eq!(raw, gt06::ack(0x26, 0x09af));

    let path = format!(
        "/api/events?from=2026-12-26T00:00:00Z&to=2026-12-27T00:00:00Z&device_id={id}&type=vibration"
    );
    let events = eventually(15, || async {
        let list = s.get(&path).await.body;
        let list = list.as_array()?.clone();
        (!list.is_empty()).then_some(list)
    })
    .await;
    assert_eq!(events.len(), 1, "{events:?}");
    let e = &events[0];
    assert_eq!(e["device_id"], id);
    assert_eq!(e["type"], "vibration");
    assert_eq!(e["details"]["alarm_code"], 3);
    assert_eq!(e["time"], "2026-12-26T15:30:13Z");
    assert!(e["lat"].as_f64().unwrap() < 0.0);
    assert!(e["lon"].as_f64().unwrap() < 0.0);
    srv.stop().await;
}
