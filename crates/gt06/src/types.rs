//! Field types shared by several packets.

use std::fmt;

use crate::error::{DateTimeError, EncodeError, ImeiError};
use crate::wire::{Reader, nibbles_to_string};

/// Device date/time, always **UTC** on the wire (`YY MM DD hh mm ss`, year = 2000 + YY).
///
/// Decoding keeps the raw values without calendar validation (devices without a fix may
/// send odd dates); [`DateTime::new`] and [`DateTime::is_valid`] check them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    /// Full year (2000..=2255 on the wire).
    pub year: u16,
    /// 1..=12.
    pub month: u8,
    /// 1..=31.
    pub day: u8,
    /// 0..=23.
    pub hour: u8,
    /// 0..=59.
    pub minute: u8,
    /// 0..=59.
    pub second: u8,
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

impl DateTime {
    /// A validated date/time (years 2000..=2255, the range the wire can carry).
    pub fn new(
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Result<Self, DateTimeError> {
        let dt = DateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
        };
        if !(2000..=2255).contains(&year) {
            return Err(DateTimeError {
                reason: "year outside 2000..=2255",
            });
        }
        if dt.is_valid() {
            Ok(dt)
        } else {
            Err(DateTimeError {
                reason: "field out of range",
            })
        }
    }

    /// `true` if the fields form a real calendar date and time.
    pub fn is_valid(&self) -> bool {
        (1..=12).contains(&self.month)
            && self.day >= 1
            && self.day <= days_in_month(self.year, self.month)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }

    /// From Unix seconds (UTC).
    pub fn from_unix(secs: i64) -> Result<Self, DateTimeError> {
        let days = secs.div_euclid(86_400);
        let sod = secs.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        let err = DateTimeError {
            reason: "year outside 2000..=2255",
        };
        let year = u16::try_from(y).map_err(|_| err.clone())?;
        DateTime::new(
            year,
            m as u8,
            d as u8,
            (sod / 3600) as u8,
            (sod % 3600 / 60) as u8,
            (sod % 60) as u8,
        )
    }

    /// Unix seconds (UTC). Meaningful only when [`is_valid`](Self::is_valid).
    pub fn to_unix(&self) -> i64 {
        days_from_civil(
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        ) * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Option<Self> {
        Some(DateTime {
            year: 2000 + u16::from(r.u8()?),
            month: r.u8()?,
            day: r.u8()?,
            hour: r.u8()?,
            minute: r.u8()?,
            second: r.u8()?,
        })
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        let yy = self
            .year
            .checked_sub(2000)
            .and_then(|y| u8::try_from(y).ok())
            .ok_or(EncodeError::Invalid {
                field: "datetime",
                reason: "year outside 2000..=2255",
            })?;
        out.extend_from_slice(&[
            yy,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
        ]);
        Ok(())
    }
}

impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// A 15-digit IMEI. On the wire: 8 bytes BCD with a leading `0` nibble.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Imei(String);

impl Imei {
    /// Validates 15 decimal digits.
    pub fn new(digits: &str) -> Result<Self, ImeiError> {
        if digits.len() != 15 {
            return Err(ImeiError {
                reason: "must be 15 digits",
            });
        }
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ImeiError {
                reason: "must be decimal digits",
            });
        }
        Ok(Imei(digits.to_string()))
    }

    /// From 8 BCD bytes (`03 53 41 35 32 15 03 62` → `353413532150362`).
    pub fn from_bcd(bytes: &[u8]) -> Result<Self, ImeiError> {
        if bytes.len() != 8 {
            return Err(ImeiError {
                reason: "BCD form must be 8 bytes",
            });
        }
        let s = nibbles_to_string(bytes);
        let Some(rest) = s.strip_prefix('0') else {
            return Err(ImeiError {
                reason: "16 significant digits",
            });
        };
        Imei::new(rest)
    }

    /// 8 BCD bytes with a leading `0` nibble.
    pub fn to_bcd(&self) -> [u8; 8] {
        let mut out = [0u8; 8];
        let digits = std::iter::once(0u8).chain(self.0.bytes().map(|b| b - b'0'));
        let digits: Vec<u8> = digits.collect();
        for (o, pair) in out.iter_mut().zip(digits.chunks(2)) {
            *o = (pair.first().copied().unwrap_or(0) << 4) | pair.get(1).copied().unwrap_or(0);
        }
        out
    }

    /// The 15 digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Imei {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Wire units per degree for latitude and longitude.
