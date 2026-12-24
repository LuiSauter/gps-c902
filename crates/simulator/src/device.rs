//! One simulated C902: connection lifecycle, motion, packets and command handling.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gt06::{
    AlarmCode, DateTime, FrameDecoder, GpsInfo, Imei, Lbs, Packet, ServerPacket, TerminalAlarm,
    TerminalInfo, UploadMode, proto,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{
    Instant, MissedTickBehavior, interval, interval_at, sleep, sleep_until, timeout,
};

use crate::fleet::{self, VehicleSim};
use crate::{Scenario, SimConfig, SimError};

const ALREADY_CUT: &str = "Already in the state of fuel supply cut off,the command is not running!";
const ALREADY_RESTORED: &str =
    "Already in the state of fuel supply to resume,the command is not running!";
/// Language word in replies: English.
const LANGUAGE_EN: u16 = 2;
/// Bolivia.
const MCC_BOLIVIA: u16 = 736;
/// Heading change (degrees) that triggers an extra "cornering" point.
const HEADING_CHANGE_DEG: i32 = 30;

const ALARM_CYCLE: [(AlarmCode, TerminalAlarm); 3] = [
    (AlarmCode::Sos, TerminalAlarm::Sos),
    (AlarmCode::PowerCut, TerminalAlarm::PowerCut),
    (AlarmCode::Shock, TerminalAlarm::Shock),
];

enum SessionEnd {
    /// Scripted coverage gap started (offline scenario).
    CoverageLost,
}

enum Event {
    Position,
    Heartbeat,
    Read(Result<(), SimError>),
    HeartbeatAckTimeout,
}

struct Conn {
    stream: TcpStream,
    decoder: FrameDecoder,
    buf: Vec<u8>,
}

impl Conn {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), SimError> {
        self.stream.write_all(bytes).await?;
        Ok(())
    }

    /// Reads once from the socket into the frame decoder (cancel-safe).
    async fn read(&mut self) -> Result<(), SimError> {
        let n = self.stream.read(&mut self.buf).await?;
        if n == 0 {
            return Err(SimError::Closed);
        }
        self.decoder.push(self.buf.get(..n).unwrap_or_default());
        Ok(())
    }

    /// Next decoded server packet already buffered; framing errors are logged and skipped.
    fn next_packet(&mut self) -> Option<ServerPacket> {
        loop {
            match self.decoder.next_frame() {
                Ok(Some(frame)) => match ServerPacket::decode(&frame) {
                    Ok(p) => return Some(p),
                    Err(e) => tracing::warn!("undecodable server packet: {e}"),
                },
                Ok(None) => return None,
                Err(e) => tracing::warn!("framing error from server: {e}"),
            }
        }
    }

    async fn wait_ack(&mut self, want: u8) -> Result<(), SimError> {
        loop {
            while let Some(p) = self.next_packet() {
                if matches!(p, ServerPacket::Ack { proto, .. } if proto == want) {
                    return Ok(());
                }
            }
            self.read().await?;
        }
    }
}

/// State of one simulated device. It survives reconnects (the device does not reboot).
pub(crate) struct Device {
    cfg: Arc<SimConfig>,
    index: u32,
    imei: Imei,
    serial: u16,
    rng: u64,
    distance_m: f64,
    odometer_m: f64,
    acc: bool,
    phase_ticks: u32,
    ticks: u64,
    fuel_cut: bool,
    alarm_cycle: usize,
    online_sent: u32,
    gap_remaining: u32,
    buffer: Vec<Packet>,
    params: HashMap<String, String>,
    last_gps: Option<GpsInfo>,
    last_lbs: Lbs,
    /// [`Scenario::Fleet`]: the motion model that replaces [`Device::advance`].
    fleet: Option<VehicleSim>,
}

/// Current unix time, seconds.
pub(crate) fn now_unix() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    i64::try_from(secs).unwrap_or_default()
}

fn now_utc() -> DateTime {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    DateTime::from_unix(i64::try_from(secs).unwrap_or_default()).unwrap_or(DateTime {
        year: 2000,
        month: 1,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
    })
}

fn hemisphere(v: f64, pos: char, neg: char) -> String {
    let h = if v.is_sign_negative() { neg } else { pos };
    format!("{h}{:.6}", v.abs())
}

