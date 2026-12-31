use std::io::{self, Read, Write};
pub mod layout;
pub mod presentation;
pub mod scale;
pub const CAP_SCALE: u32 = 512;
pub const CAP_DAMAGE: u32 = 1024;
pub const CAP_QUEUE_DEPTH: u32 = 2048;
pub const CAP_LIVE_SCALE: u32 = 4096;
pub const CAP_TEXT: u32 = 8192;
pub const CAP_CLIPBOARD: u32 = 32768;
pub const CAP_DMA_SYSTEM: u32 = 65536;
pub const IMPORT_DMA: u16 = 30;
pub const CAP_PRIME: u32 = 131072;
pub const PRIME_FLIP: u16 = 31;
pub const PRIME_END: u16 = 32;
pub const CAP_PRIME_RELEASE: u32 = 262144;
pub const PRIME_TRACKED: u16 = 33;
pub const CAP_PRIME_ACQUIRE: u32 = 524288;
pub const PRIME_ACQUIRE: u16 = 34;
pub const CAP_PRIME_SYNCOBJ: u32 = 1048576;
pub const PRIME_SYNCOBJ: u16 = 35;
pub const CAP_PRIME_FENCED: u32 = 2097152;
pub const PRIME_FENCED: u16 = 36;
pub const CAP_PRIME_ASYNC: u32 = 4194304;
pub const PRIME_ASYNC: u16 = 37;
pub const CAP_PRIME_RETAINED: u32 = 8388608;
pub const PRIME_REGISTER: u16 = 38;
pub const PRIME_PRESENT: u16 = 39;
pub const PRIME_FORGET: u16 = 40;
pub const CAP_EGL_PRESENT: u32 = 16777216;
pub const EGL_PRESENT: u16 = 41;
pub const PRIME_DONE: u16 = 6;

/// Additional capability bits are explicit so older servers supporting
/// both individual operations never receive a three-descriptor frame.
pub fn prime_caps(op: u16) -> Option<u32> {
    let tracked = CAP_PRIME | CAP_PRIME_RELEASE;
    Some(match op {
        PRIME_FLIP | PRIME_END => CAP_PRIME,
        PRIME_REGISTER | PRIME_PRESENT | PRIME_FORGET => tracked | CAP_PRIME_RETAINED,
        PRIME_TRACKED => tracked,
        PRIME_ASYNC => tracked | CAP_PRIME_ASYNC,
        PRIME_ACQUIRE => tracked | CAP_PRIME_ACQUIRE,
        PRIME_SYNCOBJ => tracked | CAP_PRIME_SYNCOBJ,
        PRIME_FENCED => tracked | CAP_PRIME_ACQUIRE | CAP_PRIME_SYNCOBJ | CAP_PRIME_FENCED,
        _ => return None,
    })
}
pub const PRIME_RELEASE: u16 = 5;
pub const SET_CLIPBOARD: u16 = 28;
pub const GET_CLIPBOARD: u16 = 29;
pub const CLIPBOARD_LIMIT: usize = 16384;

pub fn valid_clipboard(data: &[u8]) -> bool {
    data.len() <= CLIPBOARD_LIMIT && !data.contains(&0) && std::str::from_utf8(data).is_ok()
}

pub const CAP_INPUT_STATE: u32 = 16384;
pub const MASK_STATE: u32 = 128;
pub const KEY_UP: u16 = 6;
pub const LEFT_UP: u16 = 7;
pub const HOVER: u16 = 8;
pub const WHEEL: u16 = 9;
pub const MASK_TEXT: u32 = 64;
pub const SET_QUEUE_DEPTH: u16 = 27;
pub const PRESENT_DAMAGE: u16 = 25;
pub const PRESENT_DAMAGE_ASYNC: u16 = 26;
pub const MAX_RECTS: usize = 64;
pub const GET_OUTPUT: u16 = 21;
pub const PRESENT_SCALED: u16 = 22;
pub const READ_OUTPUT: u16 = 23;
pub const PRESENT_SCALED_ASYNC: u16 = 24;
pub const CAP_PIXELS32: u32 = 256;
pub const UPLOAD32: u16 = 18;
pub const BIND32: u16 = 19;
pub const REUSE32: u16 = 20;
pub const XRGB8888: u32 = 1;
pub const ARGB8888: u32 = 2;
pub const CAP_HEADLESS_PRESENT: u32 = 64;
pub const CAP_KMS_PRESENT: u32 = 128;
pub const CAP_PRESENT: u32 = CAP_HEADLESS_PRESENT | CAP_KMS_PRESENT;
pub const PRESENT_ASYNC: u16 = 17;
pub const CAP_EVENT_EXTENSIONS: u32 = 4;
pub const CAP_SHM_RGB: u32 = 16;
pub const CAP_REUSE_RGB: u32 = 32;
pub const BIND_RGB: u16 = 15;
pub const REUSE_RGB: u16 = 16;
pub const SHM_RGB: u16 = 14;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod shm;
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

#[test]
fn combined_fences_require_independent_negotiation() {
    let legacy = prime_caps(PRIME_ACQUIRE).unwrap() | prime_caps(PRIME_SYNCOBJ).unwrap();
    assert_eq!(legacy & CAP_PRIME_FENCED, 0);
    assert_eq!(prime_caps(36), Some(legacy | CAP_PRIME_FENCED));
    assert_eq!(
        prime_caps(PRIME_TRACKED),
        Some(CAP_PRIME | CAP_PRIME_RELEASE)
    );
}

#[test]
fn retained_scanout_requires_tracked_release_and_opt_in() {
    for op in 38..=40 {
        assert_eq!(
            prime_caps(op),
            Some(CAP_PRIME | CAP_PRIME_RELEASE | CAP_PRIME_RETAINED)
        );
    }
}
