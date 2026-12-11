//! Error types. Every failure is a value; nothing in this crate panics on input.

/// A framing error. The caller drops [`FrameError::skip`] bytes and tries again.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// Bytes before the next `78 78` / `79 79` start marker.
    #[error("{skip} garbage byte(s) before a start marker")]
    Garbage {
        /// Bytes to drop.
        skip: usize,
    },
    /// LEN is too small to hold a packet, or larger than [`crate::MAX_EXTENDED_LEN`].
    #[error("invalid packet length {len}")]
    BadLength {
        /// Bytes to drop (1: only the first start byte, to resynchronize).
        skip: usize,
        /// The LEN value read.
        len: usize,
    },
    /// The bytes where LEN says the frame ends are not `0D 0A`.
    #[error("missing 0D 0A stop bits")]
    BadStop {
        /// Bytes to drop (1: only the first start byte, to resynchronize).
        skip: usize,
    },
    /// Well-delimited frame whose CRC does not match; the protocol says to discard it.
    #[error("CRC mismatch: frame carries {actual:#06x}, computed {expected:#06x}")]
    BadCrc {
        /// Bytes to drop (the whole frame).
        skip: usize,
        /// CRC computed over LEN..SERIAL.
        expected: u16,
        /// CRC carried by the frame.
        actual: u16,
    },
}

impl FrameError {
    /// Number of bytes the caller must drop before calling the splitter again (always ≥ 1).
    pub fn skip(&self) -> usize {
        match self {
            FrameError::Garbage { skip }
            | FrameError::BadLength { skip, .. }
            | FrameError::BadStop { skip }
            | FrameError::BadCrc { skip, .. } => *skip,
        }
    }
}

/// The content of a valid frame does not match its protocol's layout.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    /// Content length differs from the layout of the protocol number.
    #[error("protocol {proto:#04x}: content is {actual} bytes, expected {expected}")]
    Length {
        /// Protocol number.
        proto: u8,
        /// Expected content length.
        expected: usize,
        /// Actual content length.
        actual: usize,
    },
    /// The command length byte (`0x15`, `0x80`, `0x97`) disagrees with the content.
    #[error("protocol {proto:#04x}: command length {cmd_len} does not fit {actual} content bytes")]
    CommandLength {
        /// Protocol number.
        proto: u8,
        /// The command length byte.
        cmd_len: usize,
        /// Content length.
        actual: usize,
    },
    /// Invalid IMEI in a login packet.
    #[error(transparent)]
    Imei(#[from] ImeiError),
    /// A field has a value its layout does not allow.
    #[error("protocol {proto:#04x}: invalid {field}")]
    Field {
        /// Protocol number.
        proto: u8,
        /// Field name.
        field: &'static str,
    },
}

/// A value cannot be represented on the wire.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    /// A field or the whole frame is too long.
    #[error("{field} is {actual} bytes, maximum {max}")]
    TooLong {
        /// Field name.
        field: &'static str,
        /// Maximum allowed.
        max: usize,
        /// Actual size.
        actual: usize,
    },
    /// A field value is out of its wire range.
    #[error("invalid {field}: {reason}")]
    Invalid {
        /// Field name.
        field: &'static str,
        /// Why.
        reason: &'static str,
    },
}

/// An IMEI is not 15 decimal digits (or its BCD form is not 16 digits with a leading 0).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid IMEI: {reason}")]
pub struct ImeiError {
    /// Why.
    pub reason: &'static str,
}

/// A calendar date/time out of range.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid date/time: {reason}")]
pub struct DateTimeError {
    /// Why.
    pub reason: &'static str,
}

/// A typed command has an invalid argument.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    /// Numeric argument outside the range the device accepts.
    #[error("{field} = {value} is outside {min}..={max}")]
    OutOfRange {
        /// Argument name.
        field: &'static str,
        /// Minimum.
        min: u32,
        /// Maximum.
        max: u32,
        /// Given value.
        value: u32,
    },
    /// Text argument is empty, too long, or contains forbidden characters (`,` `#`, controls).
    #[error("invalid {field}: {reason}")]
    Invalid {
        /// Argument name.
        field: &'static str,
        /// Why.
        reason: &'static str,
    },
    /// Wrong number of list items.
    #[error("{field}: {actual} item(s), expected {min}..={max}")]
    Count {
        /// Argument name.
        field: &'static str,
        /// Minimum.
        min: usize,
        /// Maximum.
        max: usize,
        /// Given count.
        actual: usize,
    },
    /// The command text does not fit a `0x80` frame.
    #[error(transparent)]
    Encode(#[from] EncodeError),
}