impl Device {
    pub(crate) fn new(cfg: Arc<SimConfig>, index: u32, imei: Imei) -> Self {
        let seed = imei
            .as_str()
            .parse::<u64>()
            .unwrap_or(1)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            | 1;
        // Spread devices along the loop.
        let offset = (f64::from(index) * 0.618_033_988_75).fract() * cfg.route.length_m();
        Device {
            last_lbs: Lbs {
                mcc: MCC_BOLIVIA,
                mnc: 2,
                lac: 0x0A00 + (index % 256) as u16,
                cell_id: 0x1000,
            },
            cfg,
            index,
            imei,
            serial: 1,
            rng: seed,
            distance_m: offset,
            odometer_m: 0.0,
            acc: true,
            phase_ticks: 0,
            ticks: 0,
            fuel_cut: false,
            alarm_cycle: 0,
            online_sent: 0,
            gap_remaining: 0,
            buffer: Vec::new(),
            params: HashMap::new(),
            last_gps: None,
            fleet: None,
        }
    }

    /// Drives this device with a fleet-scenario motion model.
    pub(crate) fn with_fleet(mut self, sim: VehicleSim) -> Self {
        self.acc = sim.acc();
        self.fleet = Some(sim);
        self
    }

    /// Fleet scenario: one tick of the motion model (one report interval of simulated time).
    fn fleet_tick(&mut self) -> Vec<Packet> {
        let fuel_cut = self.fuel_cut;
        let secs = fleet::report_secs(self.cfg.interval);
        let Some(sim) = self.fleet.as_mut() else {
            return Vec::new();
        };
        let packets = sim.advance(secs, fuel_cut);
        self.acc = sim.acc();
        if let Some(Packet::LocationV3 { gps, lbs, .. }) = packets.last() {
            self.last_gps = Some(*gps);
            self.last_lbs = *lbs;
        }
        self.ticks += 1;
        packets
    }

    fn fleet_in_coverage(&self) -> bool {
        self.fleet.as_ref().is_none_or(VehicleSim::in_coverage)
    }

    fn next_serial(&mut self) -> u16 {
        let s = self.serial;
        self.serial = self.serial.checked_add(1).unwrap_or(1);
        s
    }

    fn rand(&mut self) -> u64 {
        // xorshift64
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    async fn send(&mut self, conn: &mut Conn, packet: &Packet) -> Result<(), SimError> {
        let serial = self.next_serial();
        conn.send(&packet.encode(serial)?).await
    }

    /// Runs forever: connect, log in, report; reconnect with backoff on failure.
    pub(crate) async fn run(mut self) {
        let mut backoff = self.cfg.backoff_initial;
        loop {
            if !self.fleet_in_coverage() {
                tracing::info!(imei = %self.imei, "out of coverage, buffering");
                while !self.fleet_in_coverage() {
                    sleep(self.cfg.interval).await;
                    let packets = self.fleet_tick();
                    self.buffer.extend(packets);
                }
            }
            if self.gap_remaining > 0 {
                tracing::info!(imei = %self.imei, ticks = self.gap_remaining, "out of coverage, buffering");
                while self.gap_remaining > 0 {
                    sleep(self.cfg.interval).await;
                    let p = self.advance(true);
                    self.buffer.push(p);
                    self.gap_remaining -= 1;
                }
            }
            match self.session(&mut backoff).await {
                Ok(SessionEnd::CoverageLost) => {}
                Err(e) => {
                    tracing::warn!(imei = %self.imei, "session ended: {e}; retry in {backoff:?}");
                    sleep(backoff).await;
                    backoff = (backoff * 2).min(self.cfg.backoff_max);
                }
            }
        }
    }

    async fn session(&mut self, backoff: &mut Duration) -> Result<SessionEnd, SimError> {
        let cfg = self.cfg.clone();
        let stream = timeout(
            cfg.ack_timeout,
            TcpStream::connect((cfg.host.as_str(), cfg.port)),
        )
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "connect timeout"))??;
        stream.set_nodelay(true)?;
        let mut conn = Conn {
            stream,
            decoder: FrameDecoder::new(),
            buf: vec![0; 1024],
        };

        let login = Packet::Login {
            imei: self.imei.clone(),
            type_id: None,
            timezone_language: None,
        };
        self.send(&mut conn, &login).await?;
        timeout(cfg.ack_timeout, conn.wait_ack(proto::LOGIN))
            .await
            .map_err(|_| SimError::AckTimeout(proto::LOGIN))??;
        *backoff = cfg.backoff_initial;
        tracing::info!(imei = %self.imei, "logged in");

        for p in std::mem::take(&mut self.buffer) {
            self.send(&mut conn, &p).await?;
        }
        self.online_sent = 0;

