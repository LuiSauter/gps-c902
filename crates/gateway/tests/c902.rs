//! Frames of the real C902 (odd/tasks/gt06-replies.md L2/L3): `0x21` command replies are
//! matched by server flag like `0x15`; `0x26` alarms get the ACK `0x16` gets.

mod common;

use std::time::Duration;

use common::*;
use gateway::{CommandOutcome, GatewayConfig, GatewayEvent};
use gt06::{Frame, Packet, ServerPacket};

const C902_IMEI: u64 = 869_890_085_227_852;
/// Production `0x26` shock alarm, serial `09af`.
const ALARM_26_HEX: &str =
    "787825261A0C1A0F1E0DCF01E817C206C76EAF3158FD080000000000000000CD0604030209AFB0DC0D0A";

/// A `0x21` reply in the shape the C902 sends: `79 79` frame, server flag, encoding `01`,
/// ASCII text, no language word.
fn reply_0x21(server_flag: u32, text: &str, serial: u16) -> Vec<u8> {
    let mut content = server_flag.to_be_bytes().to_vec();
    content.push(0x01);
    content.extend_from_slice(text.as_bytes());
    Frame {
        extended: true,
        proto: 0x21,
        content,
        serial,
    }
    .encode()
    .unwrap()
}

/// L3.1/L3.3: a queued command answered with `0x21` carrying its flag is replied.
#[tokio::test]
async fn a_0x21_reply_with_the_server_flag_completes_the_command() {
    let mut gw = start(GatewayConfig {
        command_timeout: Duration::from_secs(3),
        ..cfg()
    })
    .await;
    let id = imei(C902_IMEI);
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&id).await;

    let handle = gw.handle.clone();
    let id2 = id.clone();
    let cmd =
        tokio::spawn(async move { handle.send_command(&id2, "CENTER,A,+59170829053#").await });
    let (p, _) = dev.expect_frame().await;
    let ServerPacket::Command { server_flag, text } = p else {
        panic!("expected a command, got {p:?}")
    };
    assert_eq!(text, "CENTER,A,+59170829053#");
    dev.send(&reply_0x21(server_flag, "CENTER,A:+59170829053", 0x09f6))
        .await;

    let out = cmd.await.unwrap().unwrap();
    assert_eq!(
        out,
        CommandOutcome::Replied {
            server_flag,
            text: "CENTER,A:+59170829053".into()
        }
    );
    let m = gw.handle.metrics();
    assert_eq!(
        (m.commands_sent, m.commands_replied, m.commands_timed_out),
        (1, 1, 0)
    );
    // The reply needs no ACK (like 0x15) and is still a decoded packet event.
    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Packet { proto: 0x21, .. })
    })
    .await;
    let GatewayEvent::Packet { packet, serial, .. } = ev else {
        unreachable!()
    };
    assert_eq!(serial, 0x09f6);
    let packet = packet.expect("0x21 decodes");
    assert_eq!(packet.proto(), 0x21);
    assert!(!matches!(packet, Packet::Unknown { .. }), "{packet:?}");
}

/// L3.2: the production `0x26` frame gets the ACK `0x16` gets (protocol and serial echoed).
#[tokio::test]
async fn the_production_0x26_alarm_gets_the_0x16_style_ack() {
    let mut gw = start(cfg()).await;
    let mut dev = RawDevice::connect(gw.addr).await;
    dev.login(&imei(C902_IMEI)).await;

    dev.send(&unhex(ALARM_26_HEX)).await;
    let (p, raw) = dev.expect_frame().await;
    assert!(
        matches!(p, ServerPacket::Ack { proto: 0x26, .. }),
        "alarm ACK, got {p:?}"
    );
    assert_eq!(raw, gt06::ack(0x26, 0x09af));
    // Same shape as the 0x16 ACK, only the protocol differs.
    let ack_16 = gt06::ack(0x16, 0x09af);
    assert_eq!((raw.len(), &raw[..3]), (ack_16.len(), &ack_16[..3]));

    let ev = wait_event(&mut gw.events, STEP, |e| {
        matches!(e, GatewayEvent::Packet { proto: 0x26, .. })
    })
    .await;
    let GatewayEvent::Packet { packet, raw, .. } = ev else {
        unreachable!()
    };
    assert_eq!(hex(&raw), ALARM_26_HEX);
    let packet = packet.expect("0x26 decodes");
    assert_eq!(packet.proto(), 0x26);
    assert!(!matches!(packet, Packet::Unknown { .. }), "{packet:?}");
}
