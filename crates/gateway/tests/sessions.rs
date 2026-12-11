//! Gateway sessions over real TCP: ACKs, events, allowlist, replacement, robustness.

mod common;

use std::collections::HashSet;
use std::time::Duration;

use common::*;
use gateway::{DisconnectReason, GatewayConfig, GatewayEvent};
use gt06::{Packet, ServerPacket};
use tokio::time::sleep;

#[tokio::test]
async fn vendor_login_heartbeat_and_iccid_get_exact_acks() {
    let mut gw = start(cfg()).await;
    let mut dev = RawDevice::connect(gw.addr).await;

    dev.send(&unhex(LOGIN_HEX)).await;
    assert_eq!(hex(&dev.expect_frame().await.1), LOGIN_ACK_HEX);
    dev.send(&unhex(HEARTBEAT_HEX)).await;
    assert_eq!(hex(&dev.expect_frame().await.1), HEARTBEAT_ACK_HEX);
    dev.send(&unhex(ICCID_HEX)).await;
    assert_eq!(hex(&dev.expect_frame().await.1), ICCID_ACK_HEX);
    dev.send(&alarm(7)).await;
    let (p, raw) = dev.expect_frame().await;
    assert!(
        matches!(p, ServerPacket::Ack { proto: 0x16, .. }),
        "alarm ACK, got {p:?}"
    );
    assert_eq!(raw, gt06::ack(0x16, 7));
    // A position needs no ACK.
    dev.send(&unhex(POSITION_HEX)).await;
    assert!(matches!(
        dev.read(Duration::from_millis(300)).await,
        Read::Timeout
    ));

    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Connected { .. })
    })
    .await;
    let GatewayEvent::Connected { imei, known, .. } = ev else {
        unreachable!()
    };
    assert_eq!(imei.as_str(), VENDOR_IMEI);
    assert!(known);
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Packet { proto: 0x12, .. })
    })
    .await;
    let GatewayEvent::Packet {
        imei, raw, serial, ..
    } = ev
    else {
        unreachable!()
    };
    assert_eq!(imei.map(|i| i.to_string()).as_deref(), Some(VENDOR_IMEI));
    assert_eq!(hex(&raw), POSITION_HEX);
    assert_eq!(serial, 0x0003);
    assert!(gw.handle.is_online(&gt06::Imei::new(VENDOR_IMEI).unwrap()));
    assert_eq!(gw.handle.metrics().frames_out, 4);
}

#[tokio::test]
async fn simulator_stays_connected_and_positions_arrive_in_la_paz() {
    let mut gw = start(cfg()).await;
    let fleet = simulator::spawn(sim(gw.addr, 861_000_000_000_001, 1)).unwrap();

    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Connected { .. })
    })
    .await;
    let GatewayEvent::Connected { imei, known, .. } = ev else {
        unreachable!()
    };
    assert_eq!(imei, common::imei(861_000_000_000_001));
    assert!(known);

    let mut positions = 0;
    let mut heartbeats = 0;
    let mut acks_out = 0;
    timeout_loop(&mut gw.events, Duration::from_secs(2), |e| match e {
        GatewayEvent::Packet {
            imei: Some(i),
            packet: Ok(Packet::LocationV3 { gps, .. }),
            ..
        } => {
            assert_eq!(*i, imei);
            assert!(gps.latitude < -16.0 && gps.latitude > -17.0, "{gps:?}");
            assert!(gps.longitude < -68.0 && gps.longitude > -69.0, "{gps:?}");
            positions += 1;
        }
        GatewayEvent::Packet {
            packet: Ok(Packet::Heartbeat { .. }),
            ..
        } => heartbeats += 1,
        GatewayEvent::RawOut { .. } => acks_out += 1,
        GatewayEvent::Disconnected { reason, .. } => panic!("device disconnected: {reason}"),
        _ => {}
    })
    .await;
    assert!(positions >= 5, "positions: {positions}");
    assert!(heartbeats >= 3, "heartbeats: {heartbeats}");
    assert!(acks_out > heartbeats, "login + heartbeat ACKs: {acks_out}");
    let m = gw.handle.metrics();
    assert_eq!(m.connections_accepted, 1, "no reconnects");
    assert_eq!(m.devices_online, 1);
    assert!(gw.handle.is_online(&imei));
    abort_all(fleet);
}

