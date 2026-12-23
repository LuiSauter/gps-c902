//! Typed device commands (`docs/c902-device.md` §4 plus the GPRS-only commands).
//!
//! [`Command::to_text`] validates the arguments and returns the exact SMS-compatible text
//! the device expects; [`Command::encode`] wraps it in a `0x80` frame. Free-text arguments
//! may not contain `,` or `#` (they would inject extra arguments or commands).
//! Every command still needs confirmation on the real firmware (plan task T1).

use std::net::Ipv4Addr;

use crate::error::CommandError;
use crate::server::{MAX_COMMAND_TEXT, command};

/// Alarm delivery mode `M` in `SENALM`, `POWERALM`, `ACCALM`, `ACCOFFALM`, `SOSALM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlarmMode {
    /// `0`: GPRS only.
    Gprs,
    /// `1`: GPRS + SMS to the center numbers.
    GprsSms,
    /// `2`: GPRS + SMS + phone call.
    GprsSmsCall,
}

impl AlarmMode {
    fn digit(self) -> u8 {
        match self {
            AlarmMode::Gprs => 0,
            AlarmMode::GprsSms => 1,
            AlarmMode::GprsSmsCall => 2,
        }
    }
}

/// East or west of UTC for `GMT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hemisphere {
    /// `E`.
    East,
    /// `W` (Bolivia: `GMT,W,4,0#`).
    West,
}

/// Protocol-level settings set with `SZCS#KEY=V` and read with `CXCS#KEY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamKey {
    /// `GT06SEL`: 1 = V3 location packet `0x22`.
    Gt06Sel,
    /// `GT06ICCID`: ICCID report (`0x94/0x0A`).
    Gt06Iccid,
    /// `GT06IEXVOL`: external voltage report (`0x94/0x00`).
    Gt06IexVol,
    /// `GT06METER`: V3 odometer unit.
    Gt06Meter,
}

impl ParamKey {
    /// Key as sent to the device.
    pub fn as_str(&self) -> &'static str {
        match self {
            ParamKey::Gt06Sel => "GT06SEL",
            ParamKey::Gt06Iccid => "GT06ICCID",
            ParamKey::Gt06IexVol => "GT06IEXVOL",
            ParamKey::Gt06Meter => "GT06METER",
        }
    }
}

/// `POWERALM,ON,M,T1,T2#` arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PowerAlarm {
    /// Delivery mode.
    pub mode: AlarmMode,
    /// T1, detection time in seconds (1..=3600; the manual gives no range, verify in T1).
    pub detect_secs: u16,
    /// T2, minimum charge time in seconds (1..=3600).
    pub min_charge_secs: u16,
}

