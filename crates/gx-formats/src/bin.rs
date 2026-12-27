//! Big-endian, bounds-checked byte cursors. GameCube data is big-endian.

use crate::{Error, Result};

/// Cursor over a byte slice. Every read names the field it is reading so
/// errors point at the structure, not just an offset.
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn seek(&mut self, pos: usize) -> Result<()> {
        if pos > self.data.len() {
            return Err(Error::OutOfBounds {
                what: "seek",
                offset: pos,
                len: 0,
                size: self.data.len(),
            });
        }
        self.pos = pos;
        Ok(())
    }

    /// Advance to the next multiple of `alignment`, which must be a power of
    /// two. Zero, a non-power-of-two, or an overflow is rejected.
    pub fn align(&mut self, alignment: usize) -> Result<()> {
        if !alignment.is_power_of_two() {
            return Err(Error::Coli(format!("invalid alignment {alignment}")));
        }
        let pos = self
            .pos
            .checked_next_multiple_of(alignment)
            .ok_or(Error::OutOfBounds {
                what: "align",
                offset: self.pos,
                len: alignment,
                size: self.data.len(),
            })?;
        self.seek(pos)
    }

    pub fn bytes(&mut self, what: &'static str, len: usize) -> Result<&'a [u8]> {
        let size = self.data.len();
        let end =
            self.pos
                .checked_add(len)
                .filter(|&end| end <= size)
                .ok_or(Error::OutOfBounds {
                    what,
                    offset: self.pos,
                    len,
                    size,
                })?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub fn array<const N: usize>(&mut self, what: &'static str) -> Result<[u8; N]> {
        Ok(self.bytes(what, N)?.try_into().expect("length checked"))
    }

    pub fn u8(&mut self, what: &'static str) -> Result<u8> {
        Ok(self.array::<1>(what)?[0])
    }

    pub fn u16(&mut self, what: &'static str) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array(what)?))
    }

    pub fn u32(&mut self, what: &'static str) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array(what)?))
    }

    pub fn f32(&mut self, what: &'static str) -> Result<f32> {
        Ok(f32::from_be_bytes(self.array(what)?))
    }

    pub fn i8(&mut self, what: &'static str) -> Result<i8> {
        Ok(self.u8(what)? as i8)
    }

    pub fn i16(&mut self, what: &'static str) -> Result<i16> {
        Ok(self.u16(what)? as i16)
    }
    pub fn i32(&mut self, what: &'static str) -> Result<i32> {
        Ok(self.u32(what)? as i32)
    }
    pub fn f64(&mut self, what: &'static str) -> Result<f64> {
        Ok(f64::from_be_bytes(self.array(what)?))
    }
}

/// Growable big-endian output buffer.
#[derive(Default)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pos(&self) -> usize {
        self.buf.len()
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Zero-pad up to the next multiple of `alignment`, which must be a power
    /// of two. Zero, a non-power-of-two, or an overflow is rejected.
    pub fn align(&mut self, alignment: usize) -> Result<()> {
        if !alignment.is_power_of_two() {
            return Err(Error::Coli(format!("invalid alignment {alignment}")));
        }
        let end = self
            .pos()
            .checked_next_multiple_of(alignment)
            .ok_or_else(|| Error::Coli("writer position overflow".into()))?;
        self.buf.resize(end, 0);
        Ok(())
    }

    pub fn reserve(&mut self, len: usize) -> Result<usize> {
        let at = self.pos();
        let end = at
            .checked_add(len)
            .ok_or_else(|| Error::Coli("writer reservation overflow".into()))?;
        self.buf
            .try_reserve(len)
            .map_err(|e| Error::Coli(format!("writer reservation failed: {e}")))?;
        self.buf.resize(end, 0);
        Ok(at)
    }

    pub fn patch_u32(&mut self, at: usize, value: u32) -> Result<()> {
        let end = at
            .checked_add(4)
            .ok_or_else(|| Error::Coli("patch position overflow".into()))?;
        if end > self.buf.len() {
            return Err(Error::OutOfBounds {
                what: "patch_u32",
                offset: at,
                len: 4,
                size: self.buf.len(),
            });
        }
        self.buf[at..end].copy_from_slice(&value.to_be_bytes());
        Ok(())
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn u16(&mut self, v: u16) {
        self.bytes(&v.to_be_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.bytes(&v.to_be_bytes());
    }

    pub fn f32(&mut self, v: f32) {
        self.bytes(&v.to_be_bytes());
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

#[cfg(test)]
mod tests {
    use crate::Error;
    use crate::bin::{Reader, Writer};

    #[test]
    fn reads_big_endian_values_in_order() {
        let data = [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x45, 0x61, 0x00, 0x00,
        ];
        let mut r = Reader::new(&data);
        assert_eq!(r.u8("a").unwrap(), 0x01);
        assert_eq!(r.u16("b").unwrap(), 0x0203);
        assert_eq!(r.u32("c").unwrap(), 0x0405_0607);
        assert_eq!(r.f32("d").unwrap(), 3600.0);
        assert_eq!(r.pos(), 11);
    }

    #[test]
    fn out_of_bounds_is_an_error_naming_the_field() {
        let data = [0u8; 3];
        let mut r = Reader::at(&data, 1);
        match r.u32("track_nodes") {
            Err(Error::OutOfBounds {
                what,
                offset,
                len,
                size,
            }) => {
                assert_eq!((what, offset, len, size), ("track_nodes", 1, 4, 3));
            }
            other => panic!("expected OutOfBounds, got {other:?}"),
        }
    }

    #[test]
    fn huge_length_does_not_overflow() {
        let data = [0u8; 4];
        let mut r = Reader::at(&data, 2);
        assert!(r.bytes("x", usize::MAX).is_err());
    }

    #[test]
    fn writer_reserve_reports_overflow_and_patches() {
        let mut w = Writer::new();
        assert!(w.reserve(usize::MAX).is_err());
        let at = w.reserve(4).unwrap();
        assert_eq!(at, 0);
        w.patch_u32(at, 0x1234_5678).unwrap();
        assert_eq!(w.into_inner(), 0x1234_5678u32.to_be_bytes());
    }

    #[test]
    fn writer_round_trips_including_nan_bits() {
        let mut w = Writer::new();
        w.u8(0xAB);
        w.u16(0x1234);
        w.u32(0xDEAD_BEEF);
        w.f32(f32::from_bits(0x7F80_0001));
        w.bytes(&[9, 8]);
        assert_eq!(w.pos(), 13);
        let buf = w.into_inner();
        let mut r = Reader::new(&buf);
        assert_eq!(r.u8("a").unwrap(), 0xAB);
        assert_eq!(r.u16("b").unwrap(), 0x1234);
        assert_eq!(r.u32("c").unwrap(), 0xDEAD_BEEF);
        assert_eq!(r.f32("d").unwrap().to_bits(), 0x7F80_0001);
        assert_eq!(r.bytes("e", 2).unwrap(), &[9, 8]);
    }
}