/// Collects events for `t`, calling `f` on each.
async fn timeout_loop(
    rx: &mut tokio::sync::mpsc::Receiver<GatewayEvent>,
    t: Duration,
    mut f: impl FnMut(&GatewayEvent),
) {
    let _ = tokio::time::timeout(t, async {
        while let Some(e) = rx.recv().await {
            f(&e);
        }
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stalled_consumer_does_not_delay_acks() {
    let gw = start(GatewayConfig {
        event_capacity: 1,
        ..cfg()
    })
    .await;
    // The event receiver (gw.events) is never read in this test.
    let mut sim_cfg = sim(gw.addr, 861_000_000_000_100, 1);
    sim_cfg.interval = Duration::from_millis(50);
    sim_cfg.heartbeat = Duration::from_millis(100);
    sim_cfg.ack_timeout = Duration::from_millis(500);
    let fleet = simulator::spawn(sim_cfg).unwrap();

    sleep(Duration::from_secs(3)).await;
    let m = gw.handle.metrics();
    println!(
        "stalled consumer: {} ACKs, last {:?}, max {:?}",
        m.ack_latency.count, m.ack_latency.last, m.ack_latency.max
    );
    assert!(m.ack_latency.count >= 20, "heartbeats ACKed: {m:?}");
    assert!(m.ack_latency.max < Duration::from_millis(100), "{m:?}");
    assert_eq!(m.connections_accepted, 1, "the device never reconnected");
    assert!(gw.handle.is_online(&imei(861_000_000_000_100)));
    abort_all(fleet);
    drop(gw.events);
}

#[tokio::test]
async fn full_backlog_pauses_reading_without_losing_events() {
    let mut gw = start(GatewayConfig {
        event_capacity: 1,
        max_pending_events: 4,
        ..cfg()
    })
    .await;
    let id = imei(861_000_000_000_200);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;
    let mut burst = Vec::new();
    for serial in 2..32 {
        burst.extend_from_slice(&heartbeat(serial));
    }
    // Sent in small writes so the backlog fills while frames are still unread.
    for chunk in burst.chunks(15) {
        dev.send(chunk).await;
        sleep(Duration::from_millis(2)).await;
    }
    sleep(Duration::from_millis(300)).await;

    // The consumer wakes up: every heartbeat arrives once, in order, and every one is ACKed.
    let mut serials = Vec::new();
    while serials.len() < 30 {
        if let GatewayEvent::Packet {
            proto: 0x13,
            serial,
            ..
        } = wait_event(&mut gw.events, STEP, |_| true).await
        {
            serials.push(serial);
        }
    }
    assert_eq!(serials, (2..32).collect::<Vec<u16>>());
    let mut acked = Vec::new();
    while acked.len() < 30 {
        match dev.expect_frame().await.0 {
            ServerPacket::Ack { proto: 0x13, .. } => acked.push(()),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(gw.handle.is_online(&id));
    assert_eq!(gw.handle.metrics().events_dropped, 0);
}

#[tokio::test]
async fn unknown_imei_is_acked_and_flagged() {
    let known = imei(862_000_000_000_001);
    let stranger = imei(862_000_000_000_002);
    let dir: HashSet<_> = [known.clone()].into();
    let mut gw = start_with(cfg(), dir).await;

    let mut a = RawDevice::connect(gw.addr).await;
    a.login(&stranger).await;
    a.send(&heartbeat(2)).await;
    assert!(matches!(
        a.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x13, .. }
    ));
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Connected { .. })
    })
    .await;
    assert!(
        matches!(&ev, GatewayEvent::Connected { imei, known: false, .. } if *imei == stranger),
        "{ev:?}"
    );

    let mut b = RawDevice::connect(gw.addr).await;
    b.login(&known).await;
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Connected { .. })
    })
    .await;
    assert!(
        matches!(&ev, GatewayEvent::Connected { imei, known: true, .. } if *imei == known),
        "{ev:?}"
    );
    assert_eq!(gw.handle.online_count(), 2);
}

