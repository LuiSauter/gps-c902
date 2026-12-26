//! Typed device → server packets: decoding from a [`Frame`] and encoding back to bytes.

use crate::error::{DecodeError, EncodeError};
use crate::frame::Frame;
use crate::proto;
use crate::types::{AlarmCode, GpsInfo, Imei, Lbs, TerminalInfo, UploadMode};
use crate::wire::{Reader, nibbles_to_string, string_to_nibbles};

/// Phone number field width in `0x1A` / `0x97`.
pub(crate) const PHONE_LEN: usize = 21;

/// `0x94` information transfer (sent in extended `79 79` frames).
#[derive(Debug, Clone, PartialEq)]
pub enum InfoTransfer {
    /// Subtype `0x00`: vehicle (external) voltage, wire value u16 / 100.
    ExternalVoltage {
        /// Volts, e.g. 12.20.
        volts: f64,
    },
    /// Subtype `0x0A`: identifiers as uppercase hex-digit strings from BCD. IMEI and IMSI
    /// (8 bytes each) drop one leading `0` padding nibble; ICCID (10 bytes) keeps all 20
    /// nibbles, which may include hex digits such as `D` or a trailing `F`.
    Iccid {
        /// IMEI digits.
        imei: String,
        /// IMSI digits.
        imsi: String,
        /// ICCID nibbles.
        iccid: String,
    },
    /// Any other subtype, raw.
    Other {
        /// Subtype byte.
        subtype: u8,
        /// Bytes after the subtype.
        data: Vec<u8>,
    },
}

const SUBTYPE_EXTERNAL_VOLTAGE: u8 = 0x00;
const SUBTYPE_ICCID: u8 = 0x0A;

/// `0x21` encoding byte: ASCII text.
pub const REPLY_ENCODING_ASCII: u8 = 0x01;
/// `0x21` encoding byte: UTF-16BE text.
pub const REPLY_ENCODING_UTF16_BE: u8 = 0x02;

/// Server flag (4) + encoding (1): the minimum `0x21` content.
const ENCODED_REPLY_HEADER: usize = 5;

