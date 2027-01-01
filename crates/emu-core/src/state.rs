//! Little-endian binary codec shared by the save-state formats.
//!
//! Every state starts with a four-byte magic and a little-endian `u32`
//! version, followed by fields written through [`Writer`]. [`Reader`] performs
//! bounds checks on every field so a truncated or malformed state returns an
//! error instead of panicking. The wire format is unchanged by this module:
//! lengths are `u32`-prefixed and fixed-size fields carry no prefix.

/// Append-only little-endian byte writer.
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Writer { buf: Vec::new() }
    }

    /// The bytes written so far.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    /// Consume the writer and return the finished state.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Append raw bytes with no length prefix.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }

    /// Append a `u32` byte length followed by the bytes.
    pub fn bytes(&mut self, bytes: &[u8]) {
        self.u32(bytes.len() as u32);
        self.raw(bytes);
    }

    /// Append a length-prefixed UTF-8 string.
    pub fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
}

impl Default for Writer {
    fn default() -> Self {
        Self::new()
    }
}

/// Bounds-checked reader matching [`Writer`].
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    /// Read exactly `n` raw bytes.
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "save state length overflow".to_string())?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "save state truncated".to_string())?;
        self.pos = end;
        Ok(slice)
    }

    pub fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }

    pub fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Read exactly `N` raw bytes (no length prefix).
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let b = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(b);
        Ok(a)
    }

    /// Read a `u32` byte length followed by that many bytes.
    pub fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let n = self.u32()? as usize;
        if n > self.data.len() - self.pos {
            return Err("save state length prefix exceeds remaining data".to_string());
        }
        Ok(self.take(n)?.to_vec())
    }

    pub fn str(&mut self) -> Result<String, String> {
        String::from_utf8(self.bytes()?).map_err(|_| "invalid UTF-8 in save state".to_string())
    }

    /// Error if unread bytes remain.
    pub fn finish(&self) -> Result<(), String> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(format!(
                "save state has {} trailing bytes",
                self.data.len() - self.pos
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_field_kind() {
        let mut w = Writer::new();
        w.raw(b"MAG!");
        w.u32(7);
        w.u8(0xAB);
        w.u16(0x1234);
        w.u32(0xDEAD_BEEF);
        w.u64(0x0123_4567_89AB_CDEF);
        w.bool(true);
        w.bytes(&[1, 2, 3]);
        w.str("hello");
        w.raw(&[9, 8]);

        let mut r = Reader::new(w.as_bytes());
        assert_eq!(r.take(4).unwrap(), b"MAG!");
        assert_eq!(r.u32().unwrap(), 7);
        assert_eq!(r.u8().unwrap(), 0xAB);
        assert_eq!(r.u16().unwrap(), 0x1234);
        assert_eq!(r.u32().unwrap(), 0xDEAD_BEEF);
        assert_eq!(r.u64().unwrap(), 0x0123_4567_89AB_CDEF);
        assert!(r.bool().unwrap());
        assert_eq!(r.bytes().unwrap(), [1, 2, 3]);
        assert_eq!(r.str().unwrap(), "hello");
        assert_eq!(r.array::<2>().unwrap(), [9, 8]);
        r.finish().unwrap();
    }

    #[test]
    fn rejects_truncated_and_trailing_data() {
        let mut w = Writer::new();
        w.u32(42);
        let mut r = Reader::new(&w.as_bytes()[..3]);
        assert!(r.u32().is_err());
        let mut r = Reader::new(w.as_bytes());
        assert_eq!(r.u32().unwrap(), 42);
        assert!(r.finish().is_ok());
        let mut r = Reader::new(&[0u8; 5]);
        assert_eq!(r.u8().unwrap(), 0);
        assert!(r.finish().is_err());
    }

    #[test]
    fn rejects_a_length_prefix_past_the_end() {
        let mut w = Writer::new();
        w.u32(10);
        let mut r = Reader::new(w.as_bytes());
        assert!(r.bytes().is_err());
    }
}