#[tokio::test]
async fn packets_before_login_are_acked_and_reported_without_imei() {
    let mut gw = start(cfg()).await;
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.send(&heartbeat(1)).await;
    assert!(matches!(
        dev.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x13, .. }
    ));
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Packet { .. })
    })
    .await;
    assert!(
        matches!(
            ev,
            GatewayEvent::Packet {
                imei: None,
                proto: 0x13,
                ..
            }
        ),
        "{ev:?}"
    );
    assert_eq!(gw.handle.online_count(), 0);
}

#[tokio::test]
async fn reconnect_with_same_imei_replaces_the_old_session() {
    let mut gw = start(cfg()).await;
    let id = imei(863_000_000_000_001);
    let mut old = RawDevice::connect(gw.addr).await;
    old.login(&id).await;
    let GatewayEvent::Connected {
        session: old_session,
        ..
    } = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Connected { .. })
    })
    .await
    else {
        unreachable!()
    };

    let mut new = RawDevice::connect(gw.addr).await;
    new.login(&id).await;
    assert!(
        old.closed_within(STEP).await,
        "old connection must be closed"
    );
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Disconnected { .. })
    })
    .await;
    assert!(
        matches!(&ev, GatewayEvent::Disconnected { session, reason: DisconnectReason::Replaced, .. } if *session == old_session),
        "{ev:?}"
    );
    assert_eq!(gw.handle.online_count(), 1);
    assert!(gw.handle.is_online(&id));

    // Commands now go to the new connection.
    let handle = gw.handle.clone();
    let id2 = id.clone();
    let cmd = tokio::spawn(async move {
        handle
            .send_command_with_timeout(&id2, "WHERE#", Duration::from_secs(5))
            .await
    });
    let (p, _) = new.expect_frame().await;
    let ServerPacket::Command { server_flag, text } = p else {
        panic!("expected a command, got {p:?}")
    };
    assert_eq!(text, "WHERE#");
    new.send(&reply(server_flag, "WHERE=OK", 2)).await;
    let out = cmd.await.unwrap().unwrap();
    assert_eq!(
        out,
        gateway::CommandOutcome::Replied {
            server_flag,
            text: "WHERE=OK".into()
        }
    );
}

#[tokio::test]
async fn garbage_and_bad_crc_do_not_drop_the_connection() {
    let mut gw = start(cfg()).await;
    let id = imei(864_000_000_000_001);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;

    let mut bad_crc = heartbeat(2);
    let n = bad_crc.len();
    bad_crc[n - 3] ^= 0xFF;
    let mut chunk = vec![0x00, 0x11, 0x22, 0x78, 0x33];
    chunk.extend_from_slice(&bad_crc);
    chunk.extend_from_slice(&heartbeat(3));
    dev.send(&chunk).await;

    let (p, raw) = dev.expect_frame().await;
    assert!(matches!(p, ServerPacket::Ack { proto: 0x13, .. }), "{p:?}");
    assert_eq!(raw, gt06::ack(0x13, 3));

    let mut errors = 0;
    let ev = wait_event(&mut gw.events, STEP, |e| match e {
        GatewayEvent::FrameError { imei, .. } => {
            assert_eq!(imei.as_ref(), Some(&id));
            errors += 1;
            false
        }
        GatewayEvent::Packet { proto: 0x13, .. } => true,
        _ => false,
    })
    .await;
    assert!(
        matches!(ev, GatewayEvent::Packet { serial: 3, .. }),
        "{ev:?}"
    );
    assert!(errors >= 2, "garbage and bad CRC reported: {errors}");
    assert!(gw.handle.metrics().frame_errors >= 2);

    // Still connected and served.
    dev.send(&heartbeat(4)).await;
    assert!(matches!(
        dev.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x13, .. }
    ));
    assert!(gw.handle.is_online(&id));
}

#[tokio::test]
async fn idle_connection_is_closed() {
    let mut gw = start(GatewayConfig {
        idle_timeout: Duration::from_millis(300),
        ..cfg()
    })
    .await;
    let id = imei(865_000_000_000_001);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;
    assert!(dev.closed_within(Duration::from_secs(3)).await);
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Disconnected { .. })
    })
    .await;
    assert!(
        matches!(
            ev,
            GatewayEvent::Disconnected {
                reason: DisconnectReason::IdleTimeout,
                ..
            }
        ),
        "{ev:?}"
    );
    assert!(!gw.handle.is_online(&id));
}