/// Decodes `0x21` text bytes. UTF-16BE decodes lossy (an odd trailing byte becomes
/// U+FFFD); ASCII and unknown encodings decode as UTF-8, lossy. Never fails.
fn decode_reply_text(encoding: u8, bytes: &[u8]) -> String {
    if encoding == REPLY_ENCODING_UTF16_BE {
        let chunks = bytes.chunks_exact(2);
        let odd = !chunks.remainder().is_empty();
        let units: Vec<u16> = chunks
            .map(|c| {
                u16::from_be_bytes([
                    c.first().copied().unwrap_or_default(),
                    c.get(1).copied().unwrap_or_default(),
                ])
            })
            .collect();
        let mut text = String::from_utf16_lossy(&units);
        if odd {
            text.push(char::REPLACEMENT_CHARACTER);
        }
        text
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// Encodes `0x21` text: UTF-16BE for [`REPLY_ENCODING_UTF16_BE`], UTF-8 otherwise.
fn encode_reply_text(out: &mut Vec<u8>, encoding: u8, text: &str) {
    if encoding == REPLY_ENCODING_UTF16_BE {
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
    } else {
        out.extend_from_slice(text.as_bytes());
    }
}

/// A device → server packet.
#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    /// `0x01` login. LEN `0x0D` carries only the IMEI; newer firmwares send LEN `0x11`
    /// with a type id and a timezone/language word.
    Login {
        /// Terminal IMEI.
        imei: Imei,
        /// Model/type identification (long login only).
        type_id: Option<u16>,
        /// Timezone/language word (long login only), kept raw.
        timezone_language: Option<u16>,
    },
    /// `0x12` GPS + LBS location.
    Location {
        /// GPS block.
        gps: GpsInfo,
        /// Serving cell.
        lbs: Lbs,
    },
    /// `0x22` V3 location (after `SZCS#GT06SEL=1`).
    LocationV3 {
        /// GPS block.
        gps: GpsInfo,
        /// Serving cell.
        lbs: Lbs,
        /// Ignition high.
        acc: bool,
        /// Why the point was uploaded.
        upload_mode: UploadMode,
        /// `true` for a buffered point re-uploaded after a coverage gap.
        reupload: bool,
        /// Odometer (unit set by `GT06METER`; km by default).
        mileage: u32,
    },
    /// `0x13` heartbeat / status.
    Heartbeat {
        /// Status bits.
        terminal: TerminalInfo,
        /// Internal battery level 0..=6.
        voltage_level: u8,
        /// GSM signal level 0..=4.
        gsm_level: u8,
        /// Alarm byte of Alarm/Language.
        alarm: AlarmCode,
        /// Language byte (1 Chinese, 2 English).
        language: u8,
    },
    /// `0x16` alarm: location + status + alarm code.
    Alarm {
        /// GPS block.
        gps: GpsInfo,
        /// LBS length byte, kept raw (usually 9: the byte itself + 8 LBS bytes).
        lbs_length: u8,
        /// Serving cell.
        lbs: Lbs,
        /// Status bits.
        terminal: TerminalInfo,
        /// Internal battery level 0..=6.
        voltage_level: u8,
        /// GSM signal level 0..=4.
        gsm_level: u8,
        /// Alarm code.
        alarm: AlarmCode,
        /// Language byte.
        language: u8,
    },
    /// `0x26` alarm sent by the real C902 (seen about every 3 min while driving): the same
    /// content layout and fields as the `0x16` [`Packet::Alarm`].
    AlarmAlt {
        /// GPS block.
        gps: GpsInfo,
        /// LBS length byte, kept raw (the C902 sends 8 with zeroed LBS bytes).
        lbs_length: u8,
        /// Serving cell.
        lbs: Lbs,
        /// Status bits.
        terminal: TerminalInfo,
        /// Internal battery level 0..=6.
        voltage_level: u8,
        /// GSM signal level 0..=4.
        gsm_level: u8,
        /// Alarm code.
        alarm: AlarmCode,
        /// Language byte.
        language: u8,
    },
    /// `0x21` reply to a `0x80` command, as the real C902 sends it (in `79 79` frames):
    /// server flag, encoding byte, text; no cmdLen byte and no language word.
    CommandReplyEncoded {
        /// Server flag echoed from the command.
        server_flag: u32,
        /// Text encoding: [`REPLY_ENCODING_ASCII`] or [`REPLY_ENCODING_UTF16_BE`]; any
        /// other value is kept and its bytes are decoded as UTF-8 (lossy).
        encoding: u8,
        /// Reply text.
        text: String,
    },
    /// `0x15` reply to a `0x80` command.
    CommandReply {
        /// Server flag echoed from the command.
        server_flag: u32,
        /// Reply text (UTF-8, lossy).
        text: String,
        /// Language word (`0x0001` Chinese, `0x0002` English).
        language: u16,
    },
    /// `0x1A` address query by phone number.
    ///
    /// **UNVERIFIED** on the C902 (pending field test T1): layout taken from the Concox
    /// GT06 document (GPS block, 21-byte ASCII phone, alarm/language).
    AddressQuery {
        /// GPS block.
        gps: GpsInfo,
        /// Phone number that asked (NUL/space padding trimmed).
        phone: String,
        /// Alarm byte.
        alarm: AlarmCode,
        /// Language byte.
        language: u8,
    },
    /// `0x94` information transfer.
    InfoTransfer(InfoTransfer),
    /// Any other protocol number, kept verbatim.
    Unknown {
        /// Protocol number.
        proto: u8,
        /// Raw content.
        content: Vec<u8>,
    },
}

fn exact(proto: u8, content: &[u8], expected: usize) -> Result<Reader<'_>, DecodeError> {
    if content.len() == expected {
        Ok(Reader::new(content))
    } else {
        Err(DecodeError::Length {
            proto,
            expected,
            actual: content.len(),
        })
    }
}

/// A reader underrun (unreachable after a length check, but never a panic).
fn truncated(proto: u8) -> DecodeError {
    DecodeError::Field {
        proto,
        field: "content (truncated)",
    }
}

fn trim_padding(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_matches(|c| c == '\0' || c == ' ')
        .to_string()
}

fn strip_one_zero(s: String) -> String {
    match s.strip_prefix('0') {
        Some(rest) => rest.to_string(),
        None => s,
    }
}

