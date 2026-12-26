//! One-line human summaries of packets (capture mode and logs).

use gt06::{GpsInfo, InfoTransfer, Lbs, Packet, ServerPacket, TerminalInfo, split_frame};

fn gps(g: &GpsInfo) -> String {
    format!(
        "time={} lat={:.6} lon={:.6} speed={} course={} sats={} fix={}",
        g.datetime.to_string().replace(' ', "T"),
        g.latitude,
        g.longitude,
        g.speed_kmh,
        g.course,
        g.satellites,
        u8::from(g.fixed)
    )
}

fn lbs(l: &Lbs) -> String {
    format!(
        "mcc={} mnc={} lac={} cell={}",
        l.mcc, l.mnc, l.lac, l.cell_id
    )
}

fn terminal(t: &TerminalInfo) -> String {
    format!(
        "info={:#04x} acc={} charging={} fuel_cut={} gps={} armed={} terminal_alarm={:?}",
        t.to_byte(),
        u8::from(t.acc),
        u8::from(t.charging),
        u8::from(t.fuel_cut),
        u8::from(t.gps_tracking),
        u8::from(t.armed),
        t.alarm
    )
}

/// Summary of a device → server packet, e.g. `LOGIN imei=353413532150362`.
pub fn describe(packet: &Packet) -> String {
    match packet {
        Packet::Login {
            imei,
            type_id,
            timezone_language,
        } => {
            let mut s = format!("LOGIN imei={imei}");
            if let Some(t) = type_id {
                s.push_str(&format!(" type={t:#06x}"));
            }
            if let Some(tz) = timezone_language {
                s.push_str(&format!(" tz_lang={tz:#06x}"));
            }
            s
        }
        Packet::Location { gps: g, lbs: l } => format!("LOCATION {} {}", gps(g), lbs(l)),
        Packet::LocationV3 {
            gps: g,
            lbs: l,
            acc,
            upload_mode,
            reupload,
            mileage,
        } => format!(
            "LOCATION_V3 {} {} acc={} mode={upload_mode:?} reupload={} mileage={mileage}",
            gps(g),
            lbs(l),
            u8::from(*acc),
            u8::from(*reupload)
        ),
        Packet::Heartbeat {
            terminal: t,
            voltage_level,
            gsm_level,
            alarm,
            language,
        } => format!(
            "HEARTBEAT {} voltage={voltage_level} gsm={gsm_level} alarm={alarm:?} lang={language}",
            terminal(t)
        ),
        Packet::Alarm {
            gps: g,
            lbs: l,
            terminal: t,
            voltage_level,
            gsm_level,
            alarm,
            ..
        }
        | Packet::AlarmAlt {
            gps: g,
            lbs: l,
            terminal: t,
            voltage_level,
            gsm_level,
            alarm,
            ..
        } => format!(
            "ALARM code={alarm:?} {} {} {} voltage={voltage_level} gsm={gsm_level}",
            gps(g),
            lbs(l),
            terminal(t)
        ),
        Packet::CommandReply {
            server_flag,
            text,
            language,
        } => format!("REPLY flag={server_flag:#010x} lang={language} text={text:?}"),
        Packet::CommandReplyEncoded {
            server_flag,
            encoding,
            text,
        } => format!("REPLY flag={server_flag:#010x} encoding={encoding} text={text:?}"),
        Packet::AddressQuery {
            gps: g,
            phone,
            alarm,
            ..
        } => format!("ADDRESS_QUERY phone={phone:?} alarm={alarm:?} {}", gps(g)),
        Packet::InfoTransfer(InfoTransfer::ExternalVoltage { volts }) => {
            format!("INFO external_voltage={volts:.2}V")
        }
        Packet::InfoTransfer(InfoTransfer::Iccid { imei, imsi, iccid }) => {
            format!("INFO imei={imei} imsi={imsi} iccid={iccid}")
        }
        Packet::InfoTransfer(InfoTransfer::Other { subtype, data }) => {
            format!("INFO subtype={subtype:#04x} len={}", data.len())
        }
        Packet::Unknown { proto, content } => {
            format!("UNKNOWN proto={proto:#04x} len={}", content.len())
        }
    }
}

/// Summary of a server → device frame given its wire bytes, e.g. `ACK proto=0x01 serial=2`.
pub fn describe_outbound(raw: &[u8]) -> String {
    let frame = match split_frame(raw) {
        Ok(Some((frame, _))) => frame,
        Ok(None) => return "INCOMPLETE".into(),
        Err(e) => return format!("INVALID {e}"),
    };
    match ServerPacket::decode(&frame) {
        Ok(ServerPacket::Ack { proto, content }) => match content.first() {
            Some(sub) => format!(
                "ACK proto={proto:#04x} subtype={sub:#04x} serial={}",
                frame.serial
            ),
            None => format!("ACK proto={proto:#04x} serial={}", frame.serial),
        },
        Ok(ServerPacket::Command { server_flag, text }) => {
            format!(
                "COMMAND flag={server_flag:#010x} serial={} text={text:?}",
                frame.serial
            )
        }
        Ok(ServerPacket::AddressReply {
            server_flag,
            address,
            phone,
        }) => format!("ADDRESS_REPLY flag={server_flag:#010x} phone={phone:?} address={address:?}"),
        Ok(ServerPacket::Unknown { proto, content }) => {
            format!("OUT proto={proto:#04x} len={}", content.len())
        }
        Err(e) => format!("OUT proto={:#04x} undecodable: {e}", frame.proto),
    }
}

/// Uppercase hex without separators.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02X}");
            s
        })
}