/// A device command.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Command {
    /// `APN,<apn>,,#` (empty username and password).
    Apn {
        /// Operator APN.
        apn: String,
    },
    /// `SERVER,1,<domain>,<port>,0#`.
    ServerDomain {
        /// Host name.
        domain: String,
        /// TCP port.
        port: u16,
    },
    /// `SERVER,0,<ip>,<port>,0#`.
    ServerIp {
        /// IPv4 address.
        ip: Ipv4Addr,
        /// TCP port.
        port: u16,
    },
    /// `SERVER#`: query server, port and APN.
    QueryServer,
    /// `STATUS#`.
    Status,
    /// `VERSION#`.
    Version,
    /// `PARAM#`.
    Param,
    /// `WHERE#`: Google Maps link.
    Where,
    /// `RESET#`: reboot.
    Reset,
    /// `RELAY,1#` cut / `RELAY,0#` restore (SMS form).
    Relay {
        /// `true` cuts fuel/power.
        on: bool,
    },
    /// `DYD,<password>#`: cut fuel/power over GPRS.
    FuelCut {
        /// Command password (default `000000`).
        password: String,
    },
    /// `HFYD,<password>#`: restore fuel/power over GPRS.
    FuelRestore {
        /// Command password.
        password: String,
    },
    /// `DWXX,<password>#`: position query over GPRS.
    PositionQuery {
        /// Command password.
        password: String,
    },
    /// `CENTER,A,n1[,n2[,n3]]#`: set 1..=3 center numbers.
    CenterAdd {
        /// Phone numbers (digits, optional leading `+`).
        numbers: Vec<String>,
    },
    /// `CENTER,D#`.
    CenterDelete,
    /// `CENTER#`.
    CenterQuery,
    /// `TIMER,T1,T2#`: report interval with ACC on (5..=60 s) and off (5..=1800 s).
    Timer {
        /// T1.
        acc_on_secs: u16,
        /// T2.
        acc_off_secs: u16,
    },
    /// `SENALM,ON,M#` / `SENALM,OFF#` (vibration).
    VibrationAlarm(Option<AlarmMode>),
    /// `POWERALM,ON,M,T1,T2#` / `POWERALM,OFF#`.
    PowerAlarm(Option<PowerAlarm>),
    /// `ACCALM,ON,M#` / `ACCALM,OFF#`.
    AccOnAlarm(Option<AlarmMode>),
    /// `ACCOFFALM,ON,M#` / `ACCOFFALM,OFF#`.
    AccOffAlarm(Option<AlarmMode>),
    /// `SOSALM,ON,M#` / `SOSALM,OFF#`.
    SosAlarm(Option<AlarmMode>),
    /// `GMT,<E|W>,<hours>,<minutes>#` (SMS time zone).
    Gmt {
        /// East or west of UTC.
        hemisphere: Hemisphere,
        /// 0..=12.
        hours: u8,
        /// 0, 15, 30 or 45.
        minutes: u8,
    },
    /// `JAMMER,ON#` / `JAMMER,OFF#` (cuts fuel on detection).
    Jammer {
        /// Enable.
        on: bool,
    },
    /// `monitor#`: listening mode.
    Monitor,
    /// `tracker#`: back to tracking mode.
    Tracker,
    /// `SZCS#<KEY>=<value>` (no trailing `#`, as in the appendix).
    SetParam {
        /// Setting.
        key: ParamKey,
        /// Value.
        value: u32,
    },
    /// `CXCS#<KEY>`.
    QueryParam(ParamKey),
    /// Raw text sent as is (printable ASCII; operator-only in the platform).
    Raw(String),
}

fn range(field: &'static str, value: u32, min: u32, max: u32) -> Result<u32, CommandError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(CommandError::OutOfRange {
            field,
            min,
            max,
            value,
        })
    }
}

fn invalid(field: &'static str, reason: &'static str) -> CommandError {
    CommandError::Invalid { field, reason }
}

/// Free-text argument: 1..=max printable ASCII characters, no spaces, `,` or `#`.
fn arg<'a>(field: &'static str, s: &'a str, max: usize) -> Result<&'a str, CommandError> {
    if s.is_empty() {
        return Err(invalid(field, "empty"));
    }
    if s.len() > max {
        return Err(invalid(field, "too long"));
    }
    if s.contains([',', '#']) {
        return Err(invalid(field, "contains ',' or '#'"));
    }
    if !s.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid(field, "only printable ASCII without spaces"));
    }
    Ok(s)
}

fn password(s: &str) -> Result<&str, CommandError> {
    let s = arg("password", s, 16)?;
    if s.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(s)
    } else {
        Err(invalid("password", "letters and digits only"))
    }
}

fn phone(s: &str) -> Result<&str, CommandError> {
    let s = arg("phone", s, 20)?;
    let digits = s.strip_prefix('+').unwrap_or(s);
    if digits.len() >= 3 && digits.bytes().all(|b| b.is_ascii_digit()) {
        Ok(s)
    } else {
        Err(invalid("phone", "digits with an optional leading '+'"))
    }
}

fn domain(s: &str) -> Result<&str, CommandError> {
    let s = arg("domain", s, 100)?;
    if s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        Ok(s)
    } else {
        Err(invalid("domain", "letters, digits, '.' and '-' only"))
    }
}

fn port(p: u16) -> Result<u16, CommandError> {
    range("port", u32::from(p), 1, 65_535).map(|_| p)
}

fn toggle(name: &str, mode: Option<AlarmMode>) -> String {
    match mode {
        Some(m) => format!("{name},ON,{}#", m.digit()),
        None => format!("{name},OFF#"),
    }
}