impl Packet {
    /// Decodes the content of a validated frame. Unknown protocol numbers become
    /// [`Packet::Unknown`]; a known protocol with a malformed content is an error.
    pub fn decode(frame: &Frame) -> Result<Self, DecodeError> {
        let p = frame.proto;
        let c = frame.content.as_slice();
        let short = || truncated(p);
        match p {
            proto::LOGIN => {
                if c.len() != 8 && c.len() != 12 {
                    return Err(DecodeError::Length {
                        proto: p,
                        expected: 8,
                        actual: c.len(),
                    });
                }
                let mut r = Reader::new(c);
                let imei = Imei::from_bcd(r.take(8).ok_or_else(short)?)?;
                let (type_id, timezone_language) = if c.len() == 12 {
                    (r.u16(), r.u16())
                } else {
                    (None, None)
                };
                Ok(Packet::Login {
                    imei,
                    type_id,
                    timezone_language,
                })
            }
            proto::LOCATION => {
                let mut r = exact(p, c, GpsInfo::LEN + Lbs::LEN)?;
                Ok(Packet::Location {
                    gps: GpsInfo::read(&mut r).ok_or_else(short)?,
                    lbs: Lbs::read(&mut r).ok_or_else(short)?,
                })
            }
            proto::LOCATION_V3 => {
                let mut r = exact(p, c, GpsInfo::LEN + Lbs::LEN + 7)?;
                let gps = GpsInfo::read(&mut r).ok_or_else(short)?;
                let lbs = Lbs::read(&mut r).ok_or_else(short)?;
                let acc = r.u8().ok_or_else(short)? != 0;
                let upload_mode = UploadMode::from(r.u8().ok_or_else(short)?);
                let reupload = r.u8().ok_or_else(short)? != 0;
                let mileage = r.u32().ok_or_else(short)?;
                Ok(Packet::LocationV3 {
                    gps,
                    lbs,
                    acc,
                    upload_mode,
                    reupload,
                    mileage,
                })
            }
            proto::HEARTBEAT => {
                let mut r = exact(p, c, 5)?;
                let mut b = || r.u8().ok_or_else(short);
                Ok(Packet::Heartbeat {
                    terminal: TerminalInfo::from_byte(b()?),
                    voltage_level: b()?,
                    gsm_level: b()?,
                    alarm: AlarmCode::from(b()?),
                    language: b()?,
                })
            }
            proto::ALARM | proto::ALARM_ALT => {
                let mut r = exact(p, c, GpsInfo::LEN + 1 + Lbs::LEN + 5)?;
                let gps = GpsInfo::read(&mut r).ok_or_else(short)?;
                let lbs_length = r.u8().ok_or_else(short)?;
                let lbs = Lbs::read(&mut r).ok_or_else(short)?;
                let mut b = || r.u8().ok_or_else(short);
                let (terminal, voltage_level, gsm_level, alarm, language) = (
                    TerminalInfo::from_byte(b()?),
                    b()?,
                    b()?,
                    AlarmCode::from(b()?),
                    b()?,
                );
                Ok(if p == proto::ALARM {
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
                } else {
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
                })
            }
            proto::COMMAND_REPLY_ENCODED => {
                if c.len() < ENCODED_REPLY_HEADER {
                    return Err(DecodeError::Length {
                        proto: p,
                        expected: ENCODED_REPLY_HEADER,
                        actual: c.len(),
                    });
                }
                let mut r = Reader::new(c);
                let server_flag = r.u32().ok_or_else(short)?;
                let encoding = r.u8().ok_or_else(short)?;
                Ok(Packet::CommandReplyEncoded {
                    server_flag,
                    encoding,
                    text: decode_reply_text(encoding, r.rest()),
                })
            }
            proto::COMMAND_REPLY => {
                let (server_flag, text, mut r) = read_command_text(p, c, 2)?;
                Ok(Packet::CommandReply {
                    server_flag,
                    text: String::from_utf8_lossy(text).into_owned(),
                    language: r.u16().ok_or_else(short)?,
                })
            }
            proto::ADDRESS_QUERY => {
                let mut r = exact(p, c, GpsInfo::LEN + PHONE_LEN + 2)?;
                let gps = GpsInfo::read(&mut r).ok_or_else(short)?;
                let phone = trim_padding(r.take(PHONE_LEN).ok_or_else(short)?);
                Ok(Packet::AddressQuery {
                    gps,
                    phone,
                    alarm: AlarmCode::from(r.u8().ok_or_else(short)?),
                    language: r.u8().ok_or_else(short)?,
                })
            }
            proto::INFO_TRANSFER => {
                let mut r = Reader::new(c);
                let subtype = r.u8().ok_or(DecodeError::Length {
                    proto: p,
                    expected: 1,
                    actual: 0,
                })?;
                let data = r.rest();
                let info = match subtype {
                    SUBTYPE_EXTERNAL_VOLTAGE => {
                        let mut d = exact(p, data, 2).map_err(|_| DecodeError::Length {
                            proto: p,
                            expected: 3,
                            actual: c.len(),
                        })?;
                        InfoTransfer::ExternalVoltage {
                            volts: f64::from(d.u16().ok_or_else(short)?) / 100.0,
                        }
                    }
                    SUBTYPE_ICCID => {
                        let mut d = exact(p, data, 26).map_err(|_| DecodeError::Length {
                            proto: p,
                            expected: 27,
                            actual: c.len(),
                        })?;
                        InfoTransfer::Iccid {
                            imei: strip_one_zero(nibbles_to_string(d.take(8).ok_or_else(short)?)),
                            imsi: strip_one_zero(nibbles_to_string(d.take(8).ok_or_else(short)?)),
                            iccid: nibbles_to_string(d.take(10).ok_or_else(short)?),
                        }
                    }
                    _ => InfoTransfer::Other {
                        subtype,
                        data: data.to_vec(),
                    },
                };
                Ok(Packet::InfoTransfer(info))
            }
            _ => Ok(Packet::Unknown {
                proto: p,
                content: c.to_vec(),
            }),
        }
    }