#[tokio::test]
async fn per_ip_limit_rejects_the_extra_connection() {
    let gw = start(GatewayConfig {
        max_connections_per_ip: 2,
        ..cfg()
    })
    .await;
    let mut a = RawDevice::connect(gw.addr).await;
    a.login(&imei(866_000_000_000_001)).await;
    let mut b = RawDevice::connect(gw.addr).await;
    b.login(&imei(866_000_000_000_002)).await;

    let mut c = RawDevice::connect(gw.addr).await;
    c.send(&login(&imei(866_000_000_000_003), 1)).await;
    assert!(
        c.closed_within(STEP).await,
        "third connection from the same IP is refused"
    );
    assert_eq!(gw.handle.metrics().connections_rejected, 1);
    assert_eq!(gw.handle.online_count(), 2);

    // A slot frees up when a connection closes.
    drop(a);
    sleep(Duration::from_millis(200)).await;
    let mut d = RawDevice::connect(gw.addr).await;
    d.login(&imei(866_000_000_000_004)).await;
    b.send(&heartbeat(2)).await;
    assert!(matches!(
        b.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x13, .. }
    ));
}

#[tokio::test]
async fn disconnect_and_shutdown_close_sessions() {
    let mut gw = start(cfg()).await;
    let a_id = imei(867_000_000_000_001);
    let b_id = imei(867_000_000_000_002);
    let mut a = RawDevice::connect(gw.addr).await;
    a.login(&a_id).await;
    let mut b = RawDevice::connect(gw.addr).await;
    b.login(&b_id).await;

    assert!(gw.handle.disconnect(&a_id));
    assert!(a.closed_within(STEP).await);
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Disconnected { .. })
    })
    .await;
    assert!(
        matches!(&ev, GatewayEvent::Disconnected { imei, reason: DisconnectReason::Kicked, .. } if *imei == a_id),
        "{ev:?}"
    );
    assert!(!gw.handle.disconnect(&a_id), "already offline");

    gw.shutdown.cancel();
    assert!(b.closed_within(STEP).await);
    tokio::time::timeout(STEP, gw.task).await.unwrap().unwrap();
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Disconnected { .. })
    })
    .await;
    assert!(
        matches!(&ev, GatewayEvent::Disconnected { imei, reason: DisconnectReason::Shutdown, .. } if *imei == b_id),
        "{ev:?}"
    );
    // The stream ends once every session has finished.
    while let Ok(Some(_)) = tokio::time::timeout(STEP, gw.events.recv()).await {}
    assert!(gw.events.recv().await.is_none());
}

#[test]
fn config_reads_fleet_environment_variables() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    let d = GatewayConfig::from_lookup(env(&[])).unwrap();
    assert_eq!(d, GatewayConfig::default());
    assert_eq!(d.listen_addr, "0.0.0.0:5023");
    assert_eq!(d.command_timeout, Duration::from_secs(60));
    assert_eq!(d.idle_timeout, Duration::from_secs(600));
    assert_eq!(d.max_connections_per_ip, 20);
    assert_eq!(d.tee_addr, None);

    let c = GatewayConfig::from_lookup(env(&[
        ("FLEET_GT06_ADDR", "127.0.0.1:6000"),
        ("FLEET_TEE_ADDR", "traccar.example:5023"),
        ("FLEET_COMMAND_TIMEOUT_SECS", "90"),
    ]))
    .unwrap();
    assert_eq!(c.listen_addr, "127.0.0.1:6000");
    assert_eq!(c.tee_addr.as_deref(), Some("traccar.example:5023"));
    assert_eq!(c.command_timeout, Duration::from_secs(90));

    let e = GatewayConfig::from_lookup(env(&[("FLEET_COMMAND_TIMEOUT_SECS", "soon")]));
    assert!(
        e.unwrap_err()
            .to_string()
            .contains("FLEET_COMMAND_TIMEOUT_SECS")
    );
}
