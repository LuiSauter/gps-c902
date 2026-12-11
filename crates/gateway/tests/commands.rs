//! Command delivery: `0x80` with a server flag, matching `0x15` reply, timeout.

mod common;

use std::time::Duration;

use common::*;
use gateway::{CommandOutcome, GatewayConfig, GatewayEvent, SendError};
use gt06::{Packet, ServerPacket};

#[tokio::test]
async fn dyd_round_trip_with_the_simulator() {
    let mut gw = start(cfg()).await;
    let id = imei(870_000_000_000_001);
    let fleet = simulator::spawn(sim(gw.addr, 870_000_000_000_001, 1)).unwrap();
    wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Connected { .. })
    })
    .await;
    // Keep the consumer draining in the background; collect command replies.
    let (tx, mut replies) = tokio::sync::mpsc::unbounded_channel();
    let mut events = gw.events;
    let drain = tokio::spawn(async move {
        while let Some(e) = events.recv().await {
            if let GatewayEvent::Packet {
                packet:
                    Ok(Packet::CommandReply {
                        server_flag, text, ..
                    }),
                ..
            } = e
            {
                let _ = tx.send((server_flag, text));
            }
        }
    });

    let first = gw.handle.send_command(&id, "DYD,000000#").await.unwrap();
    let CommandOutcome::Replied { server_flag, text } = first else {
        panic!("expected a reply, got {first:?}")
    };
    assert_eq!(text, "DYD=Success!");
    // The matched reply is still emitted as a packet event (raw storage).
    let (flag, t) = tokio::time::timeout(STEP, replies.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((flag, t.as_str()), (server_flag, "DYD=Success!"));

    let second = gw.handle.send_command(&id, "DYD,000000#").await.unwrap();
    let CommandOutcome::Replied {
        server_flag: flag2,
        text,
    } = second
    else {
        panic!("expected a reply, got {second:?}")
    };
    assert_ne!(flag2, server_flag, "every command gets a fresh flag");
    assert!(
        text.starts_with("Already in the state of fuel supply cut off"),
        "{text}"
    );

    let offline = imei(870_000_000_000_999);
    assert_eq!(
        gw.handle.send_command(&offline, "DYD,000000#").await,
        Err(SendError::NotConnected)
    );
    let m = gw.handle.metrics();
    assert_eq!((m.commands_sent, m.commands_replied), (2, 2));
    abort_all(fleet);
    drain.abort();
}

#[tokio::test]
async fn silent_device_times_out_and_late_reply_is_still_reported() {
    let mut gw = start(GatewayConfig {
        command_timeout: Duration::from_millis(300),
        ..cfg()
    })
    .await;
    let id = imei(871_000_000_000_001);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;

    let handle = gw.handle.clone();
    let id2 = id.clone();
    let cmd = tokio::spawn(async move { handle.send_command(&id2, "DYD,000000#").await });
    let (p, raw) = dev.expect_frame().await;
    let ServerPacket::Command { server_flag, text } = p else {
        panic!("expected a command, got {p:?}")
    };
    assert_eq!(text, "DYD,000000#");
    assert_eq!(raw[3], 0x80);
    let out = cmd.await.unwrap().unwrap();
    assert_eq!(out, CommandOutcome::TimedOut { server_flag });
    assert_eq!(gw.handle.metrics().commands_timed_out, 1);

    // The command itself was reported as outbound raw traffic.
    let ev = wait_event(
        &mut gw.events,
        STEP,
        |e| matches!(e, GatewayEvent::RawOut { raw: r, .. } if r.get(3) == Some(&0x80)),
    )
    .await;
    assert!(matches!(ev, GatewayEvent::RawOut { imei: Some(ref i), .. } if *i == id));

    // A reply after the timeout matches no waiter but is still a packet event.
    dev.send(&reply(server_flag, "DYD=Success!", 2)).await;
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Packet { proto: 0x15, .. })
    })
    .await;
    assert!(
        matches!(ev, GatewayEvent::Packet { packet: Ok(Packet::CommandReply { server_flag: f, .. }), .. } if f == server_flag),
        "{ev:?}"
    );
}

#[tokio::test]
async fn too_long_command_is_rejected_before_sending() {
    let gw = start(cfg()).await;
    let id = imei(872_000_000_000_001);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;
    let text = "X".repeat(gt06::MAX_COMMAND_TEXT + 1);
    assert!(matches!(
        gw.handle.send_command(&id, &text).await,
        Err(SendError::Encode(_))
    ));
    assert!(matches!(
        dev.read(Duration::from_millis(200)).await,
        Read::Timeout
    ));
}