    /// Protocol number of this packet.
    pub fn proto(&self) -> u8 {
        match self {
            Packet::Login { .. } => proto::LOGIN,
            Packet::Location { .. } => proto::LOCATION,
            Packet::LocationV3 { .. } => proto::LOCATION_V3,
            Packet::Heartbeat { .. } => proto::HEARTBEAT,
            Packet::Alarm { .. } => proto::ALARM,
            Packet::AlarmAlt { .. } => proto::ALARM_ALT,
            Packet::CommandReplyEncoded { .. } => proto::COMMAND_REPLY_ENCODED,
            Packet::CommandReply { .. } => proto::COMMAND_REPLY,
            Packet::AddressQuery { .. } => proto::ADDRESS_QUERY,
            Packet::InfoTransfer(_) => proto::INFO_TRANSFER,
            Packet::Unknown { proto, .. } => *proto,
        }
    }

    /// Information content bytes (without protocol number and serial).
    pub fn content(&self) -> Result<Vec<u8>, EncodeError> {
        let mut out = Vec::with_capacity(48);
        match self {
            Packet::Login {
                imei,
                type_id,
                timezone_language,
            } => {
                out.extend_from_slice(&imei.to_bcd());
                match (type_id, timezone_language) {
                    (Some(t), Some(z)) => {
                        out.extend_from_slice(&t.to_be_bytes());
                        out.extend_from_slice(&z.to_be_bytes());
                    }
                    (None, None) => {}
                    _ => {
                        return Err(EncodeError::Invalid {
                            field: "login",
                            reason: "type_id and timezone_language go together",
                        });
                    }
                }
            }
            Packet::Location { gps, lbs } => {
                gps.write(&mut out)?;
                lbs.write(&mut out)?;
            }
            Packet::LocationV3 {
                gps,
                lbs,
                acc,
                upload_mode,
                reupload,
                mileage,
            } => {
                gps.write(&mut out)?;
                lbs.write(&mut out)?;
                out.push(u8::from(*acc));
                out.push(u8::from(*upload_mode));
                out.push(u8::from(*reupload));
                out.extend_from_slice(&mileage.to_be_bytes());
            }
            Packet::Heartbeat {
                terminal,
                voltage_level,
                gsm_level,
                alarm,
                language,
            } => {
                out.extend_from_slice(&[
                    terminal.to_byte(),
                    *voltage_level,
                    *gsm_level,
                    u8::from(*alarm),
                    *language,
                ]);
            }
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
            | Packet::AlarmAlt {
                gps,
                lbs_length,
                lbs,
                terminal,
                voltage_level,
                gsm_level,
                alarm,
                language,
            } => {
                gps.write(&mut out)?;
                out.push(*lbs_length);
                lbs.write(&mut out)?;
                out.extend_from_slice(&[
                    terminal.to_byte(),
                    *voltage_level,
                    *gsm_level,
                    u8::from(*alarm),
                    *language,
                ]);
            }
            Packet::CommandReply {
                server_flag,
                text,
                language,
            } => {
                write_command_text(&mut out, *server_flag, text.as_bytes())?;
                out.extend_from_slice(&language.to_be_bytes());
            }
            Packet::CommandReplyEncoded {
                server_flag,
                encoding,
                text,
            } => {
                out.extend_from_slice(&server_flag.to_be_bytes());
                out.push(*encoding);
                encode_reply_text(&mut out, *encoding, text);
            }
            Packet::AddressQuery {
                gps,
                phone,
                alarm,
                language,
            } => {
                gps.write(&mut out)?;
                write_phone(&mut out, phone)?;
                out.push(u8::from(*alarm));
                out.push(*language);
            }
            Packet::InfoTransfer(info) => match info {
                InfoTransfer::ExternalVoltage { volts } => {
                    let cv = (volts * 100.0).round();
                    if !(0.0..=f64::from(u16::MAX)).contains(&cv) {
                        return Err(EncodeError::Invalid {
                            field: "volts",
                            reason: "outside 0..=655.35",
                        });
                    }
                    out.push(SUBTYPE_EXTERNAL_VOLTAGE);
                    out.extend_from_slice(&(cv as u16).to_be_bytes());
                }
                InfoTransfer::Iccid { imei, imsi, iccid } => {
                    out.push(SUBTYPE_ICCID);
                    for (field, value, n) in
                        [("imei", imei, 8), ("imsi", imsi, 8), ("iccid", iccid, 10)]
                    {
                        let packed = string_to_nibbles(value, n).ok_or(EncodeError::Invalid {
                            field,
                            reason: "hex digits that fit the BCD field",
                        })?;
                        out.extend_from_slice(&packed);
                    }
                }
                InfoTransfer::Other { subtype, data } => {
                    out.push(*subtype);
                    out.extend_from_slice(data);
                }
            },
            Packet::Unknown { content, .. } => out.extend_from_slice(content),
        }
        Ok(out)
    }

