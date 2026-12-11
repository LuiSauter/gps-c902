//! Vendor protocol examples (docs/c902-device.md §5 and the PDF appendix, pages 25-27)
//! as byte-exact fixtures: framing, CRC, typed decoding and encoder output.

use gt06::{
    AlarmCode, DateTime, Frame, FrameDecoder, FrameError, InfoTransfer, Packet, ServerPacket,
    TerminalAlarm, UploadMode, ack, ack_extended, command, crc16, split_frame,
};

fn bytes(hex_str: &str) -> Vec<u8> {
    let clean: String = hex_str.chars().filter(|c| !c.is_whitespace()).collect();
    hex::decode(clean).expect("valid hex fixture")
}

/// Splits a fixture that must be exactly one valid frame.
fn frame(hex_str: &str) -> Frame {
    let raw = bytes(hex_str);
    let (frame, used) = split_frame(&raw)
        .expect("fixture must validate")
        .expect("fixture must be complete");
    assert_eq!(used, raw.len(), "fixture must be consumed exactly");
    frame
}

fn reply_text(hex_str: &str) -> (u32, String, u16, u16) {
    let f = frame(hex_str);
    match Packet::decode(&f).expect("reply decodes") {
        Packet::CommandReply {
            server_flag,
            text,
            language,
        } => (server_flag, text, language, f.serial),
        other => panic!("expected CommandReply, got {other:?}"),
    }
}

fn server_command(hex_str: &str) -> (u32, String, u16) {
    let f = frame(hex_str);
    match ServerPacket::decode(&f).expect("command decodes") {
        ServerPacket::Command { server_flag, text } => (server_flag, text, f.serial),
        other => panic!("expected Command, got {other:?}"),
    }
}

// ---------------------------------------------------------------- fixtures

const LOGIN: &str = "78 78 0D 01 03 53 41 35 32 15 03 62 00 02 2D 06 0D 0A";
const LOGIN_ACK: &str = "78 78 05 01 00 02 EB 47 0D 0A";
const LOCATION_12: &str = "78 78 1F 12 0B 08 1D 11 2E 10 CF 02 7A C7 EB 0C 46 58 49 00 14 8F 01 CC 00 28 7D 00 1F B8 00 03 80 81 0D 0A";
const HEARTBEAT: &str = "78 78 0A 13 44 01 04 00 01 00 05 08 45 0D 0A";
const HEARTBEAT_ACK: &str = "78 78 05 13 00 05 AF D5 0D 0A";
const CMD_DYD_A958: &str =
    "78 78 15 80 0F 00 01 A9 58 44 59 44 2C 30 30 30 30 30 30 23 00 A0 DC F1 0D 0A";
const REPLY_DYD_OK: &str =
    "78 78 18 15 10 00 01 A9 58 44 59 44 3D 53 75 63 63 65 73 73 21 00 02 00 18 91 77 0D 0A";
const CMD_DYD_A961: &str =
    "78 78 15 80 0F 00 01 A9 61 44 59 44 2C 30 30 30 30 30 30 23 00 A0 3E 10 0D 0A";
/// The PDF shows this frame ending in `F3 0D 0D 0A`. It is not a typo: the CRC is `F3 0D`.
const REPLY_DYD_ALREADY: &str = "78 78 53 15 4B 00 01 A9 61 41 6C 72 65 61 64 79 20 69 6E 20 74 68 65 20 \
     73 74 61 74 65 20 6F 66 20 66 75 65 6C 20 73 75 70 70 6C 79 20 63 75 74 20 6F 66 66 \
     2C 74 68 65 20 63 6F 6D 6D 61 \
     6E 64 20 69 73 20 6E 6F 74 20 72 75 6E 6E 69 6E 67 21 00 02 00 1C F3 0D 0D 0A";
const CMD_HFYD_A963: &str =
    "78 78 16 80 10 00 01 A9 63 48 46 59 44 2C 30 30 30 30 30 30 23 00 A0 7B DC 0D 0A";
const REPLY_HFYD_OK: &str =
    "78 78 19 15 11 00 01 A9 63 48 46 59 44 3D 53 75 63 63 65 73 73 21 00 02 00 1E F8 93 0D 0A";
const CMD_HFYD_A964: &str =
    "78 78 16 80 10 00 01 A9 64 48 46 59 44 2C 30 30 30 30 30 30 23 00 A0 8B 1B 0D 0A";
