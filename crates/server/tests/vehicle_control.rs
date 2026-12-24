//! Engine commands are never delivered late (odd/tasks/manual-vehicle-control.md, L3.3):
//! once accepted they are written at once, or they end `expired` when the device
//! disconnects, the server restarts or `FLEET_COMMAND_TIMEOUT_SECS` passes first. Other
//! commands keep waiting for the device.

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use chrono::Utc;
use common::*;
use gt06::{FrameDecoder, Imei, Packet, ServerPacket};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout_at};

/// A device that logs in and records the command texts it receives, never replying.
struct SilentDevice {
    stream: TcpStream,
    decoder: FrameDecoder,
}

impl SilentDevice {
    async fn login(addr: SocketAddr, imei: &str) -> SilentDevice {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let login = Packet::Login {
            imei: Imei::new(imei).unwrap(),
            type_id: None,
            timezone_language: None,
        };
        stream.write_all(&login.encode(1).unwrap()).await.unwrap();
        let mut device = SilentDevice {
            stream,
            decoder: FrameDecoder::new(),
        };
        match device.next(Duration::from_secs(5)).await {
            Some(ServerPacket::Ack { proto: 0x01, .. }) => device,
            other => panic!("expected the login ACK, got {other:?}"),
        }
    }

    async fn next(&mut self, wait: Duration) -> Option<ServerPacket> {
        let deadline = Instant::now() + wait;
        loop {
            if let Some(frame) = self.decoder.next_frame().unwrap() {
                return Some(ServerPacket::decode(&frame).unwrap());
            }
            let mut buf = [0u8; 1024];
            match timeout_at(deadline, self.stream.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => self.decoder.push(&buf[..n]),
                _ => return None,
            }
        }
    }

    /// Every command text received within `wait`.
    async fn commands(&mut self, wait: Duration) -> Vec<String> {
        let deadline = Instant::now() + wait;
        let mut texts = Vec::new();
        while let Some(packet) = self
            .next(deadline.saturating_duration_since(Instant::now()))
            .await
        {
            if let ServerPacket::Command { text, .. } = packet {
                texts.push(text);
            }
        }
        texts
    }

    /// The next command text within `wait`.
    async fn command(&mut self, wait: Duration) -> String {
        let deadline = Instant::now() + wait;
        loop {
            match self
                .next(deadline.saturating_duration_since(Instant::now()))
                .await
            {
                Some(ServerPacket::Command { text, .. }) => return text,
                Some(_) => {}
                None => panic!("no command within {wait:?}"),
            }
        }
    }
}

/// A registered device whose profile counts as applied (no profile commands on login).
async fn applied_device(srv: &TestServer, s: &Session, imei: &str) -> i64 {
    let id = s.register(imei, "Camión").await;
    srv.db
        .store()
        .await
        .mark_profile_applied(id, Utc::now() + chrono::Duration::seconds(1))
        .await
        .unwrap();
    id
}

async fn wait_online(s: &Session, id: i64, online: bool) {
    eventually(10, || async {
        let d = s.get(&format!("/api/devices/{id}")).await.body;
        (d["online"] == online).then_some(())
    })
    .await;
}

async fn post(s: &Session, id: i64, body: Value) -> i64 {
    let res = s.post(&format!("/api/devices/{id}/commands"), body).await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text);
    assert_eq!(res.body["status"], "pending");
    res.body["id"].as_i64().unwrap()
}

async fn command(s: &Session, cid: i64) -> Value {
    s.get(&format!("/api/commands/{cid}")).await.body
}

/// Waits until the command is `expired` and checks it was never written.
async fn assert_expired_unsent(s: &Session, cid: i64, secs: u64) -> Value {
    let c = eventually(secs, || async {
        let c = command(s, cid).await;
        (c["status"] == "expired").then_some(c)
    })
    .await;
    assert_eq!(c["sent_at"], Value::Null, "{c}");
    c
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_commands_expire_when_the_device_disconnects_before_delivery() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000701";
    let id = applied_device(&srv, &s, imei).await;
    let mut dev = SilentDevice::login(srv.gt06, imei).await;
    wait_online(&s, id, true).await;

    // The unanswered query keeps the device busy for FLEET_COMMAND_TIMEOUT_SECS (5 s).
    post(&s, id, json!({"type": "status_query"})).await;
    assert_eq!(dev.command(Duration::from_secs(5)).await, "STATUS#");
    let cut = post(
        &s,
        id,
        json!({"type": "engine_cut", "params": {"confirm": true}}),
    )
    .await;
    drop(dev);
    let c = assert_expired_unsent(&s, cut, 10).await;
    assert_eq!(
        c["error"],
        "device went offline before the command was written"
    );
    wait_online(&s, id, false).await;

    // Other commands for the offline device stay pending and go out on reconnect.
    let query = post(&s, id, json!({"type": "status_query"})).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(command(&s, query).await["status"], "pending");
    // The first query may hold the worker until its 5 s reply timeout.
    let mut dev = SilentDevice::login(srv.gt06, imei).await;
    assert_eq!(dev.commands(Duration::from_secs(8)).await, ["STATUS#"]);
    let c = command(&s, cut).await;
    assert_eq!(
        (c["status"].as_str(), &c["sent_at"]),
        (Some("expired"), &Value::Null)
    );
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_commands_expire_when_not_written_within_the_command_timeout() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000702";
    let id = applied_device(&srv, &s, imei).await;
    let mut dev = SilentDevice::login(srv.gt06, imei).await;
    wait_online(&s, id, true).await;

    // Two unanswered queries keep the device busy for 2 × 5 s.
    post(&s, id, json!({"type": "status_query"})).await;
    post(&s, id, json!({"type": "param_query"})).await;
    assert_eq!(dev.command(Duration::from_secs(5)).await, "STATUS#");
    let restore = post(
        &s,
        id,
        json!({"type": "engine_restore", "params": {"confirm": true}}),
    )
    .await;
    assert_eq!(
        dev.commands(Duration::from_secs(13)).await,
        ["PARAM#"],
        "the restore is never written"
    );
    assert_expired_unsent(&s, restore, 2).await;
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_commands_expire_when_the_server_restarts_before_delivery() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000703";
    let id = applied_device(&srv, &s, imei).await;
    let mut dev = SilentDevice::login(srv.gt06, imei).await;
    wait_online(&s, id, true).await;

    post(&s, id, json!({"type": "status_query"})).await;
    assert_eq!(dev.command(Duration::from_secs(5)).await, "STATUS#");
    let cut = post(
        &s,
        id,
        json!({"type": "engine_cut", "params": {"confirm": true}}),
    )
    .await;
    let query = post(&s, id, json!({"type": "version_query"})).await;
    srv.restart().await;
    drop(dev);

    let s = srv.login().await;
    let c = assert_expired_unsent(&s, cut, 5).await;
    assert!(
        c["error"]
            .as_str()
            .is_some_and(|e| e.contains("before the command was written")),
        "{c}"
    );
    assert_eq!(command(&s, query).await["status"], "pending");
    let mut dev = SilentDevice::login(srv.gt06, imei).await;
    assert_eq!(dev.commands(Duration::from_secs(4)).await, ["VERSION#"]);
    let c = command(&s, cut).await;
    assert_eq!(
        (c["status"].as_str(), &c["sent_at"]),
        (Some("expired"), &Value::Null)
    );
    srv.stop().await;
}
