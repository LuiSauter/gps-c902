//! Property tests: encode → decode round trips for every packet type, and no panics on
//! arbitrary input. These stand in for `cargo-fuzz`, which needs a nightly toolchain.

use gt06::{
    AlarmCode, DateTime, Frame, FrameDecoder, GpsInfo, Imei, InfoTransfer, Lbs, Packet,
    ServerPacket, TerminalInfo, UploadMode, split_frame,
};
use proptest::prelude::*;

const KNOWN_PROTOS: &[u8] = &[0x01, 0x12, 0x13, 0x15, 0x16, 0x1A, 0x21, 0x22, 0x26, 0x94];

fn datetime() -> impl Strategy<Value = DateTime> {
    (
        2000u16..=2099,
        1u8..=12,
        1u8..=28,
        0u8..24,
        0u8..60,
        0u8..60,
    )
        .prop_map(|(y, mo, d, h, mi, s)| DateTime::new(y, mo, d, h, mi, s).unwrap())
}

/// Coordinates built from the raw wire units so the f64 round trip is exact.
fn coordinate(max_raw: u32) -> impl Strategy<Value = f64> {
    (0..=max_raw, any::<bool>()).prop_map(|(raw, neg)| {
        let v = f64::from(raw) / 1_800_000.0;
        if neg { -v } else { v }
    })
}

fn gps() -> impl Strategy<Value = GpsInfo> {
    (
        datetime(),
        0u8..16,
        0u8..16,
        coordinate(162_000_000),
        coordinate(324_000_000),
        any::<u8>(),
        0u16..1024,
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(
                datetime,
                gps_info_len,
                satellites,
                latitude,
                longitude,
                speed_kmh,
                course,
                fixed,
                differential,
            )| {
                GpsInfo {
                    datetime,
                    gps_info_len,
                    satellites,
                    latitude,
                    longitude,
                    speed_kmh,
                    course,
                    fixed,
                    differential,
                }
            },
        )
}

fn lbs() -> impl Strategy<Value = Lbs> {
    (any::<u16>(), any::<u8>(), any::<u16>(), 0u32..=0x00FF_FFFF).prop_map(
        |(mcc, mnc, lac, cell_id)| Lbs {
            mcc,
            mnc,
            lac,
            cell_id,
        },
    )
}

fn terminal() -> impl Strategy<Value = TerminalInfo> {
    any::<u8>().prop_map(TerminalInfo::from_byte)
}

fn alarm_code() -> impl Strategy<Value = AlarmCode> {
    any::<u8>().prop_map(AlarmCode::from)
}

fn upload_mode() -> impl Strategy<Value = UploadMode> {
    any::<u8>().prop_map(UploadMode::from)
}

fn digits(n: usize) -> impl Strategy<Value = String> {
    proptest::collection::vec(0u8..10, n)
        .prop_map(|v| v.iter().map(|d| char::from(b'0' + d)).collect())
}

fn ascii_text(max: usize) -> impl Strategy<Value = String> {
    proptest::string::string_regex(&format!("[ -~]{{0,{max}}}")).unwrap()
}

