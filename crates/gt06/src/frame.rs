//! Framing: `78 78 | LEN(1) | PROTO | CONTENT | SERIAL(2) | CRC(2) | 0D 0A` and the
//! extended form `79 79 | LEN(2) | ...`. LEN counts PROTO through CRC (5 + content).

use crate::crc::crc16;
use crate::error::{EncodeError, FrameError};

/// Start marker of a short frame (1-byte LEN).
pub const START_SHORT: [u8; 2] = [0x78, 0x78];
/// Start marker of an extended frame (2-byte LEN).
pub const START_EXTENDED: [u8; 2] = [0x79, 0x79];
/// Stop bits.
pub const STOP: [u8; 2] = [0x0D, 0x0A];
/// Largest LEN accepted in an extended frame. A larger value is treated as corruption, so a
/// false start marker never makes the decoder wait for kilobytes that will not come.
pub const MAX_EXTENDED_LEN: usize = 2048;
/// Smallest LEN: protocol number + serial + CRC.
const MIN_LEN: usize = 5;

/// One validated frame (start, length, CRC and stop bits already checked and stripped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// `true` for `79 79` frames with a 2-byte LEN.
    pub extended: bool,
    /// Protocol number.
    pub proto: u8,
    /// Information content (between the protocol number and the serial).
    pub content: Vec<u8>,
    /// Information serial number.
    pub serial: u16,
}

impl Frame {
    /// A short (`78 78`) frame.
    pub fn new(proto: u8, content: Vec<u8>, serial: u16) -> Self {
        Frame {
            extended: false,
            proto,
            content,
            serial,
        }
    }

    /// Full wire bytes: start, LEN, protocol, content, serial, CRC, stop bits.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let len = MIN_LEN + self.content.len();
        let max = if self.extended {
            MAX_EXTENDED_LEN
        } else {
            usize::from(u8::MAX)
        };
        if len > max {
            return Err(EncodeError::TooLong {
                field: "frame length",
                max,
                actual: len,
            });
        }
        let mut out = Vec::with_capacity(len + 6);
        if self.extended {
            out.extend_from_slice(&START_EXTENDED);
            out.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            out.extend_from_slice(&START_SHORT);
            out.push(len as u8);
        }
        out.push(self.proto);
        out.extend_from_slice(&self.content);
        out.extend_from_slice(&self.serial.to_be_bytes());
        let crc = crc16(out.get(2..).unwrap_or_default());
        out.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&STOP);
        Ok(out)
    }
}

fn be16(buf: &[u8], at: usize) -> Option<u16> {
    let b = buf.get(at..at + 2)?;
    Some(u16::from_be_bytes([*b.first()?, *b.get(1)?]))
}

/// Splits the next frame off the front of `buf`.
///
/// - `Ok(Some((frame, consumed)))`: a valid frame occupying `buf[..consumed]`.
/// - `Ok(None)`: `buf` starts with an incomplete frame (or is empty); read more bytes.
/// - `Err(e)`: drop `e.skip()` bytes and call again. Leading garbage is reported as
///   [`FrameError::Garbage`]; a bad LEN or stop bits drop one byte so the scan resumes at
///   the next start marker; a bad CRC drops the whole (well-delimited) frame.
///
/// Never panics, whatever the input.
pub fn split_frame(buf: &[u8]) -> Result<Option<(Frame, usize)>, FrameError> {
    let start = buf
        .windows(2)
        .position(|w| w == START_SHORT || w == START_EXTENDED);
    let Some(start) = start else {
        // Keep a trailing start byte: it may be the first half of the next marker.
        let keep = usize::from(matches!(buf.last(), Some(0x78 | 0x79)));
        let skip = buf.len() - keep;
        return if skip == 0 {
            Ok(None)
        } else {
            Err(FrameError::Garbage { skip })
        };
    };
    if start > 0 {
        return Err(FrameError::Garbage { skip: start });
    }

    let extended = buf.get(..2) == Some(&START_EXTENDED[..]);
    let hdr = if extended { 4 } else { 3 };
    let len = if extended {
        match be16(buf, 2) {
            Some(l) => usize::from(l),
            None => return Ok(None),
        }
    } else {
        match buf.get(2) {
            Some(l) => usize::from(*l),
            None => return Ok(None),
        }
    };
    if !(MIN_LEN..=MAX_EXTENDED_LEN).contains(&len) {
        return Err(FrameError::BadLength { skip: 1, len });
    }

    let total = hdr + len + 2;
    let Some(frame) = buf.get(..total) else {
        return Ok(None);
    };
    if frame.get(hdr + len..) != Some(&STOP[..]) {
        return Err(FrameError::BadStop { skip: 1 });
    }

    let body = frame.get(2..hdr + len - 2).unwrap_or_default();
    let expected = crc16(body);
    let actual = be16(frame, hdr + len - 2).unwrap_or_default();
    if expected != actual {
        return Err(FrameError::BadCrc {
            skip: total,
            expected,
            actual,
        });
    }

    let proto = frame.get(hdr).copied().unwrap_or_default();
    let content = frame
        .get(hdr + 1..hdr + len - 4)
        .unwrap_or_default()
        .to_vec();
    let serial = be16(frame, hdr + len - 4).unwrap_or_default();
    Ok(Some((
        Frame {
            extended,
            proto,
            content,
            serial,
        },
        total,
    )))
}

/// Buffered streaming splitter: [`push`](Self::push) bytes as they arrive, then call
/// [`next_frame`](Self::next_frame) until it returns `Ok(None)`.
///
/// On `Err`, the offending bytes are already dropped; call `next_frame` again to continue.
/// The server wraps this (or [`split_frame`] directly) in a tokio codec.
#[derive(Debug, Default, Clone)]
pub struct FrameDecoder {
    buf: Vec<u8>,
}

impl FrameDecoder {
    /// An empty decoder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends received bytes.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Next complete frame, `Ok(None)` if more bytes are needed, or the error for the bytes
    /// it just dropped.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, FrameError> {
        match split_frame(&self.buf) {
            Ok(Some((frame, used))) => {
                self.buf.drain(..used);
                Ok(Some(frame))
            }
            Ok(None) => Ok(None),
            Err(e) => {
                let skip = e.skip().min(self.buf.len());
                self.buf.drain(..skip);
                Err(e)
            }
        }
    }

    /// Bytes currently buffered and not yet returned as frames.
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }
}
