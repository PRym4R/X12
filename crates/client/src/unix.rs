use super::{Client, Event};
use std::os::{
    fd::{AsRawFd, RawFd},
    unix::net::UnixStream,
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
impl Client {
    /// Present completed straight-alpha linear ARGB8888 storage at offset zero.
    /// Success releases the buffer after sampling. Abandon it on transport loss.
    pub fn egl_present(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
    ) -> Result<(), i32> {
        if self.socket.is_none()
            || self.capabilities().unwrap_or_default() & x12_wire::CAP_EGL_PRESENT == 0
        {
            return Err(1);
        }
        let data = [window, width, height, pitch]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        self.call_transport(x12_wire::EGL_PRESENT, data, 0, Some(file))
            .map(|_| ())
    }

    fn retained_call(
        &mut self,
        op: u16,
        words: &[u32],
        file: Option<&std::fs::File>,
    ) -> Result<(), i32> {
        let required = x12_wire::prime_caps(op).ok_or(1)?;
        if self.socket.is_none() || self.capabilities().unwrap_or_default() & required != required {
            return Err(1);
        }
        let data = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        self.call_transport(op, data, 0, file).map(|_| ())
    }

    /// Name a native-size linear VirtIO XRGB8888 buffer in this session.
    pub fn prime_register(
        &mut self,
        id: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
    ) -> Result<(), i32> {
        self.retained_call(
            x12_wire::PRIME_REGISTER,
            &[id, width, height, x12_wire::XRGB8888, pitch, 0, 0],
            Some(file),
        )
    }

    /// Submit completed storage. Wait for PRIME_RELEASE before rewriting it.
    pub fn prime_present(&mut self, window: u32, id: u32, cookie: u32) -> Result<(), i32> {
        self.retained_call(x12_wire::PRIME_PRESENT, &[window, id, cookie], None)
    }

    /// Remove the name only. Outstanding releases still apply.
    pub fn prime_forget(&mut self, id: u32) -> Result<(), i32> {
        self.retained_call(x12_wire::PRIME_FORGET, &[id], None)
    }
}

impl Client {
    /// Try tracked scanout for the dimensions of the prepared fallback image.
    /// True means wait for release. False means ordinary Present succeeded.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn present_auto(
        &mut self,
        window: u32,
        image: u32,
        file: &std::fs::File,
        pitch: u32,
        cookie: u32,
    ) -> Result<bool, i32> {
        if cookie == 0 {
            return Err(2);
        }
        let (_, width, height) = self.image.filter(|v| v.0 == image).ok_or(4)?;
        match self.prime_tracked(window, file, width, height, pitch, cookie) {
            Ok(()) => Ok(true),
            // Unsupported path or scene no longer eligible. Never retry a
            // malformed request, a busy queue or an ambiguous transport error.
            Err(1 | 4) => self.present(window, image).map(|_| false),
            Err(error) => Err(error),
        }
    }

    /// Submit a complete, immutable XRGB8888 page for VirtIO or opt-in i915 scanout.
    /// Reuse only after a later successful replacement or prime_end.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn prime_flip(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
    ) -> Result<(), i32> {
        if self.socket.is_none()
            || self.capabilities().unwrap_or_default() & x12_wire::CAP_PRIME == 0
        {
            return Err(1);
        }
        let data = [window, width, height, x12_wire::XRGB8888, pitch, 0, 0]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        self.call_transport(x12_wire::PRIME_FLIP, data, 0, Some(file))
            .map(|_| ())
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    /// A successful submission produces one release event (kind 18) after
    /// retirement. Use a unique nonzero cookie for each outstanding frame.
    pub fn prime_tracked(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
        cookie: u32,
    ) -> Result<(), i32> {
        self.submit_tracked(
            window,
            file,
            width,
            height,
            pitch,
            cookie,
            None,
            None,
            x12_wire::PRIME_TRACKED,
        )
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    /// Submit completed pixels. Success confirms acceptance only. Drain
    /// both PRIME_DONE and PRIME_RELEASE before recycling the cookie.
    pub fn prime_async(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
        cookie: u32,
    ) -> Result<(), i32> {
        self.submit_tracked(
            window,
            file,
            width,
            height,
            pitch,
            cookie,
            None,
            None,
            x12_wire::PRIME_ASYNC,
        )
    }

    /// Submit with a Linux sync_file acquire fence. The release event still
    /// governs reuse. A timeout does not imply producer completion.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn prime_acquire(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
        cookie: u32,
        fence: &std::fs::File,
    ) -> Result<(), i32> {
        self.submit_tracked(
            window,
            file,
            width,
            height,
            pitch,
            cookie,
            Some(fence),
            None,
            x12_wire::PRIME_ACQUIRE,
        )
    }

    /// Wait for a producer sync_file and publish retirement to a fresh empty DRM syncobj.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn prime_fenced(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
        cookie: u32,
        acquire: &std::fs::File,
        release: &std::fs::File,
    ) -> Result<(), i32> {
        self.submit_tracked(
            window,
            file,
            width,
            height,
            pitch,
            cookie,
            Some(acquire),
            Some(release),
            x12_wire::PRIME_FENCED,
        )
    }

    /// Submit completed pixels and a fresh binary DRM syncobj for retirement.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn prime_syncobj(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
        cookie: u32,
        release: &std::fs::File,
    ) -> Result<(), i32> {
        self.submit_tracked(
            window,
            file,
            width,
            height,
            pitch,
            cookie,
            Some(release),
            None,
            x12_wire::PRIME_SYNCOBJ,
        )
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn submit_tracked(
        &mut self,
        window: u32,
        file: &std::fs::File,
        width: u32,
        height: u32,
        pitch: u32,
        cookie: u32,
        fence: Option<&std::fs::File>,
        release: Option<&std::fs::File>,
        op: u16,
    ) -> Result<(), i32> {
        let extra = match op {
            x12_wire::PRIME_ACQUIRE => x12_wire::CAP_PRIME_ACQUIRE,
            x12_wire::PRIME_SYNCOBJ => x12_wire::CAP_PRIME_SYNCOBJ,
            _ => 0,
        };
        let required = x12_wire::CAP_PRIME | x12_wire::CAP_PRIME_RELEASE | extra;
        if self.socket.is_none() || self.capabilities().unwrap_or_default() & required != required {
            return Err(1);
        }
        if cookie == 0 {
            return Err(2);
        }
        let data = [
            window,
            width,
            height,
            x12_wire::XRGB8888,
            pitch,
            0,
            0,
            cookie,
        ]
        .into_iter()
        .flat_map(u32::to_be_bytes)
        .collect();
        self.call_with_fences(op, data, 0, Some(file), fence, release)
            .map(|_| ())
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn prime_end(&mut self, window: u32) -> Result<(), i32> {
        if self.socket.is_none()
            || self.capabilities().unwrap_or_default() & x12_wire::CAP_PRIME == 0
        {
            return Err(1);
        }
        self.call(x12_wire::PRIME_END, &[window], 0).map(|_| ())
    }

    /// The producer must finish writing before this call and keep the
    /// system-heap buffer unchanged until the synchronous reply.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn import_dma_system(
        &mut self,
        image: u32,
        format: u32,
        file: &std::fs::File,
        offset: u64,
        stride: u64,
        modifier: u64,
    ) -> Result<(), i32> {
        let required = x12_wire::CAP_DMA_SYSTEM | x12_wire::CAP_PIXELS32;
        if self.capabilities().unwrap_or_default() & required != required || self.socket.is_none() {
            return Err(1);
        }
        let (_, width, height) = self.image.filter(|v| v.0 == image).ok_or(4)?;
        let mut data: Vec<u8> = [image, width, height, format, 1]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        data.extend(
            [offset, stride, modifier]
                .into_iter()
                .flat_map(u64::to_be_bytes),
        );
        self.call_transport(x12_wire::IMPORT_DMA, data, 0, Some(file))
            .map(|_| ())
    }

    /// Supply a blocking stream with no other users of its file description.
    /// Connection setup is synchronous. None selects the legacy profile.
    pub fn open_unix(socket: UnixStream, offer: Option<(u32, u32)>) -> Result<Self, i32> {
        let r = socket.try_clone().map_err(|_| -1)?;
        let w = socket.try_clone().map_err(|_| -1)?;
        let mut c = Self::connect(r, w, offer)?;
        c.socket = Some(socket);
        Ok(c)
    }
    pub fn poll_fd(&self) -> Option<RawFd> {
        self.socket.as_ref().map(AsRawFd::as_raw_fd)
    }
    fn attempt<T>(&mut self, op: fn(&mut Self) -> Result<T, i32>) -> Result<T, i32> {
        if self.failed {
            return Err(-1);
        }
        self.socket
            .as_ref()
            .ok_or(-1)?
            .set_nonblocking(true)
            .map_err(|_| -1)?;
        let result = op(self);
        if self
            .socket
            .as_ref()
            .unwrap()
            .set_nonblocking(false)
            .is_err()
        {
            self.failed = true;
            return Err(-1);
        }
        result
    }
    pub fn try_flush_batch(&mut self) -> Result<(), i32> {
        self.attempt(Self::flush_batch)
    }
    pub fn try_next_reply(&mut self) -> Result<(), i32> {
        self.attempt(Self::next_reply)
    }
    pub fn try_next_event(&mut self) -> Result<Event, i32> {
        self.attempt(Self::next_event)
    }
}