const REPLY_HFYD_ALREADY: &str = "78 78 55 15 4D 00 01 A9 64 41 6C 72 65 61 64 79 20 69 6E 20 74 68 65 20 \
     73 74 61 74 65 20 6F 66 20 66 75 65 6C 20 73 75 70 70 6C 79 20 74 6F 20 72 65 73 75 \
     6D 65 2C 74 68 65 20 63 6F 6D \
     6D 61 6E 64 20 69 73 20 6E 6F 74 20 72 75 6E 6E 69 6E 67 21 00 02 00 1F DB BF 0D 0A";
const CMD_DWXX: &str =
    "78 78 16 80 10 00 01 A9 67 44 57 58 58 2C 30 30 30 30 30 30 23 00 A0 06 2D 0D 0A";
const REPLY_DWXX: &str = "78 78 64 15 5C 00 01 A9 67 44 57 58 58 3D 4C 61 74 3A 4E 32 33 2E 31 \
     31 31 36 38 32 2C 4C 6F 6E 3A 45 31 31 34 2E 34 30 39 32 31 37 2C 43 6F 75 72 73 65 \
     3A 30 2E 30 30 2C 53 70 65 65 64 3A 30 2E 33 35 31 38 2C 44 61 74 65 54 69 6D 65 3A \
     31 31 2D 31 31 2D 31 35 20 20 31 31 3A 35 33 \
     3A 34 33 00 02 00 23 07 AE 0D 0A";
const CMD_SET_SEL: &str =
    "78 78 18 80 12 00 00 00 01 53 5A 43 53 23 47 54 30 36 53 45 4C 3D 31 00 1F 0D E6 0D 0A";
const REPLY_SET_SEL: &str = "78 78 21 15 19 00 00 00 01 53 45 54 4F 4B 3A 20 47 54 30 36 53 45 4C 3D 31 \
     2C 53 5A 43 53 00 01 00 44 FD D8 0D 0A";
const LOCATION_V3: &str = "78 78 26 22 17 08 1D 03 24 18 C6 02 6C C7 F8 0C 36 7D 70 00 14 90 01 CC \
     00 25 EF 00 E8 8D 00 00 01 00 00 00 00 00 B9 63 A2 0D 0A";
const CMD_QUERY_SEL: &str =
    "78 78 16 80 10 00 00 00 01 43 58 43 53 23 47 54 30 36 53 45 4C 00 20 62 31 0D 0A";
const REPLY_QUERY_SEL: &str = "78 78 22 15 1A 00 00 00 01 52 45 41 44 4F 4B 3A 20 47 54 30 36 53 45 4C 3D \
     31 2C 43 58 43 53 00 01 00 1F 02 85 0D 0A";
const CMD_SET_ICCID: &str = "78 78 1A 80 14 00 00 00 01 53 5A 43 53 23 47 54 30 36 49 43 43 49 44 3D 31 00 \
     23 73 B7 0D 0A";
const REPLY_SET_ICCID: &str = "78 78 23 15 1B 00 00 00 01 53 45 54 4F 4B 3A 20 47 54 30 36 49 43 43 49 44 \
     3D 31 2C 53 5A 43 53 00 01 00 09 50 EA 0D 0A";
const ICCID_REPORT: &str = "79 79 00 20 94 0A 01 23 45 67 89 06 66 68 04 60 08 54 52 70 84 10 89 86 04 \
     D4 22 22 80 22 84 10 00 0C 90 73 0D 0A";
const ICCID_ACK: &str = "79 79 00 06 94 0A 00 0C E9 22 0D 0A";
const CMD_QUERY_ICCID: &str = "78 78 18 80 12 00 00 00 01 43 58 43 53 23 47 54 30 36 49 43 43 49 44 00 21 5B \
     93 0D 0A";
const REPLY_QUERY_ICCID: &str = "78 78 24 15 1C 00 00 00 01 52 45 41 44 4F 4B 3A 20 47 54 30 36 49 43 43 49 \
     44 3D 30 2C 43 58 43 53 00 01 00 2C 03 08 0D 0A";
const CMD_SET_IEXVOL: &str = "78 78 1B 80 15 00 00 00 01 53 5A 43 53 23 47 54 30 36 49 45 58 56 4F 4C 3D 32 \
     00 25 BB 59 0D 0A";
const REPLY_SET_IEXVOL: &str = "78 78 24 15 1C 00 00 00 01 53 45 54 4F 4B 3A 20 47 54 30 36 49 45 58 56 4F \
     4C 3D 32 2C 53 5A 43 53 00 01 00 1C 33 6E 0D 0A";