const UNITS_PER_DEGREE: f64 = 1_800_000.0;

/// The GPS block shared by `0x12`, `0x22`, `0x16` and `0x1A` (18 bytes on the wire).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpsInfo {
    /// UTC fix time.
    pub datetime: DateTime,
    /// GPS information length (high nibble of the info byte; usually 12).
    pub gps_info_len: u8,
    /// Satellites in use (low nibble).
    pub satellites: u8,
    /// Degrees; negative south (bit 10 "north" clear).
    pub latitude: f64,
    /// Degrees; negative west (bit 11 set).
    pub longitude: f64,
    /// km/h, 0..=255.
    pub speed_kmh: u8,
    /// Degrees clockwise from north (bits 0..=9).
    pub course: u16,
    /// GPS fix valid (bit 12).
    pub fixed: bool,
    /// Differential positioning (bit 13); real-time otherwise.
    pub differential: bool,
}

const BIT_DIFFERENTIAL: u16 = 1 << 13;
const BIT_FIXED: u16 = 1 << 12;
const BIT_WEST: u16 = 1 << 11;
const BIT_NORTH: u16 = 1 << 10;
const COURSE_MASK: u16 = 0x03FF;

fn coordinate_to_wire(field: &'static str, v: f64) -> Result<u32, EncodeError> {
    let raw = (v.abs() * UNITS_PER_DEGREE).round();
    if !raw.is_finite() || raw > f64::from(u32::MAX) {
        return Err(EncodeError::Invalid {
            field,
            reason: "not representable",
        });
    }
    Ok(raw as u32)
}

impl GpsInfo {
    /// Wire size.
    pub(crate) const LEN: usize = 18;

    pub(crate) fn read(r: &mut Reader<'_>) -> Option<Self> {
        let datetime = DateTime::read(r)?;
        let info = r.u8()?;
        let lat = f64::from(r.u32()?) / UNITS_PER_DEGREE;
        let lon = f64::from(r.u32()?) / UNITS_PER_DEGREE;
        let speed_kmh = r.u8()?;
        let cs = r.u16()?;
        Some(GpsInfo {
            datetime,
            gps_info_len: info >> 4,
            satellites: info & 0x0F,
            latitude: if cs & BIT_NORTH != 0 { lat } else { -lat },
            longitude: if cs & BIT_WEST != 0 { -lon } else { lon },
            speed_kmh,
            course: cs & COURSE_MASK,
            fixed: cs & BIT_FIXED != 0,
            differential: cs & BIT_DIFFERENTIAL != 0,
        })
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        if self.gps_info_len > 0x0F || self.satellites > 0x0F {
            return Err(EncodeError::Invalid {
                field: "gps info",
                reason: "length and satellites must each fit 4 bits",
            });
        }
        if self.course > COURSE_MASK {
            return Err(EncodeError::Invalid {
                field: "course",
                reason: "must fit 10 bits",
            });
        }
        self.datetime.write(out)?;
        out.push((self.gps_info_len << 4) | self.satellites);
        out.extend_from_slice(&coordinate_to_wire("latitude", self.latitude)?.to_be_bytes());
        out.extend_from_slice(&coordinate_to_wire("longitude", self.longitude)?.to_be_bytes());
        out.push(self.speed_kmh);
        let mut cs = self.course;
        if self.differential {
            cs |= BIT_DIFFERENTIAL;
        }
        if self.fixed {
            cs |= BIT_FIXED;
        }
        if self.longitude.is_sign_negative() {
            cs |= BIT_WEST;
        }
        if !self.latitude.is_sign_negative() {
            cs |= BIT_NORTH;
        }
        out.extend_from_slice(&cs.to_be_bytes());
        Ok(())
    }
}

