//! 1,000 concurrent simulated devices (10× the fleet): all ACKed, ACKs under 100 ms.

mod common;

use std::time::Duration;

use common::*;
use gateway::{GatewayConfig, GatewayEvent};
use tokio::time::{Instant, sleep};

const DEVICES: u32 = 1_000;
/// Target from `docs/plan.md` §10.
const ACK_TARGET: Duration = Duration::from_millis(100);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thousand_simulated_devices_are_acked_quickly() {
    let gw = start(GatewayConfig {
        max_connections_per_ip: 0,
        ..cfg()
    })
    .await;
    let mut events = gw.events;
    let connected = tokio::spawn(async move {
        let mut n = 0u32;
        while let Some(e) = events.recv().await {
            if matches!(e, GatewayEvent::Connected { known: true, .. }) {
                n += 1;
            }
        }
        n
    });

    let mut cfg = sim(gw.addr, 880_000_000_000_000, DEVICES);
    cfg.interval = Duration::from_secs(1);
    cfg.heartbeat = Duration::from_secs(1);
    cfg.ack_timeout = Duration::from_secs(5);
    cfg.backoff_initial = Duration::from_millis(200);
    let t0 = Instant::now();
    let fleet = simulator::spawn(cfg).unwrap();
    while gw.handle.online_count() < DEVICES as usize {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "only {} of {DEVICES} online",
            gw.handle.online_count()
        );
        sleep(Duration::from_millis(50)).await;
    }
    let all_online = t0.elapsed();
    // Let every device send a few positions and heartbeats.
    sleep(Duration::from_secs(3)).await;
    let m = gw.handle.metrics();
    println!(
        "1000 devices online after {all_online:?}; ACKs {} (gateway-side) last {:?} max {:?} mean {:?}; accepted {} packets {}",
        m.ack_latency.count,
        m.ack_latency.last,
        m.ack_latency.max,
        m.ack_latency.sum / u32::try_from(m.ack_latency.count.max(1)).unwrap(),
        m.connections_accepted,
        m.packets_in
    );
    assert_eq!(gw.handle.online_count(), DEVICES as usize);
    assert!(m.ack_latency.count >= u64::from(DEVICES) * 2, "{m:?}");
    assert!(m.ack_latency.max < ACK_TARGET, "{m:?}");
    assert_eq!(
        m.connections_accepted,
        u64::from(DEVICES),
        "no device had to reconnect"
    );

    // Client-side round trip: 1,000 more devices log in at once while the fleet runs.
    let addr = gw.addr;
    let probes: Vec<_> = (0..DEVICES)
        .map(|i| {
            tokio::spawn(async move {
                let mut dev = RawDevice::connect(addr).await;
                let rtt = dev.login(&imei(881_000_000_000_000 + u64::from(i))).await;
                (rtt, dev)
            })
        })
        .collect();
    let mut rtts = Vec::new();
    let mut keep = Vec::new();
    for p in probes {
        let (rtt, dev) = p.await.unwrap();
        rtts.push(rtt);
        keep.push(dev);
    }
    rtts.sort();
    let p50 = rtts[rtts.len() / 2];
    let p99 = rtts[rtts.len() * 99 / 100];
    let max = *rtts.last().unwrap();
    println!(
        "login ACK round trip, 1000 concurrent raw logins: p50 {p50:?} p99 {p99:?} max {max:?}"
    );
    // Client-side numbers include the test's own scheduling; keep a looser bound there.
    assert!(max < Duration::from_millis(500), "client max {max:?}");
    assert_eq!(gw.handle.online_count(), 2 * DEVICES as usize);
    let m = gw.handle.metrics();
    println!(
        "gateway-side ACK latency after both phases: max {:?}",
        m.ack_latency.max
    );
    assert!(m.ack_latency.max < ACK_TARGET, "{m:?}");

    abort_all(fleet);
    drop(keep);
    gw.shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(10), gw.task)
        .await
        .unwrap()
        .unwrap();
    assert!(connected.await.unwrap() >= 2 * DEVICES);
}
