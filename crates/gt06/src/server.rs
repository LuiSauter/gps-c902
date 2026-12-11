//! Server → device packets: ACKs, `0x80` commands and the `0x97` address reply.

use crate::error::{DecodeError, EncodeError};
use crate::frame::Frame;
use crate::packet::{PHONE_LEN, read_command_text, read_phone, write_command_text, write_phone};
use crate::proto;

/// Longest command text that fits a short `0x80` frame (LEN = 10 + text ≤ 255).
pub const MAX_COMMAND_TEXT: usize = 245;

const ADDRESS_PREFIX: &[u8] = b"ADDRESS&&";
const SEPARATOR: &[u8] = b"&&";
const TERMINATOR: &[u8] = b"##";

/// A server → device packet, as the device (or the simulator) sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerPacket {
    /// Acknowledgement echoing the device's protocol number. `content` is empty for short
    /// ACKs and holds the subtype for `0x94` ACKs.
    Ack {
        /// Protocol number acknowledged.
        proto: u8,
        /// Content (0 or 1 byte).
        content: Vec<u8>,
    },
    /// `0x80` command.
    Command {
        /// Opaque flag the device echoes in its `0x15` reply.
        server_flag: u32,
        /// SMS-compatible command text.
        text: String,
    },
    /// `0x97` English address reply (**UNVERIFIED** Concox layout, see [`address_reply_en`]).
    AddressReply {
        /// Server flag.
        server_flag: u32,
        /// Address text.
        address: String,
        /// Phone number the reply is for.
        phone: String,
    },
    /// Anything else, raw.
    Unknown {
        /// Protocol number.
        proto: u8,
        /// Content.
        content: Vec<u8>,
    },
}

impl ServerPacket {
    /// Decodes a frame received from the server.
    pub fn decode(frame: &Frame) -> Result<Self, DecodeError> {
        let p = frame.proto;
        let c = frame.content.as_slice();
        match p {
            proto::COMMAND => {
                // Some servers append a 2-byte language word; accept and ignore it.
                let cmd_len = usize::from(c.first().copied().unwrap_or_default());
                let tail = if c.len() == 1 + cmd_len + 2 { 2 } else { 0 };
                let (server_flag, text, _) = read_command_text(p, c, tail)?;
                Ok(ServerPacket::Command {
                    server_flag,
                    text: String::from_utf8_lossy(text).into_owned(),
                })
            }
            proto::ADDRESS_REPLY_EN => {
                let (server_flag, text, _) = read_command_text(p, c, 0)?;
                let field = |field| DecodeError::Field { proto: p, field };
                let body = text
                    .strip_prefix(ADDRESS_PREFIX)
                    .ok_or(field("ADDRESS&& prefix"))?
                    .strip_suffix(TERMINATOR)
                    .ok_or(field("## terminator"))?;
                let split = body
                    .len()
                    .checked_sub(PHONE_LEN + SEPARATOR.len())
                    .ok_or(field("phone"))?;
                let (address, rest) = body.split_at_checked(split).ok_or(field("phone"))?;
                let phone = rest.strip_prefix(SEPARATOR).ok_or(field("&& separator"))?;
                Ok(ServerPacket::AddressReply {
                    server_flag,
                    address: String::from_utf8_lossy(address).into_owned(),
                    phone: read_phone(phone),
                })
            }
            _ if c.len() <= 1 => Ok(ServerPacket::Ack {
                proto: p,
                content: c.to_vec(),
            }),
            _ => Ok(ServerPacket::Unknown {
                proto: p,
                content: c.to_vec(),
            }),
        }
    }
}

/// Short ACK `78 78 05 <proto> <serial> <crc> 0D 0A` for login, heartbeat and alarm.
///
/// `ack(0x01, 2)` = `78 78 05 01 00 02 EB 47 0D 0A` (appendix).
pub fn ack(proto: u8, serial: u16) -> Vec<u8> {
    Frame::new(proto, Vec::new(), serial)
        .encode()
        .unwrap_or_default()
}

/// Extended ACK for `79 79` packets. The appendix ACK of an ICCID report is
/// `79 79 00 06 94 0A 00 0C E9 22 0D 0A`: LEN `00 06`, protocol `0x94`, the **subtype**
/// `0x0A` as content, then the device serial. Hence the extra `subtype` argument.
pub fn ack_extended(proto: u8, subtype: u8, serial: u16) -> Vec<u8> {
    Frame {
        extended: true,
        proto,
        content: vec![subtype],
        serial,
    }
    .encode()
    .unwrap_or_default()
}

/// `0x80` command frame: `cmdLen(1) = 4 + text length`, server flag (4), ASCII text.
/// No language word, matching every appendix example.
pub fn command(server_flag: u32, text: &str, serial: u16) -> Result<Vec<u8>, EncodeError> {
    if text.len() > MAX_COMMAND_TEXT {
        return Err(EncodeError::TooLong {
            field: "command text",
            max: MAX_COMMAND_TEXT,
            actual: text.len(),
        });
    }
    let mut content = Vec::with_capacity(5 + text.len());
    write_command_text(&mut content, server_flag, text.as_bytes())?;
    Frame::new(proto::COMMAND, content, serial).encode()
}

/// `0x97` English address reply to a `0x1A` query.
///
/// **UNVERIFIED** (pending field test T1): Concox layout, content =
/// `cmdLen(1) + server flag(4) + "ADDRESS&&" + address + "&&" + phone(21, NUL-padded) + "##"`.
pub fn address_reply_en(
    server_flag: u32,
    address: &str,
    phone: &str,
    serial: u16,
) -> Result<Vec<u8>, EncodeError> {
    let mut text = Vec::with_capacity(ADDRESS_PREFIX.len() + address.len() + 25);
    text.extend_from_slice(ADDRESS_PREFIX);
    text.extend_from_slice(address.as_bytes());
    text.extend_from_slice(SEPARATOR);
    write_phone(&mut text, phone)?;
    text.extend_from_slice(TERMINATOR);
    let mut content = Vec::with_capacity(5 + text.len());
    write_command_text(&mut content, server_flag, &text)?;
    Frame::new(proto::ADDRESS_REPLY_EN, content, serial).encode()
}
