use std::io::{self, Read, Write};
pub const CAP_EVENT_EXTENSIONS: u32 = 4;
pub const CAP_RGB_RECT: u32 = 8;
pub const RGB_RECT: u16 = 13;
pub const RGB_PREFIX: usize = 5 * 4;
pub const EVENT_LIMIT: usize = 256;
pub const OPTIONAL_EVENT: u16 = 0x8000;
pub const HEADER: usize = 28;
pub const MAX: usize = 65536;

#[derive(Debug, PartialEq)]
pub struct Frame {
    pub kind: u8,
    pub major: u8,
    pub minor: u16,
    pub seq: u64,
    pub time: u64,
    pub data: Vec<u8>,
}

impl Frame {
    pub fn read(mut r: impl Read) -> io::Result<Option<Self>> {
        let mut h = [0; HEADER];
        match r.read_exact(&mut h[..1]) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            result => result?,
        }
        r.read_exact(&mut h[1..])?;
        let n = u32::from_be_bytes(h[4..8].try_into().unwrap()) as usize;
        if &h[..4] != b"X12\x01" || !(HEADER..=MAX).contains(&n) || h[8] > 3 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid frame header",
            ));
        }
        let mut data = vec![0; n - HEADER];
        r.read_exact(&mut data)?;
        Ok(Some(Self {
            kind: h[8],
            major: h[9],
            minor: u16::from_be_bytes(h[10..12].try_into().unwrap()),
            seq: u64::from_be_bytes(h[12..20].try_into().unwrap()),
            time: u64::from_be_bytes(h[20..28].try_into().unwrap()),
            data,
        }))
    }
    pub fn write(&self, mut w: impl Write) -> io::Result<()> {
        if self.data.len() > MAX - HEADER || self.kind > 3 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        w.write_all(b"X12\x01")?;
        w.write_all(&((HEADER + self.data.len()) as u32).to_be_bytes())?;
        w.write_all(&[self.kind, self.major])?;
        w.write_all(&self.minor.to_be_bytes())?;
        w.write_all(&self.seq.to_be_bytes())?;
        w.write_all(&self.time.to_be_bytes())?;
        w.write_all(&self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SETUP: &[u8] = b"X12\x01\0\0\0\x1c\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0";
    #[test]
    fn truncation() {
        assert_eq!(Frame::read(&[][..]).unwrap(), None);
        for n in 1..SETUP.len() {
            assert_eq!(
                Frame::read(&SETUP[..n]).unwrap_err().kind(),
                io::ErrorKind::UnexpectedEof
            );
        }
        let mut h = SETUP.to_vec();
        h[7] += 1;
        assert_eq!(
            Frame::read(h.as_slice()).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
    #[test]
    fn bounds() {
        for n in [0u32, 27, 65537, u32::MAX] {
            let mut h = SETUP.to_vec();
            h[4..8].copy_from_slice(&n.to_be_bytes());
            assert_eq!(
                Frame::read(h.as_slice()).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }
    #[test]
    fn batched() {
        let bytes = SETUP.repeat(2);
        let mut r = bytes.as_slice();
        let mut out = vec![];
        while let Some(f) = Frame::read(&mut r).unwrap() {
            f.write(&mut out).unwrap();
        }
        assert_eq!(out, bytes);
    }
    #[test]
    fn fragmented() {
        let mut bytes = SETUP.to_vec();
        bytes[7] += 4;
        bytes.extend_from_slice(&[1, 2, 3, 4]);
        for split in 0..=bytes.len() {
            let r = bytes[..split].chain(&bytes[split..]);
            let f = Frame::read(r).unwrap().unwrap();
            assert_eq!(f.data, [1, 2, 3, 4]);
        }
    }
}