/// Serving cell (8 bytes on the wire). Bolivia: MCC 736.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Lbs {
    /// Mobile country code.
    pub mcc: u16,
    /// Mobile network code.
    pub mnc: u8,
    /// Location area code.
    pub lac: u16,
    /// Cell ID (24 bits).
    pub cell_id: u32,
}

impl Lbs {
    pub(crate) const LEN: usize = 8;

    pub(crate) fn read(r: &mut Reader<'_>) -> Option<Self> {
        Some(Lbs {
            mcc: r.u16()?,
            mnc: r.u8()?,
            lac: r.u16()?,
            cell_id: r.u24()?,
        })
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        if self.cell_id > 0x00FF_FFFF {
            return Err(EncodeError::Invalid {
                field: "cell_id",
                reason: "must fit 24 bits",
            });
        }
        out.extend_from_slice(&self.mcc.to_be_bytes());
        out.push(self.mnc);
        out.extend_from_slice(&self.lac.to_be_bytes());
        out.extend_from_slice(self.cell_id.to_be_bytes().get(1..).unwrap_or_default());
        Ok(())
    }
}

/// Alarm kind in terminal-info bits 5..=3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TerminalAlarm {
    /// `000`.
    Normal,
    /// `001` vibration.
    Shock,
    /// `010` external power cut.
    PowerCut,
    /// `011` low battery.
    LowBattery,
    /// `100` SOS.
    Sos,
    /// Undocumented 3-bit value (5..=7).
    Other(u8),
}

impl TerminalAlarm {
    fn from_bits(bits: u8) -> Self {
        match bits & 0x07 {
            0 => TerminalAlarm::Normal,
            1 => TerminalAlarm::Shock,
            2 => TerminalAlarm::PowerCut,
            3 => TerminalAlarm::LowBattery,
            4 => TerminalAlarm::Sos,
            n => TerminalAlarm::Other(n),
        }
    }

    fn bits(self) -> u8 {
        match self {
            TerminalAlarm::Normal => 0,
            TerminalAlarm::Shock => 1,
            TerminalAlarm::PowerCut => 2,
            TerminalAlarm::LowBattery => 3,
            TerminalAlarm::Sos => 4,
            TerminalAlarm::Other(n) => n & 0x07,
        }
    }
}

/// Terminal information byte (heartbeat and alarm packets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TerminalInfo {
    /// Bit 7: fuel/power cut active (relay engaged).
    pub fuel_cut: bool,
    /// Bit 6: GPS tracking on.
    pub gps_tracking: bool,
    /// Bits 5..=3.
    pub alarm: TerminalAlarm,
    /// Bit 2: charging (external power present).
    pub charging: bool,
    /// Bit 1: ACC (ignition) high.
    pub acc: bool,
    /// Bit 0: armed (activated).
    pub armed: bool,
}

impl TerminalInfo {
    /// Decodes the byte.
    pub fn from_byte(b: u8) -> Self {
        TerminalInfo {
            fuel_cut: b & 0x80 != 0,
            gps_tracking: b & 0x40 != 0,
            alarm: TerminalAlarm::from_bits(b >> 3),
            charging: b & 0x04 != 0,
            acc: b & 0x02 != 0,
            armed: b & 0x01 != 0,
        }
    }

    /// Encodes the byte.
    pub fn to_byte(&self) -> u8 {
        (u8::from(self.fuel_cut) << 7)
            | (u8::from(self.gps_tracking) << 6)
            | (self.alarm.bits() << 3)
            | (u8::from(self.charging) << 2)
            | (u8::from(self.acc) << 1)
            | u8::from(self.armed)
    }
}

