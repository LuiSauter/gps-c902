//! GT06 protocol as spoken by the dimax C902 tracker (Concox GT06 family).
//!
//! This crate is **pure**: bytes in, structs out. It has no I/O, no async runtime and no
//! network code, so the server can wrap [`FrameDecoder`] / [`split_frame`] in a tokio codec
//! and the simulator can reuse the same encoders.
//!
//! Layers:
//! - [`crc16`]: CRC-16/X-25 ("CRC-ITU" in the vendor document) over LEN..SERIAL.
//! - [`Frame`], [`split_frame`], [`FrameDecoder`]: `78 78` (1-byte LEN) and `79 79`
//!   (2-byte LEN) framing with resynchronization after garbage.
//! - [`Packet`]: typed device → server packets (login, positions, heartbeat, alarms
//!   `0x16`/`0x26`, command replies `0x15`/`0x21`, address query, info transfer) with
//!   decoders and encoders.
//! - [`ServerPacket`], [`ack`], [`ack_extended`], [`command`], [`address_reply_en`]:
//!   server → device packets.
//! - [`Command`]: typed, validated SMS/GPRS command texts carried inside `0x80`.
//!
//! Reference: `docs/c902-device.md` §5 (the vendor PDF with errata).
#![warn(missing_docs)]
#![cfg_attr(not(test), warn(clippy::indexing_slicing))]

mod command;
mod crc;
mod error;
mod frame;
mod packet;
mod server;
mod types;
mod wire;

pub use command::{AlarmMode, Command, Hemisphere, ParamKey, PowerAlarm};
pub use crc::crc16;
pub use error::{CommandError, DateTimeError, DecodeError, EncodeError, FrameError, ImeiError};
pub use frame::{
    Frame, FrameDecoder, MAX_EXTENDED_LEN, START_EXTENDED, START_SHORT, STOP, split_frame,
};
pub use packet::{InfoTransfer, Packet, REPLY_ENCODING_ASCII, REPLY_ENCODING_UTF16_BE};
pub use server::{MAX_COMMAND_TEXT, ServerPacket, ack, ack_extended, address_reply_en, command};
pub use types::{AlarmCode, DateTime, GpsInfo, Imei, Lbs, TerminalAlarm, TerminalInfo, UploadMode};

/// Protocol numbers.
pub mod proto {
    /// Login (device → server, must be ACKed within 5 s).
    pub const LOGIN: u8 = 0x01;
    /// GPS + LBS location.
    pub const LOCATION: u8 = 0x12;
    /// Heartbeat / status (must be ACKed within 5 s).
    pub const HEARTBEAT: u8 = 0x13;
    /// Reply to a server command.
    pub const COMMAND_REPLY: u8 = 0x15;
    /// Alarm (location + status + alarm code).
    pub const ALARM: u8 = 0x16;
    /// Command reply as the real C902 sends it: server flag + encoding + text
    /// (`79 79` frames, no language word).
    pub const COMMAND_REPLY_ENCODED: u8 = 0x21;
    /// Alarm as the real C902 sends it: same layout as [`ALARM`] (must be ACKed the same way).
    pub const ALARM_ALT: u8 = 0x26;
    /// Address query by phone number (unverified on the C902).
    pub const ADDRESS_QUERY: u8 = 0x1A;
    /// V3 location (ACC, upload mode, re-upload flag, mileage).
    pub const LOCATION_V3: u8 = 0x22;
    /// Server command carrying an SMS-compatible text.
    pub const COMMAND: u8 = 0x80;
    /// Information transfer (extended `79 79` frames).
    pub const INFO_TRANSFER: u8 = 0x94;
    /// English address reply (unverified Concox layout).
    pub const ADDRESS_REPLY_EN: u8 = 0x97;
}
