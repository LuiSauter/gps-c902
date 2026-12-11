//! Events the gateway hands to its consumer (the server pipeline).

use std::fmt;
use std::net::SocketAddr;
use std::time::SystemTime;

use gt06::Imei;

/// Identifies one TCP session (unique for the life of the process). A device that
/// reconnects gets a new id, which lets the consumer tell a late `Disconnected` of a
/// replaced session from the end of the current one.
pub type SessionId = u64;

/// One event on the gateway output stream.
///
/// All timestamps are wall-clock UTC ([`SystemTime`]). Every inbound frame produces a
/// [`GatewayEvent::Packet`] and every outbound frame a [`GatewayEvent::RawOut`], so the
/// consumer can store all raw traffic (design rule 2).
#[derive(Debug, Clone)]
pub enum GatewayEvent {
    /// A device logged in. Emitted once per session, before any `Packet` of that session
    /// that follows the login, after the [`DeviceDirectory`](crate::DeviceDirectory)
    /// lookup.
    Connected {
        /// Session id.
        session: SessionId,
        /// IMEI from the login packet.
        imei: Imei,
        /// Peer address.
        remote_addr: SocketAddr,
        /// When the login was received.
        at: SystemTime,
        /// `false`: not in the allowlist (quarantine its data).
        known: bool,
    },
    /// A valid frame received from a device (already ACKed if its protocol needs it).
    Packet {
        /// Session IMEI; `None` for frames received before the login.
        imei: Option<Imei>,
        /// Peer address.
        remote_addr: SocketAddr,
        /// When the bytes were read.
        received_at: SystemTime,
        /// Exact wire bytes, start marker to stop bits.
        raw: Vec<u8>,
        /// Protocol number.
        proto: u8,
        /// Device serial number.
        serial: u16,
        /// Decoded packet, or the decode error text (the frame itself was valid).
        packet: Result<gt06::Packet, String>,
    },
    /// A frame the gateway wrote to a device (ACK or command).
    RawOut {
        /// Session IMEI; `None` before the login.
        imei: Option<Imei>,
        /// Peer address.
        remote_addr: SocketAddr,
        /// When the write finished.
        at: SystemTime,
        /// Exact wire bytes.
        raw: Vec<u8>,
    },
    /// A logged-in session ended.
    Disconnected {
        /// Session id (matches its `Connected`).
        session: SessionId,
        /// Session IMEI.
        imei: Imei,
        /// Peer address.
        remote_addr: SocketAddr,
        /// When the session ended.
        at: SystemTime,
        /// Why.
        reason: DisconnectReason,
    },
    /// Bytes that do not form a valid frame (garbage, bad CRC, bad length or stop bits,
    /// oversized frame). They were dropped; the connection stays open.
    FrameError {
        /// Session IMEI, if logged in.
        imei: Option<Imei>,
        /// Peer address.
        remote_addr: SocketAddr,
        /// When the bytes were read.
        at: SystemTime,
        /// The dropped bytes.
        raw: Vec<u8>,
        /// What was wrong.
        error: String,
    },
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisconnectReason {
    /// The device closed the connection.
    PeerClosed,
    /// No byte received within the idle timeout.
    IdleTimeout,
    /// A new login with the same IMEI replaced this session.
    Replaced,
    /// [`GatewayHandle::disconnect`](crate::GatewayHandle::disconnect) was called.
    Kicked,
    /// The gateway is shutting down.
    Shutdown,
    /// The receive buffer exceeded its limit.
    BufferOverflow,
    /// A write to the device did not complete in time.
    WriteTimeout,
    /// Socket error.
    Io(String),
}

impl fmt::Display for DisconnectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DisconnectReason::PeerClosed => f.write_str("peer closed"),
            DisconnectReason::IdleTimeout => f.write_str("idle timeout"),
            DisconnectReason::Replaced => f.write_str("replaced by a new login"),
            DisconnectReason::Kicked => f.write_str("disconnected by the server"),
            DisconnectReason::Shutdown => f.write_str("gateway shutdown"),
            DisconnectReason::BufferOverflow => f.write_str("receive buffer overflow"),
            DisconnectReason::WriteTimeout => f.write_str("write timeout"),
            DisconnectReason::Io(e) => write!(f, "i/o error: {e}"),
        }
    }
}
