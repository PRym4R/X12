//! Ordered calls and bounded submission of drawing requests.
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
};
use x12_wire::Frame;
mod batch;
pub use batch::DamageRect;
pub use x12_wire::{ARGB8888, XRGB8888};
mod ffi;
#[cfg(unix)]
mod unix;

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Event {
    pub kind: u32,
    pub window: u32,
    pub a: u32,
    pub b: u32,
}

/// Validated values from a draft 0.2 Setup reply for this connection.
#[derive(Clone, Copy, Debug)]
pub struct Setup {
    pub namespace: u32,
    pub version: (u32, u32),
    pub frame_bytes: u32,
    pub image_side: u32,
    pub image_count: u32,
    pub event_bytes: u32,
    pub features: u32,
}

pub struct Client {
    reader: Box<dyn Read>,
    writer: Box<dyn Write>,
    seq: u64,
    events: VecDeque<Event>,
    failed: bool,
    setup: Option<Setup>,
    image: Option<(u32, u32, u32)>,
    batch: batch::Batch,
    partial: Vec<u8>,
    #[cfg(unix)]
    socket: Option<std::os::unix::net::UnixStream>,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    producer: Option<x12_wire::shm::Producer>,
}
fn word(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().unwrap())
}

impl Client {
    /// Physical output width, height, preferred scale numerator and denominator.
    pub fn output_info(&mut self) -> Result<[u32; 4], i32> {
        if self.capabilities().unwrap_or_default() & x12_wire::CAP_SCALE == 0 {
            return Err(1);
        }
        let data = self.call(x12_wire::GET_OUTPUT, &[], 16)?;
        let info = std::array::from_fn(|i| word(&data[4 * i..]));
        if info.contains(&0) || info[2] < info[3] || u64::from(info[2]) > 4 * u64::from(info[3]) {
            self.failed = true;
            return Err(-1);
        }
        Ok(info)
    }

    pub fn present_scaled(
        &mut self,
        window: u32,
        image: u32,
        w: u32,
        h: u32,
        num: u32,
        den: u32,
    ) -> Result<(), i32> {
        if self.capabilities().unwrap_or_default() & x12_wire::CAP_SCALE == 0 {
            return Err(1);
        }
        self.call(
            x12_wire::PRESENT_SCALED,
            &[window, image, w, h, num, den],
            0,
        )
        .map(|_| ())
    }

    /// Sample this connection's surfaces at a physical output coordinate.
    pub fn read_output_pixel(&mut self, x: u32, y: u32) -> Result<u32, i32> {
        if self.capabilities().unwrap_or_default() & x12_wire::CAP_SCALE == 0 {
            return Err(1);
        }
        self.call(x12_wire::READ_OUTPUT, &[x, y, 1, 1], 4)
            .map(|data| word(&data))
    }
    /// Logical width, height, window limit and maximum readback pixels.
    pub fn display_info(&mut self) -> Result<[u32; 4], i32> {
        let reply = self.call(6, &[], 16)?;
        Ok(std::array::from_fn(|i| word(&reply[4 * i..])))
    }

