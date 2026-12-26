//! Frames captured from a real C902 (IMEI 869890085227852, production `raw_packets`,
//! 2026-12-26 UTC; odd/tasks/gt06-replies.md L2): `0x21` command replies and `0x26`
//! alarms, decoded as L3 prescribes.

use gt06::{
    AlarmCode, DateTime, DecodeError, Frame, GpsInfo, Lbs, Packet, TerminalAlarm, TerminalInfo,
    split_frame,
};

/// Reply to `CENTER,A,+59170829053#` (flag `5c1490fe`).
const REPLY_CENTER: &str =
    "7979001f215c1490fe0143454e5445522c413a2b353931373038323930353309f6157e0d0a";
/// Reply to `CENTER,A,+59170829053,,#` (flag `5c1490ff`).
const REPLY_CENTER_COMMAS: &str =
    "79790021215c1490ff0143454e5445522c413a2b35393137303832393035332c2c0a1e238e0d0a";
/// Reply to `TIMER,5,300#` (flag `5c149100`).
const REPLY_TIMER: &str =
    "79790026215c1491000154494d455220414343204f4e3a35732c414343204f46463a333030730a2a47d70d0a";
/// Shock alarm sent about every 3 min while driving.
const ALARM_26: &str =
    "787825261a0c1a0f1e0dcf01e817c206c76eaf3158fd080000000000000000cd0604030209afb0dc0d0a";

fn bytes(hex_str: &str) -> Vec<u8> {
    hex::decode(hex_str).expect("valid hex fixture")
}

/// Splits a fixture that must be exactly one valid frame (CRC checked).
fn frame(hex_str: &str) -> Frame {
    let raw = bytes(hex_str);
    let (frame, used) = split_frame(&raw)
        .expect("fixture must validate")
        .expect("fixture must be complete");
    assert_eq!(used, raw.len(), "fixture must be consumed exactly");
    frame
}

/// L3.1: `0x21` = server flag u32 + encoding u8 + text (rest), no language word.
#[test]
fn production_0x21_replies_decode_flag_encoding_and_text() {
    for (fixture, server_flag, text, serial) in [
        (REPLY_CENTER, 0x5c14_90fe, "CENTER,A:+59170829053", 0x09f6),
        (
            REPLY_CENTER_COMMAS,
            0x5c14_90ff,
            "CENTER,A:+59170829053,,",
            0x0a1e,
        ),
        (
            REPLY_TIMER,
            0x5c14_9100,
            "TIMER ACC ON:5s,ACC OFF:300s",
            0x0a2a,
        ),
    ] {
        let f = frame(fixture);
        assert!(f.extended, "the C902 sends 0x21 in 79 79 frames");
        assert_eq!((f.proto, f.serial), (0x21, serial));
        let p = Packet::decode(&f).expect("0x21 decodes");
        assert_eq!(
            p,
            Packet::CommandReplyEncoded {
                server_flag,
                encoding: 0x01,
                text: text.into(),
            }
        );
        assert_eq!(p.proto(), gt06::proto::COMMAND_REPLY_ENCODED);
        assert_eq!(p.proto(), 0x21);
        // Encoding the decoded reply gives the device's bytes back.
        assert_eq!(p.encode(serial).unwrap(), bytes(fixture), "{text}");
    }
}

/// L3.1: the same packet in a short `78 78` frame decodes the same way.
#[test]
fn short_frame_0x21_decodes_too() {
    let mut content = 0x5c14_9100u32.to_be_bytes().to_vec();
    content.push(0x01);
    content.extend_from_slice(b"OK");
    let raw = Frame::new(0x21, content, 3).encode().unwrap();
    assert_eq!(&raw[..2], &[0x78, 0x78]);
    let (f, _) = split_frame(&raw).unwrap().unwrap();
    assert_eq!(
        Packet::decode(&f).unwrap(),
        Packet::CommandReplyEncoded {
            server_flag: 0x5c14_9100,
            encoding: 0x01,
            text: "OK".into(),
        }
    );
}

/// L3.1: encoding `02` is UTF-16BE.
#[test]
fn utf16_be_reply_decodes_and_roundtrips() {
    let mut content = 7u32.to_be_bytes().to_vec();
    content.push(0x02);
    for unit in "Éxito 定位".encode_utf16() {
        content.extend_from_slice(&unit.to_be_bytes());
    }
    let f = Frame::new(0x21, content, 9);
    let p = Packet::decode(&f).unwrap();
    assert_eq!(
        p,
        Packet::CommandReplyEncoded {
            server_flag: 7,
            encoding: 0x02,
            text: "Éxito 定位".into(),
        }
    );
    let raw = p.encode(9).unwrap();
    let (back, _) = split_frame(&raw).unwrap().unwrap();
    assert_eq!(back.content, f.content);
}

