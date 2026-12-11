//! Bounds-checked big-endian reader and BCD helpers (internal).

/// Cursor over a byte slice; every read is checked and returns `None` past the end.
pub(crate) struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        Reader { buf, pos: 0 }
    }

    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.buf.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(s)
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_be_bytes(b.try_into().ok()?))
    }

    pub(crate) fn u24(&mut self) -> Option<u32> {
        let b = self.take(3)?;
        let mut w = [0u8; 4];
        w.get_mut(1..)?.copy_from_slice(b);
        Some(u32::from_be_bytes(w))
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_be_bytes(b.try_into().ok()?))
    }

    pub(crate) fn rest(&mut self) -> &'a [u8] {
        let s = self.buf.get(self.pos..).unwrap_or_default();
        self.pos = self.buf.len();
        s
    }
}

/// Packed BCD/hex nibbles as an uppercase string (`0x89 0x86 0x04 0xD4` → `"898604D4"`).
pub(crate) fn nibbles_to_string(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        for n in [b >> 4, b & 0x0F] {
            s.push(char::from(HEX.get(usize::from(n)).copied().unwrap_or(b'0')));
        }
    }
    s
}

/// Packs hex digits into `n` bytes, left-padding with `0`. `None` if a character is not a
/// hex digit or the string does not fit.
pub(crate) fn string_to_nibbles(s: &str, n: usize) -> Option<Vec<u8>> {
    if s.len() > n * 2 {
        return None;
    }
    let mut digits = vec![0u8; n * 2 - s.len()];
    for c in s.chars() {
        digits.push(u8::try_from(c.to_digit(16)?).ok()?);
    }
    Some(
        digits
            .chunks(2)
            .map(|p| (p.first().copied().unwrap_or(0) << 4) | p.get(1).copied().unwrap_or(0))
            .collect(),
    )
}