fn packet() -> impl Strategy<Value = Packet> {
    prop_oneof![
        (
            digits(14),
            proptest::option::of((any::<u16>(), any::<u16>()))
        )
            .prop_map(|(d, extra)| {
                Packet::Login {
                    imei: Imei::new(&format!("8{d}")).unwrap(),
                    type_id: extra.map(|e| e.0),
                    timezone_language: extra.map(|e| e.1),
                }
            }),
        (gps(), lbs()).prop_map(|(gps, lbs)| Packet::Location { gps, lbs }),
        (
            gps(),
            lbs(),
            any::<bool>(),
            upload_mode(),
            any::<bool>(),
            any::<u32>()
        )
            .prop_map(|(gps, lbs, acc, upload_mode, reupload, mileage)| {
                Packet::LocationV3 {
                    gps,
                    lbs,
                    acc,
                    upload_mode,
                    reupload,
                    mileage,
                }
            }),
        (
            terminal(),
            any::<u8>(),
            any::<u8>(),
            alarm_code(),
            any::<u8>()
        )
            .prop_map(|(terminal, voltage_level, gsm_level, alarm, language)| {
                Packet::Heartbeat {
                    terminal,
                    voltage_level,
                    gsm_level,
                    alarm,
                    language,
                }
            }),
        (
            gps(),
            any::<u8>(),
            lbs(),
            terminal(),
            any::<u8>(),
            any::<u8>(),
            alarm_code(),
            any::<u8>()
        )
            .prop_map(
                |(gps, lbs_length, lbs, terminal, voltage_level, gsm_level, alarm, language)| {
                    Packet::Alarm {
                        gps,
                        lbs_length,
                        lbs,
                        terminal,
                        voltage_level,
                        gsm_level,
                        alarm,
                        language,
                    }
                }
            ),
        (any::<u32>(), ascii_text(200), any::<u16>()).prop_map(|(server_flag, text, language)| {
            Packet::CommandReply {
                server_flag,
                text,
                language,
            }
        }),
        (
            gps(),
            any::<u8>(),
            lbs(),
            terminal(),
            any::<u8>(),
            any::<u8>(),
            alarm_code(),
            any::<u8>()
        )
            .prop_map(
                |(gps, lbs_length, lbs, terminal, voltage_level, gsm_level, alarm, language)| {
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
                }
            ),
        (any::<u32>(), any::<u8>(), ".{0,100}").prop_map(|(server_flag, encoding, text)| {
            Packet::CommandReplyEncoded {
                server_flag,
                encoding,
                text,
            }
        }),
        (
            gps(),
            proptest::string::string_regex("[+0-9]{0,21}").unwrap(),
            alarm_code(),
            any::<u8>()
        )
            .prop_map(|(gps, phone, alarm, language)| Packet::AddressQuery {
                gps,
                phone,
                alarm,
                language,
            }),
        any::<u16>().prop_map(|cv| Packet::InfoTransfer(InfoTransfer::ExternalVoltage {
            volts: f64::from(cv) / 100.0
        })),
        (
            digits(15),
            digits(15),
            proptest::string::string_regex("[0-9A-F]{20}").unwrap()
        )
            .prop_map(
                |(imei, imsi, iccid)| Packet::InfoTransfer(InfoTransfer::Iccid {
                    imei,
                    imsi,
                    iccid
                })
            ),
        (
            any::<u8>().prop_filter("not a known subtype", |s| *s != 0x00 && *s != 0x0A),
            proptest::collection::vec(any::<u8>(), 0..300)
        )
            .prop_map(|(subtype, data)| Packet::InfoTransfer(InfoTransfer::Other {
                subtype,
                data
            })),
        (
            any::<u8>().prop_filter("unknown proto", |p| !KNOWN_PROTOS.contains(p)),
            proptest::collection::vec(any::<u8>(), 0..250)
        )
            .prop_map(|(proto, content)| Packet::Unknown { proto, content }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn every_packet_type_roundtrips(p in packet(), serial in any::<u16>()) {
        let raw = p.encode(serial).unwrap();
        let (frame, used) = split_frame(&raw).unwrap().unwrap();
        prop_assert_eq!(used, raw.len());
        prop_assert_eq!(frame.serial, serial);
        let back = Packet::decode(&frame).unwrap();
        prop_assert_eq!(&back, &p);
        // Encoding the decoded packet again is byte-identical.
        prop_assert_eq!(back.encode(serial).unwrap(), raw);
    }

    #[test]
    fn frame_roundtrips(extended in any::<bool>(), proto in any::<u8>(),
                        content in proptest::collection::vec(any::<u8>(), 0..250), serial in any::<u16>()) {
        let f = Frame { extended, proto, content, serial };
        let raw = f.encode().unwrap();
        prop_assert_eq!(split_frame(&raw).unwrap(), Some((f, raw.len())));
    }

    #[test]
    fn decoder_never_panics_on_arbitrary_bytes(chunks in proptest::collection::vec(
        proptest::collection::vec(any::<u8>(), 0..64), 0..16)) {
        let mut dec = FrameDecoder::new();
        for chunk in &chunks {
            dec.push(chunk);
            // Every call either yields, errors with progress, or reports incomplete.
            for _ in 0..1_000 {
                let before = dec.buffered();
                match dec.next_frame() {
                    Ok(None) => break,
                    Ok(Some(f)) => {
                        let _ = Packet::decode(&f);
                        let _ = ServerPacket::decode(&f);
                    }
                    Err(e) => prop_assert!(e.skip() > 0 && dec.buffered() < before),
                }
            }
        }
    }

    #[test]
    fn valid_frames_with_random_content_never_panic(extended in any::<bool>(),
        proto in prop_oneof![proptest::sample::select(KNOWN_PROTOS.to_vec()), Just(0x80u8), Just(0x97u8), any::<u8>()],
        content in proptest::collection::vec(any::<u8>(), 0..120), serial in any::<u16>()) {
        let f = Frame { extended, proto, content, serial };
        let _ = Packet::decode(&f);
        let _ = ServerPacket::decode(&f);
    }

    #[test]
    fn frames_survive_garbage_prefix(garbage in proptest::collection::vec(any::<u8>(), 0..40), p in packet()) {
        let raw = p.encode(1).unwrap();
        let mut dec = FrameDecoder::new();
        dec.push(&garbage);
        dec.push(&raw);
        let mut found = false;
        for _ in 0..200 {
            match dec.next_frame() {
                Ok(Some(f)) => {
                    if Packet::decode(&f).ok().as_ref() == Some(&p) { found = true; break; }
                }
                Ok(None) => break,
                Err(_) => {}
            }
        }
        // Only a stray start byte in the garbage can form a false start marker whose LEN makes
        // the decoder wait for more data; otherwise the real frame must be found.
        prop_assert!(found || garbage.iter().any(|b| *b == 0x78 || *b == 0x79));
    }
}