const EXT_VOLTAGE: &str = "79 79 00 08 94 00 04 C4 00 20 30 34 0D 0A";
const CMD_QUERY_IEXVOL: &str = "78 78 19 80 13 00 00 00 01 43 58 43 53 23 47 54 30 36 49 45 58 56 4F 4C 00 24 \
     73 C1 0D 0A";
const REPLY_QUERY_IEXVOL: &str = "78 78 25 15 1D 00 00 00 01 52 45 41 44 4F 4B 3A 20 47 54 30 36 49 45 58 56 \
     4F 4C 3D 30 2C 43 58 43 53 00 01 00 1A 4D 7E 0D 0A";
const CMD_SET_METER: &str = "78 78 1A 80 14 00 00 00 01 53 5A 43 53 23 47 54 30 36 4D 45 54 45 52 3D 31 00 \
     10 9E 06 0D 0A";
const REPLY_SET_METER: &str = "78 78 23 15 1B 00 00 00 01 53 45 54 4F 4B 3A 20 47 54 30 36 4D 45 54 45 52 \
     3D 31 2C 53 5A 43 53 00 01 00 34 A5 9A 0D 0A";
const CMD_QUERY_METER: &str = "78 78 18 80 12 00 00 00 01 43 58 43 53 23 47 54 30 36 4D 45 54 45 52 00 0F A4 \
     87 0D 0A";
const REPLY_QUERY_METER: &str = "78 78 24 15 1C 00 00 00 01 52 45 41 44 4F 4B 3A 20 47 54 30 36 4D 45 54 45 \
     52 3D 31 2C 43 58 43 53 00 01 00 32 C9 C6 0D 0A";

/// §5.2.3 page 11 example: LEN and CRC do not match. Must be rejected.
const CORRUPT_V3_PAGE11: &str = "78 78 12 22 0F 0C 1D 02 33 05 C9 02 7A C8 18 0C 46 58 60 00 14 00 01 CC 00 28 7D 00 1F 71 00 00 01 00 08 20 86 0D 0A";

const ALL_VALID: &[&str] = &[
    LOGIN,
    LOGIN_ACK,
    LOCATION_12,
    HEARTBEAT,
    HEARTBEAT_ACK,
    CMD_DYD_A958,
    REPLY_DYD_OK,
    CMD_DYD_A961,
    REPLY_DYD_ALREADY,
    CMD_HFYD_A963,
    REPLY_HFYD_OK,
    CMD_HFYD_A964,
    REPLY_HFYD_ALREADY,
    CMD_DWXX,
    REPLY_DWXX,
    CMD_SET_SEL,
    REPLY_SET_SEL,
    LOCATION_V3,
    CMD_QUERY_SEL,
    REPLY_QUERY_SEL,
    CMD_SET_ICCID,
    REPLY_SET_ICCID,
    ICCID_REPORT,
    ICCID_ACK,
    CMD_QUERY_ICCID,
    REPLY_QUERY_ICCID,
    CMD_SET_IEXVOL,
    REPLY_SET_IEXVOL,
    EXT_VOLTAGE,
    CMD_QUERY_IEXVOL,
    REPLY_QUERY_IEXVOL,
    CMD_SET_METER,
    REPLY_SET_METER,
    CMD_QUERY_METER,
    REPLY_QUERY_METER,
];

// ---------------------------------------------------------------- CRC and framing

#[test]
fn crc_x25_check_value() {
    // CRC-16/X-25 catalogue check value.
    assert_eq!(crc16(b"123456789"), 0x906E);
    // Login ACK body: LEN..SERIAL.
    assert_eq!(crc16(&[0x05, 0x01, 0x00, 0x02]), 0xEB47);
}

#[test]
fn every_appendix_frame_splits_and_reencodes_byte_exactly() {
    for fixture in ALL_VALID {
        let raw = bytes(fixture);
        let f = frame(fixture);
        assert_eq!(f.encode().expect("re-encode"), raw, "fixture {fixture}");
    }
}