    pub fn open(reader: impl Read + 'static, writer: impl Write + 'static) -> Result<Self, i32> {
        Self::connect(reader, writer, None)
    }
    pub fn open_v02(
        reader: impl Read + 'static,
        writer: impl Write + 'static,
        required: u32,
        optional: u32,
    ) -> Result<Self, i32> {
        Self::connect(reader, writer, Some((required, optional)))
    }
    /// Legacy connections do not negotiate a draft 0.2 profile.
    pub fn setup(&self) -> Option<Setup> {
        self.setup
    }
    pub fn capabilities(&self) -> Option<u32> {
        self.setup.map(|s| s.features)
    }
    fn connect(
        reader: impl Read + 'static,
        writer: impl Write + 'static,
        offer: Option<(u32, u32)>,
    ) -> Result<Self, i32> {
        let mut c = Self {
            reader: Box::new(reader),
            writer: Box::new(writer),
            seq: 0,
            events: VecDeque::new(),
            failed: false,
            setup: None,
            image: None,
            batch: Default::default(),
            partial: Vec::new(),
            #[cfg(unix)]
            socket: None,
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            producer: None,
        };
        if let Some((required, optional)) = offer {
            let reply = c.call(0, &[0, 2, required, optional], 32)?;
            let mut words = reply.chunks_exact(4).map(word);
            let [id, major, minor, max, side, images, event, bits] =
                std::array::from_fn(|_| words.next().unwrap());
            if id == 0
                || (major, minor) != (0, 2)
                || max != x12_wire::MAX as u32
                || side == 0
                || images == 0
                || !(12..=x12_wire::EVENT_LIMIT as u32).contains(&event)
                || (bits & x12_wire::CAP_EVENT_EXTENSIONS == 0 && event != 12)
                || bits & required != required
                || bits & !(required | optional) != 0
            {
                return Err(-1);
            }
            c.setup = Some(Setup {
                namespace: id,
                version: (major, minor),
                frame_bytes: max,
                image_side: side,
                image_count: images,
                event_bytes: event,
                features: bits,
            });
        } else {
            c.call(0, &[], 16)?;
        }
        Ok(c)
    }
    fn read(&mut self) -> Result<Frame, i32> {
        // Keep exactly one incomplete frame. Never consume the next frame
        // from the socket, so poll readiness remains meaningful.
        loop {
            let target = if self.partial.len() < x12_wire::HEADER {
                x12_wire::HEADER
            } else {
                let length = word(&self.partial[4..]) as usize;
                if !(x12_wire::HEADER..=x12_wire::MAX).contains(&length) {
                    return Err(-1);
                }
                length
            };
            let have = self.partial.len();
            if have == target {
                let result = Frame::read(self.partial.as_slice());
                self.partial.clear();
                return result.map_err(|_| -1)?.ok_or(-1);
            }
            self.partial.resize(target, 0);
            match self.reader.read(&mut self.partial[have..]) {
                Ok(0) => return Err(-1),
                Ok(n) => self.partial.truncate(have + n),
                Err(e) => {
                    self.partial.truncate(have);
                    match e.kind() {
                        io::ErrorKind::Interrupted => continue,
                        io::ErrorKind::WouldBlock => {
                            self.failed = false;
                            return Err(-3);
                        }
                        _ => return Err(-1),
                    }
                }
            }
        }
    }
    fn event(&self, f: Frame) -> Result<Option<Event>, i32> {
        if f.major == 2
            && f.kind == 3
            && self.seq != 0
            && f.seq == self.seq
            && self.capabilities().unwrap_or_default()
                & match f.minor {
                    1 => x12_wire::CAP_PRESENT,
                    2 => x12_wire::CAP_HEADLESS_PRESENT,
                    3 | 4 => x12_wire::CAP_KMS_PRESENT,
                    _ => 0,
                }
                != 0
            && f.data.len() == 12
        {
            return Ok(Some(Event {
                kind: 5 + u32::from(f.minor),
                window: word(&f.data),
                a: word(&f.data[4..]),
                b: word(&f.data[8..]),
            }));
        }
        if self.seq == 0
            || f.kind != 3
            || f.major != 1
            || f.seq != self.seq
            || f.data.len() > self.setup.map_or(12, |s| s.event_bytes as usize)
            || self.capabilities().is_some_and(|bits| bits & 2 == 0)
        {
            return Err(-1);
        }
        let extended =
            self.capabilities().unwrap_or_default() & x12_wire::CAP_EVENT_EXTENSIONS != 0;
        if extended && f.minor & x12_wire::OPTIONAL_EVENT != 0 {
            return Ok(None);
        }
        if !matches!(f.minor, 1..=5) || f.data.len() < 12 {
            return Err(-1);
        }
        Ok(Some(Event {
            kind: f.minor as u32,
            window: word(&f.data),
            a: word(&f.data[4..]),
            b: word(&f.data[8..]),
        }))
    }
    pub fn next_event(&mut self) -> Result<Event, i32> {
        if self.failed {
            return Err(-1);
        }
        if let Some(e) = self.events.pop_front() {
            return Ok(e);
        }
        if self.batch.busy() {
            return Err(-2);
        }
        self.failed = true;
        loop {
            let f = self.read()?;
            if let Some(event) = self.event(f)? {
                self.failed = false;
                return Ok(event);
            }
        }
    }
    fn call(&mut self, op: u16, args: &[u32], size: usize) -> Result<Vec<u8>, i32> {
        let data = args.iter().flat_map(|v| v.to_be_bytes()).collect();
        let reply = self.call_bytes(op, data, size)?;
        match (op, args) {
            (2, &[id, w, h]) => self.image = Some((id, w, h)),
            (5, _) => self.image = None,
            _ => {}
        }
        Ok(reply)
    }
    fn call_bytes(&mut self, op: u16, data: Vec<u8>, size: usize) -> Result<Vec<u8>, i32> {
        self.call_transport(op, data, size, None)
    }
    fn call_transport(
        &mut self,
        op: u16,
        data: Vec<u8>,
        size: usize,
        file: Option<&std::fs::File>,
    ) -> Result<Vec<u8>, i32> {
        if self.batch.busy() {
            return Err(-2);
        }
        if self.failed {
            return Err(-1);
        }
        self.failed = true;
        let seq = self.seq.checked_add(1).ok_or(-1)?;
        let req = Frame {
            kind: 0,
            major: 0,
            minor: op,
            seq,
            time: 0,
            data,
        };
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if let Some(file) = file {
            x12_wire::shm::send(self.socket.as_ref().ok_or(-1)?, &req, file).map_err(|_| -1)?;
            return self.reply(seq, op, size);
        }
        req.write(&mut self.writer)
            .and_then(|_| self.writer.flush())
            .map_err(|_| -1)?;
        self.reply(seq, op, size)
    }
    fn reply(&mut self, seq: u64, op: u16, size: usize) -> Result<Vec<u8>, i32> {
        self.failed = true;
        loop {
            let f = self.read()?;
            if f.kind == 3 {
                let Some(event) = self.event(f)? else {
                    continue;
                };
                if self.events.len() >= 256 {
                    return Err(-1);
                }
                self.events.push_back(event);
                continue;
            }
            if f.seq != seq || f.major != 0 || f.minor != op {
                return Err(-1);
            }
            self.seq = seq;
            match f.kind {
                1 if f.data.len() == size => {
                    self.failed = false;
                    return Ok(f.data);
                }
                2 if f.data.len() == 4 && (1..=6).contains(&word(&f.data)) => {
                    self.failed = false;
                    return Err(word(&f.data) as i32);
                }
                _ => return Err(-1),
            }
        }
    }
    fn rgb_strips<'a>(
        &self,
        id: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        pixels: &'a [u8],
    ) -> Result<impl ExactSizeIterator<Item = Vec<u8>> + 'a, i32> {
        if self.failed {
            return Err(-1);
        }
        if self.capabilities().unwrap_or_default() & x12_wire::CAP_RGB_RECT == 0 {
            return Err(1);
        }
        let (_, iw, ih) = self.image.filter(|v| v.0 == id).ok_or(4)?;
        if w == 0 || h == 0 || x >= iw || y >= ih || w > iw - x || h > ih - y {
            return Err(2);
        }
        let stride = (w as usize).checked_mul(3).ok_or(2)?;
        if stride.checked_mul(h as usize) != Some(pixels.len()) {
            return Err(2);
        }
        let rows = (x12_wire::MAX - x12_wire::HEADER - x12_wire::RGB_PREFIX) / stride;
        if rows == 0 {
            return Err(3);
        }
        Ok(pixels
            .chunks(rows * stride)
            .enumerate()
            .map(move |(i, strip)| {
                let mut data = Vec::with_capacity(x12_wire::RGB_PREFIX + strip.len());
                data.extend(
                    [
                        id,
                        x,
                        y + (i * rows) as u32,
                        w,
                        (strip.len() / stride) as u32,
                    ]
                    .into_iter()
                    .flat_map(u32::to_be_bytes),
                );
                data.extend_from_slice(strip);
                data
            }))
    }
    /// Upload B,G,R,X or B,G,R,A rows. Stride is in bytes. Padding is never sent.
    pub fn upload32(
        &mut self,
        id: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        format: u32,
        stride: usize,
        pixels: &[u8],
    ) -> Result<(), i32> {
        // SAFETY: the entire input is a live, initialized slice.
        unsafe {
            self.upload32_raw(
                id,
                x,
                y,
                w,
                h,
                format,
                stride,
                pixels.as_ptr(),
                pixels.len(),
            )
        }
    }

    // The caller guarantees a live allocation and initialized pixel bytes
    // for each row. Padding between those rows need not be initialized.
    unsafe fn upload32_raw(
        &mut self,
        id: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        format: u32,
        stride: usize,
        pixels: *const u8,
        len: usize,
    ) -> Result<(), i32> {
        if self.failed {
            return Err(-1);
        }
        if self.batch.busy() {
            return Err(-2);
        }
        let bits = self.capabilities().unwrap_or_default();
        if bits & x12_wire::CAP_PIXELS32 == 0 {
            return Err(1);
        }
        let (_, iw, ih) = self.image.filter(|im| im.0 == id).ok_or(4)?;
        if !matches!(format, XRGB8888 | ARGB8888)
            || x >= iw
            || y >= ih
            || w == 0
            || h == 0
            || w > iw - x
            || h > ih - y
        {
            return Err(2);
        }
        let width = (w as usize).checked_mul(4).ok_or(2)?;
        let needed = stride
            .checked_mul(h as usize - 1)
            .and_then(|n| n.checked_add(width))
            .ok_or(2)?;
        if stride < width || len < needed || needed > isize::MAX as usize {
            return Err(2);
        }
        let payload = x12_wire::MAX - x12_wire::HEADER - 24;
        let rows = payload / width;
        if rows == 0 {
            return Err(3);
        }
        let prefix = |top, height| {
            [id, x, top, w, height, format]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect::<Vec<_>>()
        };
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if self.socket.is_some()
            && bits & x12_wire::CAP_REUSE_RGB != 0
            && stride == width
            && needed > payload
        {
            // Contiguous pixel rows only, no inter-row padding.
            let src = unsafe { std::slice::from_raw_parts(pixels, needed) };
            if self.producer.as_mut().is_some_and(|p| p.update(src)) {
                return self
                    .call_bytes(x12_wire::REUSE32, prefix(y, h), 0)
                    .map(|_| ());
            }
            if let Ok((producer, file)) = x12_wire::shm::Producer::create(src) {
                match self.call_transport(x12_wire::BIND32, prefix(y, h), 0, Some(&file)) {
                    Ok(_) => {
                        self.producer = Some(producer);
                        return Ok(());
                    }
                    Err(1) => (),
                    Err(e) => return Err(e),
                }
            }
        }
        for first in (0..h as usize).step_by(rows) {
            let count = rows.min(h as usize - first);
            let mut data = prefix(y + first as u32, count as u32);
            data.reserve(count * width);
            for row in first..first + count {
                // The checked final row end bounds every earlier row.
                data.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(pixels.add(row * stride), width)
                });
            }
            if format == XRGB8888 {
                for p in data[24..].chunks_exact_mut(4) {
                    p[3] = 0;
                }
            }
            self.call_bytes(x12_wire::UPLOAD32, data, 0)?;
        }
        Ok(())
    }
    /// Upload tightly packed RGB24 rows. Each strip commits independently.
    pub fn upload_rgb(
        &mut self,
        id: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        pixels: &[u8],
    ) -> Result<(), i32> {
        let strips = self.rgb_strips(id, x, y, w, h, pixels)?;
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if self.socket.is_some()
            && self.capabilities().unwrap_or_default() & x12_wire::CAP_REUSE_RGB != 0
            && pixels.len() > x12_wire::MAX - x12_wire::HEADER - x12_wire::RGB_PREFIX
        {
            if self.failed {
                return Err(-1);
            }
            if self.batch.busy() {
                return Err(-2);
            }
            let prefix = [id, x, y, w, h]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect();
            if self.producer.as_mut().is_some_and(|p| p.update(pixels)) {
                return self.call_bytes(x12_wire::REUSE_RGB, prefix, 0).map(|_| ());
            }
            if let Ok((producer, file)) = x12_wire::shm::Producer::create(pixels) {
                match self.call_transport(x12_wire::BIND_RGB, prefix, 0, Some(&file)) {
                    Ok(_) => {
                        self.producer = Some(producer);
                        return Ok(());
                    }
                    Err(1) => (),
                    Err(e) => return Err(e),
                }
            }
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if self.socket.is_some()
            && self.capabilities().unwrap_or_default() & x12_wire::CAP_SHM_RGB != 0
            && pixels.len() > x12_wire::MAX - x12_wire::HEADER - x12_wire::RGB_PREFIX
        {
            if let Ok(file) = x12_wire::shm::seal(pixels) {
                let prefix = [id, x, y, w, h]
                    .into_iter()
                    .flat_map(u32::to_be_bytes)
                    .collect();
                match self.call_transport(x12_wire::SHM_RGB, prefix, 0, Some(&file)) {
                    Err(1) => (), // Byte-only relay discarded the descriptor.
                    result => return result.map(|_| ()),
                }
            }
        }
        for data in strips {
            self.call_bytes(x12_wire::RGB_RECT, data, 0)?;
        }
        Ok(())
    }
    pub fn bitmap(&mut self, id: u32, bg: u32, fg: u32, rows: &[u32]) -> Result<(), i32> {
        if rows.len() > (x12_wire::MAX - x12_wire::HEADER) / 4 - 3 {
            return Err(2);
        }
        let mut args = vec![id, bg, fg];
        args.extend_from_slice(rows);
        self.call(12, &args, 0).map(|_| ())
    }
    pub fn read_pixel(&mut self, id: u32, x: u32, y: u32) -> Result<u32, i32> {
        self.call(4, &[id, x, y], 4).map(|v| word(&v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stream(bits: u32, limit: u32, frames: &[(u8, u16, u64, usize)]) -> Result<Client, i32> {
        let mut buf = vec![];
        Frame {
            kind: 1,
            major: 0,
            minor: 0,
            seq: 1,
            time: 0,
            data: [1, 0, 2, 65536, 1024, 1, limit, bits]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect(),
        }
        .write(&mut buf)
        .unwrap();
        for &(kind, minor, seq, len) in frames {
            Frame {
                kind,
                major: if kind == 3 { 1 } else { 0 },
                minor,
                seq,
                time: 0,
                data: vec![1; len],
            }
            .write(&mut buf)
            .unwrap();
        }
        Client::open_v02(io::Cursor::new(buf), io::sink(), bits, 0)
    }
    #[test]
    fn kms_feedback_uses_latest_reply_and_original_cookie() {
        let mut bytes = Vec::new();
        for (kind, major, minor, seq, words) in [
            (1, 0, 0, 1, vec![1u32, 0, 2, 65536, 1024, 1, 12, 128]),
            (1, 0, 17, 2, vec![]),
            (3, 2, 1, 2, vec![4, 5, 90]),
            (3, 2, 4, 2, vec![4, 5, 90]),
            (1, 0, 17, 3, vec![]),
            (3, 2, 1, 3, vec![4, 5, 91]),
            (1, 0, 1, 4, vec![]),
            (3, 2, 3, 4, vec![4, 5, 91]),
        ] {
            Frame {
                kind,
                major,
                minor,
                seq,
                time: 0,
                data: words.into_iter().flat_map(u32::to_be_bytes).collect(),
            }
            .write(&mut bytes)
            .unwrap();
        }
        let mut c = Client::open_v02(io::Cursor::new(bytes), io::sink(), 128, 0).unwrap();
        c.queue_present_async(4, 5, 90).unwrap();
        c.queue_present_async(4, 5, 91).unwrap();
        c.queue_sync().unwrap();
        c.flush_batch().unwrap();
        for _ in 0..3 {
            c.next_reply().unwrap();
        }
        for (kind, cookie) in [(6, 90), (9, 90), (6, 91), (8, 91)] {
            let e = c.next_event().unwrap();
            assert_eq!((e.kind, e.window, e.a, e.b), (kind, 4, 5, cookie));
        }
    }
    #[test]
    fn skip_optional_events_in_both_read_paths() {
        let mut frames = vec![(3, 0x8001, 1, 7); 257];
        frames.extend([
            (3, 1, 1, 16),
            (1, 1, 2, 0),
            (3, 0xffff, 2, 0),
            (3, 2, 2, 12),
        ]);
        let mut client = stream(6, 16, &frames).unwrap();
        client.sync().unwrap();
        let event = client.next_event().unwrap();
        assert_eq!(
            (event.kind, event.window, event.a, event.b),
            (1, 0x01010101, 0x01010101, 0x01010101)
        );
        assert_eq!(client.next_event().unwrap().kind, 2);
    }
    #[test]
    fn reject_incompatible_event_streams() {
        for (bits, limit, minor, seq, len) in [
            (6, 16, 6, 1, 12),
            (6, 16, 1, 1, 11),
            (6, 16, 0x8000, 1, 17),
            (6, 16, 0x8001, 0, 1),
            (2, 12, 0x8001, 1, 1),
            (0, 12, 1, 1, 12),
        ] {
            let mut client = stream(bits, limit, &[(3, minor, seq, len), (1, 1, 2, 0)]).unwrap();
            assert!(client.sync().is_err());
            assert!(client.next_event().is_err());
        }
        assert!(stream(6, 257, &[]).is_err());
        assert!(stream(2, 16, &[]).is_err());
    }
    #[test]
    fn preserves_events_during_sync() {
        let mut bytes = vec![];
        for (kind, major, minor, seq, words) in [
            (1, 0, 0, 1, vec![1u32, 65536, 1024, 1]),
            (3, 1, 1, 1, vec![5, 8, 9]),
            (3, 1, 2, 1, vec![5, 57, 1]),
            (1, 0, 1, 2, vec![]),
        ] {
            Frame {
                kind,
                major,
                minor,
                seq,
                time: 0,
                data: words.into_iter().flat_map(u32::to_be_bytes).collect(),
            }
            .write(&mut bytes)
            .unwrap();
        }
        let mut c = Client::open(io::Cursor::new(bytes), io::sink()).unwrap();
        c.sync().unwrap();
        assert_eq!(
            c.next_event().unwrap(),
            Event {
                kind: 1,
                window: 5,
                a: 8,
                b: 9
            }
        );
        assert_eq!(c.next_event().unwrap().a, 57);
        assert!(c.next_event().is_err());
        assert!(c.sync().is_err());
    }
}
