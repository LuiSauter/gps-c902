//! Capture mode (T1): one line per frame in each direction, to stdout and a file.

mod common;

use std::time::Duration;

use common::*;
use gateway::{CancellationToken, Capture};
use gt06::ServerPacket;

struct TempFile(std::path::PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[tokio::test]
async fn capture_writes_one_line_per_frame() {
    let path = std::env::temp_dir().join(format!(
        "gateway-capture-{}-{}.log",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let file = TempFile(path.clone());
    let capture = Capture::bind("127.0.0.1:0", Some(path.clone()))
        .await
        .unwrap();
    let addr = capture.local_addr().unwrap();
    let shutdown = CancellationToken::new();
    let run = tokio::spawn(capture.run(shutdown.clone()));

    let mut dev = RawDevice::connect(addr).await;
    let local = dev.stream.local_addr().unwrap().to_string();
    dev.send(&[0x01, 0x02]).await; // garbage before the login
    dev.send(&unhex(LOGIN_HEX)).await;
    assert_eq!(hex(&dev.expect_frame().await.1), LOGIN_ACK_HEX);
    dev.send(&unhex(HEARTBEAT_HEX)).await;
    assert!(matches!(
        dev.expect_frame().await.0,
        ServerPacket::Ack { proto: 0x13, .. }
    ));
    dev.send(&unhex(POSITION_HEX)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(dev);
    shutdown.cancel();
    tokio::time::timeout(STEP, run)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    let text = std::fs::read_to_string(&file.0).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    println!("{text}");
    assert_eq!(lines.len(), 6, "{text}");
    let fields: Vec<Vec<&str>> = lines.iter().map(|l| l.splitn(6, ' ').collect()).collect();
    for f in &fields {
        assert_eq!(f.len(), 6, "{f:?}");
        let ts = f[0];
        assert_eq!(ts.len(), "2026-12-11T14:03:22.123Z".len(), "{ts}");
        assert!(ts.ends_with('Z') && ts.as_bytes()[10] == b'T', "{ts}");
        assert_eq!(f[1], local);
    }
    let cols = |i: usize| (fields[i][2], fields[i][3], fields[i][4]);
    assert_eq!(cols(0), ("in", "-", "0102"));
    assert!(fields[0][5].starts_with("ERROR"), "{:?}", fields[0]);
    assert_eq!(cols(1), ("in", VENDOR_IMEI, LOGIN_HEX));
    assert_eq!(fields[1][5], format!("LOGIN imei={VENDOR_IMEI}"));
    assert_eq!(cols(2), ("out", VENDOR_IMEI, LOGIN_ACK_HEX));
    assert_eq!(fields[2][5], "ACK proto=0x01 serial=2");
    assert_eq!(cols(3), ("in", VENDOR_IMEI, HEARTBEAT_HEX));
    assert!(
        fields[3][5].starts_with("HEARTBEAT info=0x44"),
        "{:?}",
        fields[3]
    );
    assert_eq!(cols(4), ("out", VENDOR_IMEI, HEARTBEAT_ACK_HEX));
    assert_eq!(cols(5), ("in", VENDOR_IMEI, POSITION_HEX));
    assert!(
        fields[5][5].starts_with("LOCATION time=2011-08-29T17:46:16 lat=23.111"),
        "{:?}",
        fields[5]
    );
}