    /// The frame for this packet. `0x94` and `0x21` use an extended `79 79` frame (as the
    /// C902 sends them), as do unknown packets too long for a short frame.
    pub fn to_frame(&self, serial: u16) -> Result<Frame, EncodeError> {
        let content = self.content()?;
        let extended = matches!(
            self,
            Packet::InfoTransfer(_) | Packet::CommandReplyEncoded { .. }
        ) || content.len() + 5 > 255;
        Ok(Frame {
            extended,
            proto: self.proto(),
            content,
            serial,
        })
    }

    /// Full wire bytes (start, LEN, content, serial, CRC, stop bits).
    pub fn encode(&self, serial: u16) -> Result<Vec<u8>, EncodeError> {
        self.to_frame(serial)?.encode()
    }
}

/// Reads `cmdLen(1) + server flag(4) + text(cmdLen - 4)` followed by exactly `tail` bytes
/// (2 for the `0x15` language word). Returns the flag, the text and a reader on the tail.
pub(crate) fn read_command_text(
    p: u8,
    c: &[u8],
    tail: usize,
) -> Result<(u32, &[u8], Reader<'_>), DecodeError> {
    let mut r = Reader::new(c);
    let cmd_len = usize::from(r.u8().ok_or(DecodeError::Length {
        proto: p,
        expected: 5 + tail,
        actual: c.len(),
    })?);
    if cmd_len < 4 || c.len() != 1 + cmd_len + tail {
        return Err(DecodeError::CommandLength {
            proto: p,
            cmd_len,
            actual: c.len(),
        });
    }
    let err = || DecodeError::CommandLength {
        proto: p,
        cmd_len,
        actual: c.len(),
    };
    let flag = r.u32().ok_or_else(err)?;
    let text = r.take(cmd_len - 4).ok_or_else(err)?;
    Ok((flag, text, r))
}

/// Writes `cmdLen(1) + server flag(4) + text`.
pub(crate) fn write_command_text(
    out: &mut Vec<u8>,
    server_flag: u32,
    text: &[u8],
) -> Result<(), EncodeError> {
    let cmd_len = 4 + text.len();
    let cmd_len = u8::try_from(cmd_len).map_err(|_| EncodeError::TooLong {
        field: "command text",
        max: 251,
        actual: text.len(),
    })?;
    out.push(cmd_len);
    out.extend_from_slice(&server_flag.to_be_bytes());
    out.extend_from_slice(text);
    Ok(())
}

/// Writes a phone number as a 21-byte ASCII field padded with NULs.
pub(crate) fn write_phone(out: &mut Vec<u8>, phone: &str) -> Result<(), EncodeError> {
    if phone.len() > PHONE_LEN {
        return Err(EncodeError::TooLong {
            field: "phone",
            max: PHONE_LEN,
            actual: phone.len(),
        });
    }
    if !phone.is_ascii() {
        return Err(EncodeError::Invalid {
            field: "phone",
            reason: "must be ASCII",
        });
    }
    out.extend_from_slice(phone.as_bytes());
    out.resize(out.len() + PHONE_LEN - phone.len(), 0);
    Ok(())
}

/// Decodes a phone field (trims NUL and space padding).
pub(crate) fn read_phone(bytes: &[u8]) -> String {
    trim_padding(bytes)
}
