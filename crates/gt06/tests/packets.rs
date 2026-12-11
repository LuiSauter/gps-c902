//! Packet encode/decode beyond the vendor examples: Bolivian coordinates, alarms,
//! long login, address query, info transfer, unknown and malformed packets.

use gt06::{
    AlarmCode, DateTime, DecodeError, Frame, GpsInfo, Imei, InfoTransfer, Lbs, Packet,
    ServerPacket, TerminalAlarm, TerminalInfo, UploadMode, address_reply_en, split_frame,
};

fn la_paz_gps() -> GpsInfo {
    GpsInfo {
        datetime: DateTime::new(2026, 12, 11, 15, 4, 5).unwrap(),
        gps_info_len: 12,
        satellites: 9,
        latitude: -16.5,
        longitude: -68.15,
        speed_kmh: 42,
        course: 271,
        fixed: true,
        differential: false,
    }
}

fn entel_lbs() -> Lbs {
    Lbs {
        mcc: 736,
        mnc: 1,
        lac: 0x1234,
        cell_id: 0x00AB_CDEF,
    }
}

fn roundtrip(p: &Packet, serial: u16) -> Packet {
    let raw = p.encode(serial).expect("encode");
    let (frame, used) = split_frame(&raw).unwrap().unwrap();
    assert_eq!(used, raw.len());
    assert_eq!(frame.serial, serial);
    Packet::decode(&frame).expect("decode")
}

#[test]
fn la_paz_south_west_coordinates_roundtrip_negative() {
    let p = Packet::LocationV3 {
        gps: la_paz_gps(),
        lbs: entel_lbs(),
        acc: true,
        upload_mode: UploadMode::HeadingChange,
        reupload: false,
        mileage: 12_345,
    };
    let raw = p.encode(7).unwrap();
    // course/status: fixed (bit12) + west (bit11), north bit10 clear, course 271.
    let frame = split_frame(&raw).unwrap().unwrap().0;
    let cs = u16::from_be_bytes([frame.content[16], frame.content[17]]);
    assert_eq!(cs & 0x1000, 0x1000);
    assert_eq!(cs & 0x0800, 0x0800);
    assert_eq!(cs & 0x0400, 0);
    assert_eq!(cs & 0x03FF, 271);
    let Packet::LocationV3 { gps, .. } = roundtrip(&p, 7) else {
        panic!()
    };
    assert!((gps.latitude + 16.5).abs() < 1e-6);
    assert!((gps.longitude + 68.15).abs() < 1e-6);
    assert!(gps.latitude < 0.0 && gps.longitude < 0.0);

    let p12 = Packet::Location {
        gps: la_paz_gps(),
        lbs: entel_lbs(),
    };
    let Packet::Location { gps, lbs } = roundtrip(&p12, 8) else {
        panic!()
    };
    assert!(gps.latitude < 0.0 && gps.longitude < 0.0);
    assert_eq!(lbs, entel_lbs());
}

#[test]
fn long_login_with_type_and_timezone() {
    let imei = Imei::new("860000000000042").unwrap();
    let p = Packet::Login {
        imei: imei.clone(),
        type_id: Some(0x2201),
        timezone_language: Some(0x0642),
    };
    let raw = p.encode(1).unwrap();
    assert_eq!(raw[2], 0x11, "LEN 0x11 for the long login");
    assert_eq!(roundtrip(&p, 1), p);
    assert_eq!(imei.to_bcd(), [0x08, 0x60, 0, 0, 0, 0, 0, 0x42]);
}

#[test]
fn imei_validation() {
    assert!(Imei::new("12345").is_err());
    assert!(Imei::new("86000000000004A").is_err());
    assert!(Imei::new("8600000000000420").is_err());
    assert_eq!(
        Imei::from_bcd(&[0x08, 0x60, 0, 0, 0, 0, 0, 0x42])
            .unwrap()
            .as_str(),
        "860000000000042"
    );
    // 16 significant digits do not fit a 15-digit IMEI.
    assert!(Imei::from_bcd(&[0x18, 0x60, 0, 0, 0, 0, 0, 0x42]).is_err());
    // Non-decimal nibble.
    assert!(Imei::from_bcd(&[0x0A, 0x60, 0, 0, 0, 0, 0, 0x42]).is_err());
}

