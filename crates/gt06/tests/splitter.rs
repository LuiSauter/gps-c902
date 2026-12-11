//! Streaming frame splitter: garbage, multiple frames, split frames, bad CRC, limits.

use gt06::{Frame, FrameDecoder, FrameError, ack, split_frame};

fn login_ack() -> Vec<u8> {
    ack(0x01, 2)
}

fn heartbeat_ack() -> Vec<u8> {
    ack(0x13, 5)
}

#[test]
fn empty_and_partial_buffers_are_incomplete() {
    assert_eq!(split_frame(&[]).unwrap(), None);
    let full = login_ack();
    for cut in 1..full.len() {
        assert_eq!(split_frame(&full[..cut]).unwrap(), None, "cut at {cut}");
    }
}

#[test]
fn garbage_before_a_frame_is_skipped_then_frame_returned() {
    let mut buf = vec![0x00, 0xFF, 0x78, 0x11, 0x79, 0x0D, 0x0A];
    buf.extend(login_ack());
    let mut dec = FrameDecoder::new();
    dec.push(&buf);
    match dec.next_frame() {
        Err(FrameError::Garbage { skip }) => assert_eq!(skip, 7),
        other => panic!("expected garbage first, got {other:?}"),
    }
    let f = dec.next_frame().unwrap().expect("frame after garbage");
    assert_eq!(f.proto, 0x01);
    assert_eq!(f.serial, 2);
    assert_eq!(dec.next_frame().unwrap(), None);
    assert_eq!(dec.buffered(), 0);
}

#[test]
fn garbage_only_keeps_a_possible_start_byte() {
    // A trailing 0x78 may be the first byte of the next frame.
    match split_frame(&[0x01, 0x02, 0x78]) {
        Err(FrameError::Garbage { skip }) => assert_eq!(skip, 2),
        other => panic!("{other:?}"),
    }
    assert_eq!(split_frame(&[0x78]).unwrap(), None);
    assert_eq!(split_frame(&[0x79]).unwrap(), None);
}

#[test]
fn two_frames_in_one_buffer() {
    let mut buf = login_ack();
    buf.extend(heartbeat_ack());
    let (first, used) = split_frame(&buf).unwrap().unwrap();
    assert_eq!(first.proto, 0x01);
    assert_eq!(used, 10);
    let (second, used2) = split_frame(&buf[used..]).unwrap().unwrap();
    assert_eq!(second.proto, 0x13);
    assert_eq!(used2, 10);

    let mut dec = FrameDecoder::new();
    dec.push(&buf);
    assert_eq!(dec.next_frame().unwrap().unwrap().proto, 0x01);
    assert_eq!(dec.next_frame().unwrap().unwrap().proto, 0x13);
    assert_eq!(dec.next_frame().unwrap(), None);
}

#[test]
fn frame_split_across_pushes() {
    let buf = Frame {
        extended: true,
        proto: 0x94,
        content: vec![0x00, 0x04, 0xC4],
        serial: 0x20,
    }
    .encode()
    .unwrap();
    let mut dec = FrameDecoder::new();
    for (i, b) in buf.iter().enumerate() {
        dec.push(&[*b]);
        let got = dec.next_frame().unwrap();
        if i + 1 < buf.len() {
            assert_eq!(got, None, "byte {i}");
        } else {
            let f = got.expect("complete");
            assert!(f.extended);
            assert_eq!(f.content, vec![0x00, 0x04, 0xC4]);
        }
    }
}

#[test]
fn bad_crc_is_reported_and_following_frame_still_returned() {
    let mut bad = login_ack();
    bad[7] ^= 0x01; // flip a CRC bit
    let mut buf = bad.clone();
    buf.extend(heartbeat_ack());
    let mut dec = FrameDecoder::new();
    dec.push(&buf);
    match dec.next_frame() {
        Err(FrameError::BadCrc {
            skip,
            expected,
            actual,
        }) => {
            assert_eq!(skip, bad.len());
            assert_ne!(expected, actual);
        }
        other => panic!("expected BadCrc, got {other:?}"),
    }
    let f = dec
        .next_frame()
        .unwrap()
        .expect("valid frame after bad one");
    assert_eq!(f.proto, 0x13);
    assert_eq!(f.serial, 5);
}

#[test]
fn bad_stop_bits_resync_on_next_start() {
    let mut bad = login_ack();
    let n = bad.len();
    bad[n - 1] = 0x00; // stop bits 0D 00
    let mut buf = bad;
    buf.extend(heartbeat_ack());
    let mut dec = FrameDecoder::new();
    dec.push(&buf);
    let mut frames = Vec::new();
    let mut errors = 0;
    loop {
        match dec.next_frame() {
            Ok(Some(f)) => frames.push(f),
            Ok(None) => break,
            Err(e) => {
                assert!(e.skip() > 0);
                errors += 1;
            }
        }
    }
    assert!(errors >= 1);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].proto, 0x13);
}

#[test]
fn too_short_length_is_rejected() {
    // LEN 4 cannot hold proto + serial + CRC.
    let buf = [0x78, 0x78, 0x04, 0x01, 0x00, 0x01, 0x00, 0x0D, 0x0A];
    match split_frame(&buf) {
        Err(FrameError::BadLength { skip, .. }) => assert_eq!(skip, 1),
        other => panic!("{other:?}"),
    }
}

#[test]
fn oversized_extended_length_is_rejected_without_waiting() {
    let buf = [0x79, 0x79, 0xFF, 0xFF, 0x94];
    match split_frame(&buf) {
        Err(FrameError::BadLength { skip, .. }) => assert_eq!(skip, 1),
        other => panic!("{other:?}"),
    }
}

#[test]
fn false_start_marker_does_not_swallow_the_real_frame() {
    // A stray 0x79 right before a real extended frame forms `79 79 79 00` (LEN 0x7900, too
    // long). Skipping a single byte keeps the real start marker.
    let real = Frame {
        extended: true,
        proto: 0x94,
        content: vec![0x00, 0x04, 0xC4],
        serial: 1,
    }
    .encode()
    .unwrap();
    let mut buf = vec![0x79];
    buf.extend(&real);
    let mut dec = FrameDecoder::new();
    dec.push(&buf);
    assert!(dec.next_frame().is_err());
    let f = dec.next_frame().unwrap().expect("real frame survives");
    assert_eq!(f.proto, 0x94);
}