impl Command {
    /// Validated device text, e.g. `DYD,000000#`.
    pub fn to_text(&self) -> Result<String, CommandError> {
        Ok(match self {
            Command::Apn { apn } => format!("APN,{},,#", arg("apn", apn, 64)?),
            Command::ServerDomain { domain: d, port: p } => {
                format!("SERVER,1,{},{},0#", domain(d)?, port(*p)?)
            }
            Command::ServerIp { ip, port: p } => format!("SERVER,0,{ip},{},0#", port(*p)?),
            Command::QueryServer => "SERVER#".into(),
            Command::Status => "STATUS#".into(),
            Command::Version => "VERSION#".into(),
            Command::Param => "PARAM#".into(),
            Command::Where => "WHERE#".into(),
            Command::Reset => "RESET#".into(),
            Command::Relay { on } => format!("RELAY,{}#", u8::from(*on)),
            Command::FuelCut { password: pw } => format!("DYD,{}#", password(pw)?),
            Command::FuelRestore { password: pw } => format!("HFYD,{}#", password(pw)?),
            Command::PositionQuery { password: pw } => format!("DWXX,{}#", password(pw)?),
            Command::CenterAdd { numbers } => {
                if numbers.is_empty() || numbers.len() > 3 {
                    return Err(CommandError::Count {
                        field: "center numbers",
                        min: 1,
                        max: 3,
                        actual: numbers.len(),
                    });
                }
                let list = numbers
                    .iter()
                    .map(|n| phone(n))
                    .collect::<Result<Vec<_>, _>>()?;
                format!("CENTER,A,{}#", list.join(","))
            }
            Command::CenterDelete => "CENTER,D#".into(),
            Command::CenterQuery => "CENTER#".into(),
            Command::Timer {
                acc_on_secs,
                acc_off_secs,
            } => format!(
                "TIMER,{},{}#",
                range("acc_on_secs", u32::from(*acc_on_secs), 5, 60)?,
                range("acc_off_secs", u32::from(*acc_off_secs), 5, 1800)?
            ),
            Command::VibrationAlarm(m) => toggle("SENALM", *m),
            Command::PowerAlarm(Some(pa)) => format!(
                "POWERALM,ON,{},{},{}#",
                pa.mode.digit(),
                range("detect_secs", u32::from(pa.detect_secs), 1, 3600)?,
                range("min_charge_secs", u32::from(pa.min_charge_secs), 1, 3600)?
            ),
            Command::PowerAlarm(None) => "POWERALM,OFF#".into(),
            Command::AccOnAlarm(m) => toggle("ACCALM", *m),
            Command::AccOffAlarm(m) => toggle("ACCOFFALM", *m),
            Command::SosAlarm(m) => toggle("SOSALM", *m),
            Command::Gmt {
                hemisphere,
                hours,
                minutes,
            } => {
                let h = range("hours", u32::from(*hours), 0, 12)?;
                if ![0, 15, 30, 45].contains(minutes) {
                    return Err(invalid("minutes", "must be 0, 15, 30 or 45"));
                }
                let ew = match hemisphere {
                    Hemisphere::East => 'E',
                    Hemisphere::West => 'W',
                };
                format!("GMT,{ew},{h},{minutes}#")
            }
            Command::Jammer { on } => format!("JAMMER,{}#", if *on { "ON" } else { "OFF" }),
            Command::Monitor => "monitor#".into(),
            Command::Tracker => "tracker#".into(),
            Command::SetParam { key, value } => format!("SZCS#{}={value}", key.as_str()),
            Command::QueryParam(key) => format!("CXCS#{}", key.as_str()),
            Command::Raw(text) => {
                if text.is_empty() {
                    return Err(invalid("raw", "empty"));
                }
                if text.len() > MAX_COMMAND_TEXT {
                    return Err(invalid("raw", "too long for a 0x80 frame"));
                }
                if !text.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) {
                    return Err(invalid("raw", "only printable ASCII"));
                }
                text.clone()
            }
        })
    }

    /// The `0x80` frame carrying this command.
    pub fn encode(&self, server_flag: u32, serial: u16) -> Result<Vec<u8>, CommandError> {
        Ok(command(server_flag, &self.to_text()?, serial)?)
    }
}