#[test]
fn alarm_packet_roundtrip_with_sos() {
    let p = Packet::Alarm {
        gps: la_paz_gps(),
        lbs_length: 9,
        lbs: entel_lbs(),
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
    };
    let raw = p.encode(0x0102).unwrap();
    assert_eq!(raw[3], 0x16);
    assert_eq!(raw[2] as usize, 5 + 32, "alarm content is 32 bytes");
    assert_eq!(roundtrip(&p, 0x0102), p);
}

#[test]
fn alarm_codes_cover_the_documented_table() {
    let table = [
        (0x00, AlarmCode::Normal),
        (0x01, AlarmCode::Sos),
        (0x02, AlarmCode::PowerCut),
        (0x03, AlarmCode::Shock),
        (0x04, AlarmCode::FenceIn),
        (0x05, AlarmCode::FenceOut),
        (0x06, AlarmCode::Overspeed),
        (0x09, AlarmCode::OutOfFence),
        (0x0E, AlarmCode::ExternalLowVoltage),
        (0x13, AlarmCode::Removal),
        (0x14, AlarmCode::Door),
        (0x19, AlarmCode::BatteryLow),
        (0xF0, AlarmCode::HarshAcceleration),
        (0xF1, AlarmCode::HarshBraking),
        (0xFE, AlarmCode::AccOn),
        (0xFF, AlarmCode::AccOff),
        (0x42, AlarmCode::Other(0x42)),
    ];
    for (code, alarm) in table {
        assert_eq!(AlarmCode::from(code), alarm);
        assert_eq!(u8::from(alarm), code);
    }
}

#[test]
fn terminal_info_bits() {
    let t = TerminalInfo::from_byte(0b1001_0111);
    assert!(t.fuel_cut);
    assert!(!t.gps_tracking);
    assert_eq!(t.alarm, TerminalAlarm::PowerCut);
    assert!(t.charging && t.acc && t.armed);
    assert_eq!(t.to_byte(), 0b1001_0111);
    assert_eq!(
        TerminalInfo::from_byte(0b0010_0000).alarm,
        TerminalAlarm::Sos
    );
    assert_eq!(
        TerminalInfo::from_byte(0b0001_1000).alarm,
        TerminalAlarm::LowBattery
    );
    assert_eq!(
        TerminalInfo::from_byte(0b0000_1000).alarm,
        TerminalAlarm::Shock
    );
    assert_eq!(
        TerminalInfo::from_byte(0b0011_1000).alarm,
        TerminalAlarm::Other(7)
    );
}

#[test]
fn address_query_roundtrip_trims_phone() {
    let p = Packet::AddressQuery {
        gps: la_paz_gps(),
        phone: "+59171234567".into(),
        alarm: AlarmCode::Normal,
        language: 2,
    };
    let raw = p.encode(3).unwrap();
    assert_eq!(raw[2] as usize, 5 + 41);
    assert_eq!(roundtrip(&p, 3), p);
    // Space padding is trimmed too.
    let mut f = split_frame(&raw).unwrap().unwrap().0;
    for b in &mut f.content[18..39] {
        if *b == 0 {
            *b = b' ';
        }
    }
    let Packet::AddressQuery { phone, .. } = Packet::decode(&f).unwrap() else {
        panic!()
    };
    assert_eq!(phone, "+59171234567");
}

#[test]
fn address_reply_en_layout() {
    let raw = address_reply_en(0x0102_0304, "Av. Arce 2631, La Paz", "+59171234567", 9).unwrap();
    let (f, _) = split_frame(&raw).unwrap().unwrap();
    assert_eq!(f.proto, 0x97);
    let text_len = "ADDRESS&&".len() + "Av. Arce 2631, La Paz".len() + "&&".len() + 21 + "##".len();
    assert_eq!(f.content[0] as usize, 4 + text_len);
    assert_eq!(&f.content[1..5], &[1, 2, 3, 4]);
    assert_eq!(
        ServerPacket::decode(&f).unwrap(),
        ServerPacket::AddressReply {
            server_flag: 0x0102_0304,
            address: "Av. Arce 2631, La Paz".into(),
            phone: "+59171234567".into(),
        }
    );
    assert!(address_reply_en(1, "x", "0123456789012345678901", 1).is_err());
}

