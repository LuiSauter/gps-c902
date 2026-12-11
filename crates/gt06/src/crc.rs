//! CRC-16/X-25, called "CRC-ITU" in the vendor document.

use crc::{CRC_16_IBM_SDLC, Crc};

const X25: Crc<u16> = Crc::<u16>::new(&CRC_16_IBM_SDLC);

/// CRC-16/X-25 of `data`. In a frame it covers LEN through SERIAL, inclusive.
pub fn crc16(data: &[u8]) -> u16 {
    X25.checksum(data)
}