#[test]
fn all_appendix_frames_concatenated_stream_through_the_decoder() {
    let mut stream = Vec::new();
    for fixture in ALL_VALID {
        stream.extend(bytes(fixture));
    }
    let mut decoder = FrameDecoder::new();
    // Feed in awkward 7-byte chunks.
    let mut frames = Vec::new();
    for chunk in stream.chunks(7) {
        decoder.push(chunk);
        while let Some(f) = decoder.next_frame().expect("no errors in a clean stream") {
            frames.push(f.encode().unwrap());
        }
    }
    assert_eq!(frames.len(), ALL_VALID.len());
    for (got, fixture) in frames.iter().zip(ALL_VALID) {
        assert_eq!(got, &bytes(fixture));
    }
    assert_eq!(decoder.buffered(), 0);
}

#[test]
fn corrupt_page11_v3_example_is_rejected() {
    let raw = bytes(CORRUPT_V3_PAGE11);
    // As a single buffer: an error, never a frame.
    assert!(split_frame(&raw).is_err());
    // Through the streaming decoder: no frame ever comes out.
    let mut decoder = FrameDecoder::new();
    decoder.push(&raw);
    let mut errors = 0;
    loop {
        match decoder.next_frame() {
            Ok(Some(f)) => panic!("corrupt example produced a frame: {f:?}"),
            Ok(None) => break,
            Err(_) => errors += 1,
        }
    }
    assert!(errors >= 1);
}

#[test]
fn fuel_cut_reply_with_crc_byte_0d_is_valid() {
    // The PDF bytes `... 00 1C F3 0D 0D 0A` look like a doubled 0D; the CRC really is 0xF30D.
    let f = frame(REPLY_DYD_ALREADY);
    assert_eq!(f.serial, 0x001C);
}

#[test]
fn bad_crc_variant_of_login_is_rejected_with_skip() {
    let mut raw = bytes(LOGIN);
    raw[5] ^= 0xFF; // corrupt one IMEI byte
    match split_frame(&raw) {
        Err(FrameError::BadCrc { skip, .. }) => assert_eq!(skip, raw.len()),
        other => panic!("expected BadCrc, got {other:?}"),
    }
}

// ---------------------------------------------------------------- typed decoding

#[test]
fn login_decodes_imei() {
    let f = frame(LOGIN);
    assert_eq!(f.serial, 2);
    match Packet::decode(&f).unwrap() {
        Packet::Login {
            imei,
            type_id,
            timezone_language,
        } => {
            assert_eq!(imei.as_str(), "353413532150362");
            assert_eq!(type_id, None);
            assert_eq!(timezone_language, None);
        }
        other => panic!("expected Login, got {other:?}"),
    }
}

#[test]
fn login_ack_is_reproduced_and_decoded_as_server_ack() {
    assert_eq!(ack(0x01, 0x0002), bytes(LOGIN_ACK));
    assert_eq!(
        ServerPacket::decode(&frame(LOGIN_ACK)).unwrap(),
        ServerPacket::Ack {
            proto: 0x01,
            content: vec![]
        }
    );
}

#[test]
fn location_0x12_decodes_vendor_values() {
    let f = frame(LOCATION_12);
    assert_eq!(f.serial, 3);
    let Packet::Location { gps, lbs } = Packet::decode(&f).unwrap() else {
        panic!("expected Location");
    };
    assert_eq!(
        gps.datetime,
        DateTime::new(2011, 8, 29, 17, 46, 16).unwrap()
    );
    assert_eq!(gps.gps_info_len, 12);
    assert_eq!(gps.satellites, 15);
    assert!(
        (gps.latitude - 23.111_668_333).abs() < 1e-6,
        "{}",
        gps.latitude
    );
    assert!(
        (gps.longitude - 114.409_285).abs() < 1e-6,
        "{}",
        gps.longitude
    );
    assert_eq!(gps.speed_kmh, 0);
    assert_eq!(gps.course, 143);
    assert!(gps.fixed);
    assert!(!gps.differential);
    assert_eq!(lbs.mcc, 460);
    assert_eq!(lbs.mnc, 0);
    assert_eq!(lbs.lac, 0x287D);
    assert_eq!(lbs.cell_id, 0x001FB8);
}

