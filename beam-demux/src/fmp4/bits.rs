//! Bit-level reading and writing, for codec headers that are not byte aligned.

/// Reads big-endian bit fields. Every read past the end is `None`.
pub(super) struct BitReader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> BitReader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    /// The next `count` bits, at most 32.
    pub(super) fn read(&mut self, count: usize) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            let byte = self.bytes.get(self.position / 8)?;
            let bit = byte >> (7 - self.position % 8) & 1;
            value = value << 1 | u32::from(bit);
            self.position += 1;
        }
        Some(value)
    }

    pub(super) fn flag(&mut self) -> Option<bool> {
        self.read(1).map(|bit| bit == 1)
    }
}

/// Packs `(value, width)` fields into bytes, padding the last with zeros.
pub(super) fn pack_bits(fields: &[(u32, usize)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut position = 0;
    for &(value, width) in fields {
        for shift in (0..width).rev() {
            if position % 8 == 0 {
                out.push(0);
            }
            let bit = (value >> shift & 1) as u8;
            if let Some(last) = out.last_mut() {
                *last |= bit << (7 - position % 8);
            }
            position += 1;
        }
    }
    out
}

/// The checksum a FLAC frame ends in: polynomial 0x8005, from zero.
pub(super) fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte) << 8, |crc, _| {
            let shifted = crc << 1;
            if crc & 0x8000 == 0 {
                shifted
            } else {
                shifted ^ 0x8005
            }
        })
    })
}
