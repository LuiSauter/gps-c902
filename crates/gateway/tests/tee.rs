//! Tee mode: a second backend receives the exact inbound byte stream.

mod common;

use std::time::Duration;

use common::*;
use gateway::GatewayConfig;
use gt06::ServerPacket;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::timeout;

#[tokio::test]
async fn tee_backend_receives_the_same_raw_bytes() {
    let tee = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tee_addr = tee.local_addr().unwrap();
    let gw = start(GatewayConfig {
        tee_addr: Some(tee_addr.to_string()),
        ..cfg()
    })
    .await;

    let mut sent = Vec::new();
    let mut dev = RawDevice::connect(gw.addr).await;
    for chunk in [
        unhex(LOGIN_HEX),
        unhex(HEARTBEAT_HEX),
        vec![0xDE, 0xAD, 0xBE, 0xEF],
        unhex(POSITION_HEX),
    ] {
        dev.send(&chunk).await;
        sent.extend_from_slice(&chunk);
    }
    // The device is served normally.
    assert!(matches!(
        dev.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x01, .. }
    ));
    assert!(matches!(
        dev.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x13, .. }
    ));

    let (mut backend, _) = timeout(STEP, tee.accept()).await.unwrap().unwrap();
    // Replies from the second backend are ignored and never reach the device.
    backend.write_all(&gt06::ack(0x01, 2)).await.unwrap();
    let mut got = vec![0u8; sent.len()];
    timeout(STEP, backend.read_exact(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hex(&got), hex(&sent));
    assert!(matches!(
        dev.read(Duration::from_millis(300)).await,
        Read::Timeout
    ));

    // The device keeps working, and the copy continues.
    dev.send(&heartbeat(9)).await;
    assert!(matches!(
        dev.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x13, .. }
    ));
    let mut more = vec![0u8; heartbeat(9).len()];
    timeout(STEP, backend.read_exact(&mut more))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(more, heartbeat(9));
    assert!(gw.handle.metrics().tee_bytes >= (sent.len() + more.len()) as u64);

    // When the device leaves, the tee connection closes too.
    drop(dev);
    let mut rest = Vec::new();
    let n = timeout(STEP, backend.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn tee_failure_never_affects_the_device() {
    // Nothing listens on the tee address.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = unused.local_addr().unwrap();
    drop(unused);
    let gw = start(GatewayConfig {
        tee_addr: Some(dead.to_string()),
        ..cfg()
    })
    .await;
    let id = imei(890_000_000_000_001);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;
    for serial in 2..6 {
        dev.send(&heartbeat(serial)).await;
        assert!(matches!(
            dev.expect_frame().await.0,
            ServerPacket::Ack { proto: 0x13, .. }
        ));
    }
    assert!(gw.handle.is_online(&id));
    let m = gw.handle.metrics();
    assert!(m.tee_connect_failures >= 1, "{m:?}");
    assert!(m.tee_dropped_bytes > 0, "{m:?}");
}

#[tokio::test]
async fn tee_reconnects_and_replays_the_login() {
    let tee = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw = start(GatewayConfig {
        tee_addr: Some(tee.local_addr().unwrap().to_string()),
        ..cfg()
    })
    .await;
    let id = imei(891_000_000_000_001);
    let login_bytes = login(&id, 1);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;

    let (mut first, _) = timeout(STEP, tee.accept()).await.unwrap().unwrap();
    let mut got = vec![0u8; login_bytes.len()];
    first.read_exact(&mut got).await.unwrap();
    assert_eq!(got, login_bytes);
    drop(first); // the second backend restarts

    // Keep the device talking until the tee reconnects (backoff starts at 1 s).
    let accept = tokio::spawn(async move { tee.accept().await.unwrap().0 });
    let mut serial = 2;
    while !accept.is_finished() {
        dev.send(&heartbeat(serial)).await;
        dev.expect_frame().await;
        serial += 1;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(serial < 100, "tee did not reconnect");
    }
    let mut second = accept.await.unwrap();
    let mut got = vec![0u8; login_bytes.len()];
    timeout(STEP, second.read_exact(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        got, login_bytes,
        "the login is replayed on a new tee connection"
    );
}
