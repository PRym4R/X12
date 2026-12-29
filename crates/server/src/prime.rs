//! Synchronous, opt-in VirtIO scanout. Only the display thread owns DRM.
use super::{InputPort, Session};
use std::{fs::File, io, os::fd::AsRawFd, sync::mpsc, time::Duration};

pub(crate) struct Request {
    pub owner: u32,
    pub window: u32,
    pub cookie: u32,
    pub buffer: Option<(File, u32)>,
    pub release: Option<File>,
    pub done: mpsc::Sender<Result<(), u32>>,
}

/// Owned by the display thread. Retire only after KMS has stopped reading.
pub struct Scanout {
    owner: u32,
    window: u32,
    cookie: u32,
    storage: (u64, u64),
}

impl Scanout {
    pub fn new(job: &Request, file: &File) -> io::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let m = file.metadata()?;
        Ok(Self {
            owner: job.owner,
            window: job.window,
            cookie: job.cookie,
            storage: (m.dev(), m.ino()),
        })
    }

    pub fn conflicts(&self, next: &Self) -> bool {
        self.storage == next.storage
            || (self.owner == next.owner && self.cookie != 0 && self.cookie == next.cookie)
    }

    pub fn release(self, display: &super::Shared, reason: u32) {
        if self.cookie != 0 {
            let data = [self.window, self.cookie, reason]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect();
            display
                .lock()
                .unwrap()
                .wm
                .feedback(self.owner, x12_wire::PRIME_RELEASE, data);
        }
    }
}

fn check(file: &File, w: u32, h: u32, pitch: u32) -> Result<(), u32> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().map_err(|_| 2u32)?;
    if pitch % 4 != 0
        || pitch < w * 4
        || pitch > 32768
        || meta.len() < u64::from(pitch) * u64::from(h)
        || meta.mode() & 0o170000 != 0
    {
        return Err(2);
    }
    let fd = file.as_raw_fd();
    let name = std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| 1u32)?;
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).map_err(|_| 1u32)?;
    if !name.as_os_str().as_encoded_bytes().starts_with(b"/dmabuf:")
        || !info.lines().any(|s| s == "exp_name:\tvirtio_gpu")
    {
        return Err(1);
    }
    Ok(())
}

// Linux x86-64 sync_file_info without the optional array of component fences.
#[repr(C)]
#[derive(Default)]
struct SyncInfo {
    name: [u8; 32],
    status: i32,
    flags: u32,
    count: u32,
    pad: u32,
    components: u64,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

fn acquire(file: &File) -> Result<(), u32> {
    extern "C" {
        fn ioctl(fd: i32, request: u64, ...) -> i32;
        fn poll(fds: *mut PollFd, count: usize, timeout: i32) -> i32;
    }
    let fd = file.as_raw_fd();
    let name = std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| 2u32)?;
    if name != std::path::Path::new("anon_inode:sync_file") {
        return Err(2);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let mut info = SyncInfo::default();
        // SYNC_IOC_FILE_INFO with num_fences=0. Readiness alone also includes failures.
        if unsafe { ioctl(fd, 0xc0383e04, &mut info) } != 0 {
            return Err(2);
        }
        match info.status {
            1 => return Ok(()),
            0 => (),
            _ => return Err(2),
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(3);
        }
        let mut pfd = PollFd {
            fd,
            events: 1,
            revents: 0,
        };
        // The session thread owns file until poll returns. Never block the display thread.
        let n = unsafe { poll(&mut pfd, 1, remaining.as_millis().max(1) as i32) };
        if n < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(2);
        }
        if n > 0 && pfd.revents & 1 == 0 {
            return Err(2);
        }
    }
}

pub fn submit(
    session: &Session,
    port: Option<&InputPort>,
    op: u16,
    data: &[u8],
    file: Option<File>,
    fence: Option<File>,
) -> io::Result<Result<Vec<u32>, u32>> {
    let Some(wake) = port.and_then(|p| p.repaint.as_ref()) else {
        return Ok(Err(1));
    };
    let end = op == x12_wire::PRIME_END;
    let length = match op {
        x12_wire::PRIME_END => 4,
        x12_wire::PRIME_TRACKED | x12_wire::PRIME_ACQUIRE | x12_wire::PRIME_SYNCOBJ => 32,
        _ => 28,
    };
    if data.len() != length
        || file.is_some() == end
        || fence.is_some() != matches!(op, x12_wire::PRIME_ACQUIRE | x12_wire::PRIME_SYNCOBJ)
    {
        return Ok(Err(2));
    }
    let word = |i: usize| u32::from_be_bytes(data[i..i + 4].try_into().unwrap());
    let window = word(0);
    let cookie = if length == 32 {
        if word(28) == 0 {
            return Ok(Err(2));
        }
        word(28)
    } else {
        0
    };
    let (tx, size) = {
        let display = session.display.lock().unwrap();
        let Some(tx) = display.prime.clone() else {
            return Ok(Err(1));
        };
        if !display.prime_target(session.id, window) {
            return Ok(Err(4));
        }
        (tx, display.native())
    };
    let buffer = if let Some(file) = file {
        if (word(4), word(8)) != (size.width, size.height) {
            return Ok(Err(2));
        }
        if word(12) != x12_wire::XRGB8888 || word(20) != 0 || word(24) != 0 {
            return Ok(Err(1));
        }
        let pitch = word(16);
        if let Err(e) = check(&file, size.width, size.height, pitch) {
            return Ok(Err(e));
        }
        Some((file, pitch))
    } else {
        None
    };
    if let Some(fence) = fence.as_ref().filter(|_| op == x12_wire::PRIME_ACQUIRE) {
        if let Err(code) = acquire(fence) {
            return Ok(Err(code));
        }
    }
    let (done, reply) = mpsc::channel();
    if tx
        .try_send(Request {
            owner: session.id,
            window,
            cookie,
            buffer,
            release: fence.filter(|_| op == x12_wire::PRIME_SYNCOBJ),
            done,
        })
        .is_err()
    {
        return Ok(Err(3));
    }
    // Neither the display lock nor the writer is held across a flip.
    wake.send((u16::MAX, x12_wire::PRIME_FLIP, 1))
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    let result = reply
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    Ok(result.map(|_| Vec::new()))
}