#[test]
fn heartbeat_decodes_and_ack_matches() {
    let f = frame(HEARTBEAT);
    assert_eq!(f.serial, 5);
    let Packet::Heartbeat {
        terminal,
        voltage_level,
        gsm_level,
        alarm,
        language,
    } = Packet::decode(&f).unwrap()
    else {
        panic!("expected Heartbeat");
    };
    assert!(!terminal.fuel_cut);
    assert!(terminal.gps_tracking);
    assert_eq!(terminal.alarm, TerminalAlarm::Normal);
    assert!(terminal.charging);
    assert!(!terminal.acc);
    assert!(!terminal.armed);
    assert_eq!(terminal.to_byte(), 0x44);
    assert_eq!(voltage_level, 1);
    assert_eq!(gsm_level, 4);
    assert_eq!(alarm, AlarmCode::Normal);
    assert_eq!(language, 1);
    assert_eq!(ack(0x13, 0x0005), bytes(HEARTBEAT_ACK));
}

#[test]
fn location_v3_decodes_vendor_values() {
    let f = frame(LOCATION_V3);
    assert_eq!(f.serial, 0x00B9);
    let Packet::LocationV3 {
        gps,
        lbs,
        acc,
        upload_mode,
        reupload,
        mileage,
    } = Packet::decode(&f).unwrap()
    else {
        panic!("expected LocationV3");
    };
    assert_eq!(gps.datetime, DateTime::new(2023, 8, 29, 3, 36, 24).unwrap());
    assert_eq!(gps.satellites, 6);
    assert!((gps.latitude - 22.601_951_111).abs() < 1e-6);
    assert!((gps.longitude - 113.832_026_667).abs() < 1e-6);
    assert_eq!(gps.course, 144);
    assert!(gps.fixed);
    assert_eq!(lbs.mcc, 460);
    assert_eq!(lbs.lac, 9711);
    assert_eq!(lbs.cell_id, 59533);
    assert!(!acc);
    assert_eq!(upload_mode, UploadMode::Interval);
    assert!(reupload);
    assert_eq!(mileage, 0);
}

#[test]
fn iccid_report_decodes_and_ack_matches() {
    let f = frame(ICCID_REPORT);
    assert!(f.extended);
    assert_eq!(f.serial, 0x000C);
    match Packet::decode(&f).unwrap() {
        Packet::InfoTransfer(InfoTransfer::Iccid { imei, imsi, iccid }) => {
            assert_eq!(imei, "123456789066668");
            assert_eq!(imsi, "460085452708410");
            assert_eq!(iccid, "898604D4222280228410");
        }
        other => panic!("expected Iccid, got {other:?}"),
    }
    assert_eq!(ack_extended(0x94, 0x0A, 0x000C), bytes(ICCID_ACK));
    assert_eq!(
        ServerPacket::decode(&frame(ICCID_ACK)).unwrap(),
        ServerPacket::Ack {
            proto: 0x94,
            content: vec![0x0A]
        }
    );
}

#[test]
fn external_voltage_decodes_12_20_volts() {
    let f = frame(EXT_VOLTAGE);
    assert!(f.extended);
    assert_eq!(f.serial, 0x0020);
    match Packet::decode(&f).unwrap() {
        Packet::InfoTransfer(InfoTransfer::ExternalVoltage { volts }) => {
            assert!((volts - 12.20).abs() < 1e-9, "{volts}");
        }
        other => panic!("expected ExternalVoltage, got {other:?}"),
    }
}

#[test]
fn command_replies_decode_text_flag_and_language() {
    let cases: &[(&str, u32, &str, u16, u16)] = &[
        (REPLY_DYD_OK, 0x0001_A958, "DYD=Success!", 2, 0x0018),
        (
            REPLY_DYD_ALREADY,
            0x0001_A961,
            "Already in the state of fuel supply cut off,the command is not running!",
            2,
            0x001C,
        ),
        (REPLY_HFYD_OK, 0x0001_A963, "HFYD=Success!", 2, 0x001E),
        (
            REPLY_HFYD_ALREADY,
            0x0001_A964,
            "Already in the state of fuel supply to resume,the command is not running!",
            2,
            0x001F,
        ),
        (
            REPLY_DWXX,
            0x0001_A967,
            "DWXX=Lat:N23.111682,Lon:E114.409217,Course:0.00,Speed:0.3518,DateTime:11-11-15  11:53:43",
            2,
            0x0023,
        ),
        (REPLY_SET_SEL, 1, "SETOK: GT06SEL=1,SZCS", 1, 0x0044),
        (REPLY_QUERY_SEL, 1, "READOK: GT06SEL=1,CXCS", 1, 0x001F),
        (REPLY_SET_ICCID, 1, "SETOK: GT06ICCID=1,SZCS", 1, 0x0009),
        (REPLY_QUERY_ICCID, 1, "READOK: GT06ICCID=0,CXCS", 1, 0x002C),
        (REPLY_SET_IEXVOL, 1, "SETOK: GT06IEXVOL=2,SZCS", 1, 0x001C),
        (
            REPLY_QUERY_IEXVOL,
            1,
            "READOK: GT06IEXVOL=0,CXCS",
            1,
            0x001A,
        ),
        (REPLY_SET_METER, 1, "SETOK: GT06METER=1,SZCS", 1, 0x0034),
        (REPLY_QUERY_METER, 1, "READOK: GT06METER=1,CXCS", 1, 0x0032),
    ];
    for (fixture, flag, text, lang, serial) in cases {
        let got = reply_text(fixture);
        assert_eq!(got, (*flag, text.to_string(), *lang, *serial), "{text}");
    }
}