#[test]
fn info_transfer_roundtrip_and_other_subtype() {
    for p in [
        Packet::InfoTransfer(InfoTransfer::ExternalVoltage { volts: 13.87 }),
        Packet::InfoTransfer(InfoTransfer::Iccid {
            imei: "860000000000042".into(),
            imsi: "736010123456789".into(),
            iccid: "8959101234567890123F".into(),
        }),
        Packet::InfoTransfer(InfoTransfer::Other {
            subtype: 0x04,
            data: vec![1, 2, 3],
        }),
    ] {
        let raw = p.encode(4).unwrap();
        assert_eq!(&raw[..2], &[0x79, 0x79], "0x94 uses extended frames");
        assert_eq!(roundtrip(&p, 4), p);
    }
}

#[test]
fn unknown_protocol_is_kept_verbatim() {
    let f = Frame::new(0x8A, vec![1, 2, 3], 1);
    assert_eq!(
        Packet::decode(&f).unwrap(),
        Packet::Unknown {
            proto: 0x8A,
            content: vec![1, 2, 3]
        }
    );
}

#[test]
fn malformed_known_packets_are_errors_not_panics() {
    for proto in [0x01u8, 0x12, 0x13, 0x15, 0x16, 0x1A, 0x22, 0x94] {
        for len in 0..12 {
            let f = Frame::new(proto, vec![0x55; len], 1);
            if let Ok(p) = Packet::decode(&f) {
                // Only well-formed lengths may decode.
                assert!(
                    matches!(
                        (proto, &p),
                        (0x13, Packet::Heartbeat { .. })
                            | (0x01, Packet::Login { .. })
                            | (0x94, Packet::InfoTransfer(_))
                            | (0x15, Packet::CommandReply { .. })
                    ),
                    "{proto:#x} len {len} → {p:?}"
                );
            }
        }
    }
    let short = Frame::new(0x12, vec![0; 10], 1);
    assert!(matches!(
        Packet::decode(&short),
        Err(DecodeError::Length { proto: 0x12, .. })
    ));
    // 0x15 whose cmdLen disagrees with the content.
    let bad_reply = Frame::new(0x15, vec![0x30, 0, 0, 0, 1, b'O', b'K', 0, 2], 1);
    assert!(Packet::decode(&bad_reply).is_err());
}

#[test]
fn datetime_unix_conversion() {
    let dt = DateTime::new(2011, 8, 29, 17, 46, 16).unwrap();
    assert_eq!(dt.to_unix(), 1_314_639_976);
    assert_eq!(DateTime::from_unix(1_314_639_976).unwrap(), dt);
    assert!(DateTime::new(2023, 2, 30, 0, 0, 0).is_err());
    assert!(DateTime::new(2023, 1, 1, 24, 0, 0).is_err());
}

#[test]
fn server_command_accepts_an_optional_language_word() {
    // Some servers (e.g. Traccar for some models) append a 2-byte language after the text.
    let mut content = vec![4 + 7, 0, 0, 0, 9];
    content.extend_from_slice(b"STATUS#");
    content.extend_from_slice(&[0x00, 0x02]);
    let f = Frame::new(0x80, content, 1);
    assert_eq!(
        ServerPacket::decode(&f).unwrap(),
        ServerPacket::Command {
            server_flag: 9,
            text: "STATUS#".into()
        }
    );
    // Any other mismatch between cmdLen and the content is an error.
    let f = Frame::new(0x80, vec![4 + 7, 0, 0, 0, 9, b'S'], 1);
    assert!(ServerPacket::decode(&f).is_err());
}