#[no_mangle]
pub unsafe extern "C" fn x12_poll_fd(c: *mut Client) -> i32 {
    c.as_ref().and_then(Client::poll_fd).unwrap_or(-1)
}
#[no_mangle]
pub unsafe extern "C" fn x12_try_next_event(c: *mut Client, out: *mut Event) -> i32 {
    if out.is_null() {
        return -1;
    }
    match c.as_mut().ok_or(-1).and_then(Client::try_next_event) {
        Ok(e) => {
            out.write(e);
            0
        }
        Err(code) => code,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Frame;
    use std::io::{Read, Write};

    fn packet(kind: u8, op: u16, seq: u64, words: &[u32]) -> Vec<u8> {
        let mut buf = vec![];
        Frame {
            kind,
            major: if kind == 3 { 1 } else { 0 },
            minor: op,
            seq,
            time: 0,
            data: words.iter().flat_map(|v| v.to_be_bytes()).collect(),
        }
        .write(&mut buf)
        .unwrap();
        buf
    }

    #[test]
    fn fragmented_event_and_error_resume() {
        let (s, mut peer) = UnixStream::pair().unwrap();
        peer.write_all(&packet(1, 0, 1, &[1, 65536, 1024, 1]))
            .unwrap();
        let mut c = Client::open_unix(s, None).unwrap();
        c.queue_sync().unwrap();
        c.try_flush_batch().unwrap();
        for b in packet(3, 1, 1, &[7, 8, 9]) {
            peer.write_all(&[b]).unwrap();
            assert_eq!(c.try_next_reply(), Err(-3));
        }
        assert_eq!(c.try_next_event().unwrap().window, 7);
        let err = packet(2, 1, 2, &[2]);
        for b in &err[..31] {
            peer.write_all(&[*b]).unwrap();
            assert_eq!(c.try_next_reply(), Err(-3));
        }
        peer.write_all(&err[31..]).unwrap();
        assert_eq!(c.try_next_reply(), Err(2));
        assert_eq!(c.try_next_event(), Err(-3));
        peer.write_all(&packet(3, 1, 2, &[1, 2, 3])[..16]).unwrap();
        assert_eq!(c.try_next_event(), Err(-3));
        drop(peer);
        assert_eq!(c.try_next_event(), Err(-1));
    }

    #[test]
    fn large_batch_resumes_without_duplicating_bytes() {
        let (s, mut peer) = UnixStream::pair().unwrap();
        peer.write_all(&packet(1, 0, 1, &[1, 0, 2, 65536, 1024, 1, 12, 8]))
            .unwrap();
        let mut c = Client::open_unix(s, Some((8, 0))).unwrap();
        Frame::read(&mut peer).unwrap().unwrap();
        peer.write_all(&packet(1, 2, 2, &[])).unwrap();
        c.create_image(1, 1024, 1024).unwrap();
        Frame::read(&mut peer).unwrap().unwrap();
        let rgb = vec![23u8; 3 * 1024 * 1024];
        assert_eq!(c.queue_rgb(1, 0, 0, 1024, 1024, &rgb), Ok(49));
        assert_eq!(c.queue_rgb(1, 0, 0, 1024, 1024, &rgb), Err(3));
        c.queue_sync().unwrap();
        assert_eq!(c.try_flush_batch(), Err(-3));
        assert_eq!(c.queue_sync(), Err(-2));
        peer.set_nonblocking(true).unwrap();
        let mut buf = Vec::new();
        for _ in 0..512 {
            let mut part = [0; 32768];
            let n = peer.read(&mut part).unwrap();
            buf.extend_from_slice(&part[..n]);
            match c.try_flush_batch() {
                Ok(()) => break,
                Err(-3) => continue,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(c.try_flush_batch(), Err(-2));
        assert_eq!(
            peer.read_to_end(&mut buf).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let mut bytes = buf.as_slice();
        let mut y = 0;
        for seq in 3..52 {
            let frame = Frame::read(&mut bytes).unwrap().unwrap();
            assert_eq!((frame.seq, frame.minor), (seq, 13));
            let h = 21u32.min(1024 - y);
            let prefix: Vec<_> = [1, 0, y, 1024, h]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect();
            assert_eq!(&frame.data[..20], prefix.as_slice());
            assert_eq!(&frame.data[20..], &rgb[..h as usize * 3072]);
            y += h;
        }
        assert_eq!(y, 1024);
        assert_eq!(Frame::read(&mut bytes).unwrap().unwrap().minor, 1);
        assert!(bytes.is_empty());
    }
}