#[test]
fn command_encoder_reproduces_every_appendix_0x80_frame() {
    let cases: &[(&str, u32, &str, u16)] = &[
        (CMD_DYD_A958, 0x0001_A958, "DYD,000000#", 0x00A0),
        (CMD_DYD_A961, 0x0001_A961, "DYD,000000#", 0x00A0),
        (CMD_HFYD_A963, 0x0001_A963, "HFYD,000000#", 0x00A0),
        (CMD_HFYD_A964, 0x0001_A964, "HFYD,000000#", 0x00A0),
        (CMD_DWXX, 0x0001_A967, "DWXX,000000#", 0x00A0),
        (CMD_SET_SEL, 1, "SZCS#GT06SEL=1", 0x001F),
        (CMD_QUERY_SEL, 1, "CXCS#GT06SEL", 0x0020),
        (CMD_SET_ICCID, 1, "SZCS#GT06ICCID=1", 0x0023),
        (CMD_QUERY_ICCID, 1, "CXCS#GT06ICCID", 0x0021),
        (CMD_SET_IEXVOL, 1, "SZCS#GT06IEXVOL=2", 0x0025),
        (CMD_QUERY_IEXVOL, 1, "CXCS#GT06IEXVOL", 0x0024),
        (CMD_SET_METER, 1, "SZCS#GT06METER=1", 0x0010),
        (CMD_QUERY_METER, 1, "CXCS#GT06METER", 0x000F),
    ];
    for (fixture, flag, text, serial) in cases {
        assert_eq!(
            command(*flag, text, *serial).unwrap(),
            bytes(fixture),
            "{text}"
        );
        assert_eq!(
            server_command(fixture),
            (*flag, text.to_string(), *serial),
            "{text}"
        );
    }
}

#[test]
fn typed_commands_render_the_appendix_command_texts() {
    use gt06::{Command, ParamKey};
    let pw = "000000".to_string();
    let cases = [
        (
            Command::FuelCut {
                password: pw.clone(),
            },
            "DYD,000000#",
        ),
        (
            Command::FuelRestore {
                password: pw.clone(),
            },
            "HFYD,000000#",
        ),
        (Command::PositionQuery { password: pw }, "DWXX,000000#"),
        (
            Command::SetParam {
                key: ParamKey::Gt06Sel,
                value: 1,
            },
            "SZCS#GT06SEL=1",
        ),
        (Command::QueryParam(ParamKey::Gt06Sel), "CXCS#GT06SEL"),
        (
            Command::SetParam {
                key: ParamKey::Gt06Iccid,
                value: 1,
            },
            "SZCS#GT06ICCID=1",
        ),
        (Command::QueryParam(ParamKey::Gt06Iccid), "CXCS#GT06ICCID"),
        (
            Command::SetParam {
                key: ParamKey::Gt06IexVol,
                value: 2,
            },
            "SZCS#GT06IEXVOL=2",
        ),
        (Command::QueryParam(ParamKey::Gt06IexVol), "CXCS#GT06IEXVOL"),
        (
            Command::SetParam {
                key: ParamKey::Gt06Meter,
                value: 1,
            },
            "SZCS#GT06METER=1",
        ),
        (Command::QueryParam(ParamKey::Gt06Meter), "CXCS#GT06METER"),
    ];
    for (cmd, text) in cases {
        assert_eq!(cmd.to_text().unwrap(), text);
    }
    // Typed command → 0x80 bytes, byte-exact with the appendix.
    let typed = Command::FuelCut {
        password: "000000".into(),
    }
    .encode(0x0001_A958, 0x00A0)
    .unwrap();
    assert_eq!(typed, bytes(CMD_DYD_A958));
}