/// L3.1: unknown encodings keep the raw text bytes lossy-decoded, never panic.
#[test]
fn unknown_encoding_and_odd_utf16_are_lossy_not_errors() {
    let mut content = 1u32.to_be_bytes().to_vec();
    content.push(0x07);
    content.extend_from_slice(b"OK\xff");
    assert_eq!(
        Packet::decode(&Frame::new(0x21, content, 1)).unwrap(),
        Packet::CommandReplyEncoded {
            server_flag: 1,
            encoding: 0x07,
            text: "OK\u{FFFD}".into(),
        }
    );
    // An odd byte count in UTF-16BE: the last byte becomes U+FFFD.
    let mut content = 1u32.to_be_bytes().to_vec();
    content.extend_from_slice(&[0x02, 0x00, b'O', 0x00, b'K', 0x00]);
    assert_eq!(
        Packet::decode(&Frame::new(0x21, content, 1)).unwrap(),
        Packet::CommandReplyEncoded {
            server_flag: 1,
            encoding: 0x02,
            text: "OK\u{FFFD}".into(),
        }
    );
    // Invalid ASCII bytes are lossy too.
    let mut content = 1u32.to_be_bytes().to_vec();
    content.extend_from_slice(&[0x01, 0xC3, 0x28]);
    assert!(matches!(
        Packet::decode(&Frame::new(0x21, content, 1)),
        Ok(Packet::CommandReplyEncoded { .. })
    ));
    // Empty text is a valid reply.
    let mut content = 1u32.to_be_bytes().to_vec();
    content.push(0x01);
    assert_eq!(
        Packet::decode(&Frame::new(0x21, content, 1)).unwrap(),
        Packet::CommandReplyEncoded {
            server_flag: 1,
            encoding: 0x01,
            text: String::new(),
        }
    );
}

/// Malformed `0x21` / `0x26` contents are errors, never panics.
#[test]
fn malformed_0x21_and_0x26_are_errors_not_panics() {
    for len in 0..5 {
        let f = Frame::new(0x21, vec![0xFF; len], 1);
        assert!(
            matches!(
                Packet::decode(&f),
                Err(DecodeError::Length {
                    proto: 0x21,
                    expected: 5,
                    ..
                })
            ),
            "0x21 len {len}"
        );
    }
    for len in (0..64).filter(|l| *l != 32) {
        let f = Frame::new(0x26, vec![0xFF; len], 1);
        assert!(
            matches!(
                Packet::decode(&f),
                Err(DecodeError::Length {
                    proto: 0x26,
                    expected: 32,
                    ..
                })
            ),
            "0x26 len {len}"
        );
    }
    // Any byte pattern of a valid length decodes without panicking.
    for b in [0x00u8, 0x7F, 0xFF] {
        let _ = Packet::decode(&Frame::new(0x26, vec![b; 32], 1));
        for enc in [0x00u8, 0x01, 0x02, 0x03, 0xFF] {
            let mut content = vec![b; 4];
            content.push(enc);
            content.extend_from_slice(&[b; 7]);
            let _ = Packet::decode(&Frame::new(0x21, content, 1));
        }
    }
}

/// L3.2: `0x26` decodes exactly like the `0x16` alarm.
#[test]
fn production_0x26_alarm_decodes_every_field() {
    let f = frame(ALARM_26);
    assert!(!f.extended);
    assert_eq!((f.proto, f.serial), (0x26, 0x09af));
    let p = Packet::decode(&f).expect("0x26 decodes");
    assert_eq!(
        p,
        Packet::AlarmAlt {
            gps: GpsInfo {
                datetime: DateTime::new(2026, 12, 26, 15, 30, 13).unwrap(),
                gps_info_len: 12,
                satellites: 15,
                latitude: -(31_987_650.0 / 1_800_000.0),
                longitude: -(113_733_295.0 / 1_800_000.0),
                speed_kmh: 49,
                course: 0x0FD,
                fixed: true,
                differential: false,
            },
            lbs_length: 8,
            lbs: Lbs {
                mcc: 0,
                mnc: 0,
                lac: 0,
                cell_id: 0,
            },
            terminal: TerminalInfo {
                fuel_cut: true,
                gps_tracking: true,
                alarm: TerminalAlarm::Shock,
                charging: true,
                acc: false,
                armed: true,
            },
            voltage_level: 6,
            gsm_level: 4,
            alarm: AlarmCode::Shock,
            language: 2,
        }
    );
    assert_eq!(p.proto(), gt06::proto::ALARM_ALT);
    assert_eq!(p.proto(), 0x26);
    // Same content layout as 0x16: the content re-decodes as a 0x16 alarm with equal fields.
    let as_16 = Packet::decode(&Frame::new(0x16, f.content.clone(), f.serial)).unwrap();
    let Packet::Alarm {
        gps,
        lbs_length,
        lbs,
        terminal,
        voltage_level,
        gsm_level,
        alarm,
        language,
    } = as_16
    else {
        panic!("0x16 alarm expected, got {as_16:?}")
    };
    assert_eq!(
        p,
        Packet::AlarmAlt {
            gps,
            lbs_length,
            lbs,
            terminal,
            voltage_level,
            gsm_level,
            alarm,
            language,
        }
    );
}

/// `0x26` packets encode in short frames with protocol `0x26`.
#[test]
fn alarm_alt_encodes_as_0x26() {
    let Packet::AlarmAlt {
        gps,
        lbs_length,
        lbs,
        terminal,
        voltage_level,
        gsm_level,
        alarm,
        language,
    } = Packet::decode(&frame(ALARM_26)).unwrap()
    else {
        panic!("0x26 alarm")
    };
    let p = Packet::AlarmAlt {
        gps,
        lbs_length,
        lbs,
        terminal,
        voltage_level,
        gsm_level,
        alarm,
        language,
    };
    let raw = p.encode(0x09af).unwrap();
    assert_eq!(&raw[..4], &[0x78, 0x78, 0x25, 0x26]);
    let (back, _) = split_frame(&raw).unwrap().unwrap();
    assert_eq!(Packet::decode(&back).unwrap(), p);
}