        let mut pos = interval(cfg.interval);
        pos.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut hb = interval_at(Instant::now() + cfg.heartbeat, cfg.heartbeat);
        hb.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut hb_deadline: Option<Instant> = None;

        loop {
            while let Some(p) = conn.next_packet() {
                self.on_server_packet(&mut conn, p, &mut hb_deadline)
                    .await?;
            }
            let deadline = hb_deadline;
            let event = tokio::select! {
                _ = pos.tick() => Event::Position,
                _ = hb.tick() => Event::Heartbeat,
                r = conn.read() => Event::Read(r),
                _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    Event::HeartbeatAckTimeout
                }
            };
            match event {
                Event::Position if self.fleet.is_some() => {
                    let mut lost = false;
                    for p in self.fleet_tick() {
                        lost |= matches!(p, Packet::LocationV3 { reupload: true, .. });
                        if lost {
                            self.buffer.push(p);
                        } else {
                            self.send(&mut conn, &p).await?;
                        }
                    }
                    if lost || !self.fleet_in_coverage() {
                        return Ok(SessionEnd::CoverageLost);
                    }
                }
                Event::Position => {
                    if cfg.scenario == Scenario::Offline
                        && self.online_sent >= cfg.tuning.online_ticks
                    {
                        let p = self.advance(true);
                        self.buffer.push(p);
                        self.gap_remaining = cfg.tuning.offline_ticks.saturating_sub(1);
                        return Ok(SessionEnd::CoverageLost);
                    }
                    let p = self.advance(false);
                    self.send(&mut conn, &p).await?;
                    self.online_sent += 1;
                    if cfg.scenario == Scenario::Alarms
                        && cfg.tuning.alarm_every_ticks > 0
                        && self.ticks % u64::from(cfg.tuning.alarm_every_ticks) == 0
                    {
                        let a = self.alarm();
                        self.send(&mut conn, &a).await?;
                    }
                }
                Event::Heartbeat => {
                    let h = self.heartbeat();
                    self.send(&mut conn, &h).await?;
                    if hb_deadline.is_none() {
                        hb_deadline = Some(Instant::now() + cfg.ack_timeout);
                    }
                }
                Event::Read(r) => r?,
                Event::HeartbeatAckTimeout => return Err(SimError::AckTimeout(proto::HEARTBEAT)),
            }
        }
    }

    async fn on_server_packet(
        &mut self,
        conn: &mut Conn,
        packet: ServerPacket,
        hb_deadline: &mut Option<Instant>,
    ) -> Result<(), SimError> {
        match packet {
            ServerPacket::Ack { proto, .. } if proto == gt06::proto::HEARTBEAT => {
                *hb_deadline = None;
            }
            ServerPacket::Command { server_flag, text } => {
                let reply = self.handle_command(&text);
                tracing::info!(imei = %self.imei, %text, %reply, "command");
                let p = Packet::CommandReply {
                    server_flag,
                    text: reply,
                    language: LANGUAGE_EN,
                };
                self.send(conn, &p).await?;
            }
            other => tracing::debug!(imei = %self.imei, ?other, "server packet"),
        }
        Ok(())
    }

    /// Reply text for a command, mimicking the vendor firmware where it is documented.
    fn handle_command(&mut self, text: &str) -> String {
        let text = text.trim();
        let mut parts = text.split([',', '#']);
        let name = parts.next().unwrap_or_default().to_ascii_uppercase();
        match name.as_str() {
            "DYD" => {
                if self.fuel_cut {
                    ALREADY_CUT.into()
                } else {
                    self.fuel_cut = true;
                    "DYD=Success!".into()
                }
            }
            "HFYD" => {
                if self.fuel_cut {
                    self.fuel_cut = false;
                    "HFYD=Success!".into()
                } else {
                    ALREADY_RESTORED.into()
                }
            }
            "RELAY" => {
                match parts.next() {
                    Some("1") => self.fuel_cut = true,
                    Some("0") => self.fuel_cut = false,
                    _ => return "RELAY=ERROR".into(),
                }
                "RELAY=OK".into()
            }
            "DWXX" => self.dwxx(),
            "SZCS" => match text.split_once('#').and_then(|(_, kv)| kv.split_once('=')) {
                Some((k, v)) => {
                    self.params.insert(k.to_string(), v.to_string());
                    format!("SETOK: {k}={v},SZCS")
                }
                None => "SZCS=ERROR".into(),
            },
            "CXCS" => {
                let key = text.split_once('#').map(|(_, k)| k).unwrap_or_default();
                let value = self.params.get(key).map(String::as_str).unwrap_or("0");
                format!("READOK: {key}={value},CXCS")
            }
            "" => "ERROR".into(),
            _ => format!("{name}=OK"),
        }
    }

    fn dwxx(&self) -> String {
        let Some(g) = self.last_gps else {
            return "DWXX=No GPS".into();
        };
        let d = g.datetime;
        format!(
            "DWXX=Lat:{},Lon:{},Course:{}.00,Speed:{}.0000,DateTime:{:02}-{:02}-{:02}  {:02}:{:02}:{:02}",
            hemisphere(g.latitude, 'N', 'S'),
            hemisphere(g.longitude, 'E', 'W'),
            g.course,
            g.speed_kmh,
            d.year % 100,
            d.month,
            d.day,
            d.hour,
            d.minute,
            d.second
        )
    }

    /// Moves one tick along the route and returns the V3 position.
    fn advance(&mut self, reupload: bool) -> Packet {
        let t = &self.cfg.tuning;
        self.ticks += 1;
        self.phase_ticks += 1;
        let prev_acc = self.acc;
        if self.acc && self.phase_ticks > t.acc_on_ticks {
            self.acc = false;
            self.phase_ticks = 1;
        } else if !self.acc && self.phase_ticks > t.acc_off_ticks {
            self.acc = true;
            self.phase_ticks = 1;
        }
        let speed_kmh: u8 = if self.acc && !self.fuel_cut {
            20 + (self.rand() % 36) as u8
        } else {
            0
        };
        let metres = f64::from(speed_kmh) / 3.6 * self.cfg.interval.as_secs_f64();
        self.distance_m += metres;
        self.odometer_m += metres;
        let rp = self.cfg.route.position_at(self.distance_m);

        let upload_mode = if self.acc != prev_acc {
            UploadMode::AccChange
        } else if self.last_gps.is_some_and(|g| {
            let diff = (i32::from(g.course) - i32::from(rp.course)).rem_euclid(360);
            diff.min(360 - diff) > HEADING_CHANGE_DEG
        }) {
            UploadMode::HeadingChange
        } else {
            UploadMode::Interval
        };
        let gps = GpsInfo {
            datetime: now_utc(),
            gps_info_len: 12,
            satellites: 6 + (self.rand() % 7) as u8,
            latitude: rp.latitude,
            longitude: rp.longitude,
            speed_kmh,
            course: rp.course,
            fixed: true,
            differential: false,
        };
        self.last_gps = Some(gps);
        self.last_lbs.cell_id = 0x1000 + rp.segment as u32;
        Packet::LocationV3 {
            gps,
            lbs: self.last_lbs,
            acc: self.acc,
            upload_mode,
            reupload,
            mileage: (self.odometer_m / 1000.0) as u32,
        }
    }

    fn terminal(&self, alarm: TerminalAlarm, charging: bool) -> TerminalInfo {
        TerminalInfo {
            fuel_cut: self.fuel_cut,
            gps_tracking: true,
            alarm,
            charging,
            acc: self.acc,
            armed: false,
        }
    }

    fn heartbeat(&self) -> Packet {
        Packet::Heartbeat {
            terminal: self.terminal(TerminalAlarm::Normal, true),
            voltage_level: 6,
            gsm_level: 4,
            alarm: AlarmCode::Normal,
            language: LANGUAGE_EN as u8,
        }
    }

    /// Next alarm in the SOS → power cut → vibration cycle, at the last position.
    fn alarm(&mut self) -> Packet {
        let (code, kind) = ALARM_CYCLE
            .get(self.alarm_cycle % ALARM_CYCLE.len())
            .copied()
            .unwrap_or((AlarmCode::Sos, TerminalAlarm::Sos));
        self.alarm_cycle += 1;
        let power_cut = code == AlarmCode::PowerCut;
        let gps = self.last_gps.unwrap_or_else(|| {
            let rp = self.cfg.route.position_at(self.distance_m);
            GpsInfo {
                datetime: now_utc(),
                gps_info_len: 12,
                satellites: 0,
                latitude: rp.latitude,
                longitude: rp.longitude,
                speed_kmh: 0,
                course: rp.course,
                fixed: false,
                differential: false,
            }
        });
        tracing::info!(imei = %self.imei, device = self.index, ?code, "alarm");
        Packet::Alarm {
            gps,
            lbs_length: 9,
            lbs: self.last_lbs,
            terminal: self.terminal(kind, !power_cut),
            voltage_level: if power_cut { 3 } else { 6 },
            gsm_level: 4,
            alarm: code,
            language: LANGUAGE_EN as u8,
        }
    }
}