/// Alarm code (first byte of Alarm/Language), per `docs/c902-device.md` §5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlarmCode {
    /// 0x00.
    Normal,
    /// 0x01 SOS button.
    Sos,
    /// 0x02 external power cut.
    PowerCut,
    /// 0x03 vibration.
    Shock,
    /// 0x04 geofence in.
    FenceIn,
    /// 0x05 geofence out.
    FenceOut,
    /// 0x06 overspeed.
    Overspeed,
    /// 0x09 out of fence.
    OutOfFence,
    /// 0x0E external (vehicle) low voltage.
    ExternalLowVoltage,
    /// 0x13 device removal (tamper).
    Removal,
    /// 0x14 car door.
    Door,
    /// 0x19 internal battery low.
    BatteryLow,
    /// 0xF0 harsh acceleration.
    HarshAcceleration,
    /// 0xF1 harsh braking.
    HarshBraking,
    /// 0xFE ACC on.
    AccOn,
    /// 0xFF ACC off.
    AccOff,
    /// Any undocumented code.
    Other(u8),
}

impl From<u8> for AlarmCode {
    fn from(b: u8) -> Self {
        match b {
            0x00 => AlarmCode::Normal,
            0x01 => AlarmCode::Sos,
            0x02 => AlarmCode::PowerCut,
            0x03 => AlarmCode::Shock,
            0x04 => AlarmCode::FenceIn,
            0x05 => AlarmCode::FenceOut,
            0x06 => AlarmCode::Overspeed,
            0x09 => AlarmCode::OutOfFence,
            0x0E => AlarmCode::ExternalLowVoltage,
            0x13 => AlarmCode::Removal,
            0x14 => AlarmCode::Door,
            0x19 => AlarmCode::BatteryLow,
            0xF0 => AlarmCode::HarshAcceleration,
            0xF1 => AlarmCode::HarshBraking,
            0xFE => AlarmCode::AccOn,
            0xFF => AlarmCode::AccOff,
            other => AlarmCode::Other(other),
        }
    }
}

impl From<AlarmCode> for u8 {
    fn from(a: AlarmCode) -> u8 {
        match a {
            AlarmCode::Normal => 0x00,
            AlarmCode::Sos => 0x01,
            AlarmCode::PowerCut => 0x02,
            AlarmCode::Shock => 0x03,
            AlarmCode::FenceIn => 0x04,
            AlarmCode::FenceOut => 0x05,
            AlarmCode::Overspeed => 0x06,
            AlarmCode::OutOfFence => 0x09,
            AlarmCode::ExternalLowVoltage => 0x0E,
            AlarmCode::Removal => 0x13,
            AlarmCode::Door => 0x14,
            AlarmCode::BatteryLow => 0x19,
            AlarmCode::HarshAcceleration => 0xF0,
            AlarmCode::HarshBraking => 0xF1,
            AlarmCode::AccOn => 0xFE,
            AlarmCode::AccOff => 0xFF,
            AlarmCode::Other(b) => b,
        }
    }
}

/// Why a V3 (`0x22`) point was uploaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UploadMode {
    /// 0x00 time interval.
    Interval,
    /// 0x01 distance interval.
    Distance,
    /// 0x02 heading change (cornering).
    HeadingChange,
    /// 0x03 ACC change.
    AccChange,
    /// 0x04 last point re-sent when the vehicle becomes static.
    StaticLastPoint,
    /// 0x05 last valid point after network recovery.
    NetworkRecovery,
    /// Undocumented value.
    Other(u8),
}

impl From<u8> for UploadMode {
    fn from(b: u8) -> Self {
        match b {
            0 => UploadMode::Interval,
            1 => UploadMode::Distance,
            2 => UploadMode::HeadingChange,
            3 => UploadMode::AccChange,
            4 => UploadMode::StaticLastPoint,
            5 => UploadMode::NetworkRecovery,
            other => UploadMode::Other(other),
        }
    }
}

impl From<UploadMode> for u8 {
    fn from(m: UploadMode) -> u8 {
        match m {
            UploadMode::Interval => 0,
            UploadMode::Distance => 1,
            UploadMode::HeadingChange => 2,
            UploadMode::AccChange => 3,
            UploadMode::StaticLastPoint => 4,
            UploadMode::NetworkRecovery => 5,
            UploadMode::Other(b) => b,
        }
    }
}
