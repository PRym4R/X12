//! Opt-in direct scanout. Only the display thread owns DRM.
use super::{InputPort, Session};
use std::{fs::File, io, os::fd::AsRawFd, sync::mpsc, time::Duration};

pub(crate) struct Request {
    size: (u32, u32),
    pub owner: u32,
    pub window: u32,
    pub cookie: u32,
    pub buffer: Option<(File, u32)>,
    pub release: Option<File>,
    acceptance: Option<(mpsc::SyncSender<x12_wire::Frame>, u64)>,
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

    fn outcome(&self, display: &super::Shared, presented: bool) {
        let data = [self.window, self.cookie, if presented { 1 } else { 2 }]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        display
            .lock()
            .unwrap()
            .wm
            .feedback(self.owner, x12_wire::PRIME_DONE, data);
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

// Only the display worker changes the active scanout. Check for aliases
// before accepting ownership, including across synchronous/async calls.
pub(super) fn dispatch(
    job: Request,
    display: &super::Shared,
    active: &mut Option<Scanout>,
    vt_active: bool,
    flip: impl FnOnce(&File, u32, Option<&File>) -> io::Result<Result<(), u32>>,
) -> io::Result<()> {
    let ready = || {
        let d = display.lock().unwrap();
        let size = d.native();
        if !vt_active {
            Err(3u32)
        } else if job.size != (size.width, size.height) || !d.prime_target(job.owner, job.window) {
            Err(4)
        } else {
            Ok(())
        }
    };
    let asynchronous = job.acceptance.is_some();
    if !asynchronous {
        if let Err(code) = ready() {
            let _ = job.done.send(Err(code));
            return Ok(());
        }
    }
    let Some((file, pitch)) = &job.buffer else {
        let _ = job.done.send(Ok(()));
        return Ok(());
    };
    let next = Scanout::new(&job, file)?;
    if active.as_ref().is_some_and(|old| old.conflicts(&next)) {
        let _ = job.done.send(Err(2));
        return Ok(());
    }
    if let Some((outgoing, seq)) = job.acceptance {
        let ack = x12_wire::Frame {
            kind: 1,
            major: 0,
            minor: x12_wire::PRIME_ASYNC,
            seq,
            time: 0,
            data: Vec::new(),
        };
        if outgoing.try_send(ack).is_err() {
            // Dropping the reply sender closes only this stalled session.
            return Ok(());
        }
        let _ = job.done.send(Ok(()));
    }
    // Fatal errors leave ownership uncertain. Propagate them without a
    // release. Only a known pre-commit failure can safely drop a frame.
    let result = match if asynchronous { ready() } else { Ok(()) } {
        Err(code) => Err(code),
        Ok(()) => flip(file, *pitch, job.release.as_ref())?,
    };
    if result.is_ok() {
        if asynchronous {
            next.outcome(display, true);
        }
        if let Some(old) = active.replace(next) {
            old.release(display, 1);
        }
    } else if asynchronous {
        next.outcome(display, false);
        next.release(display, 4);
    }
    if !asynchronous {
        let _ = job.done.send(result);
    }
    Ok(())
}

// Session-local descriptor cache. Display jobs own independent references,
// so removing a name can never retire a frame or imply release.
#[derive(Default)]
pub(super) struct Retained(std::collections::BTreeMap<u32, Registration>);

struct Registration {
    file: File,
    bytes: u64,
    width: u32,
    height: u32,
    pitch: u32,
}

impl Retained {
    pub(super) fn update(
        &mut self,
        session: &Session,
        frame: &x12_wire::Frame,
        file: Option<File>,
    ) -> Result<Vec<u32>, u32> {
        let data = &frame.data;
        let word = |i: usize| u32::from_be_bytes(data[i..i + 4].try_into().unwrap());
        if frame.minor == x12_wire::PRIME_FORGET {
            if data.len() != 4 || word(0) == 0 {
                return Err(2);
            }
            self.0.remove(&word(0)).ok_or(4u32)?;
            return Ok(Vec::new());
        }
        if data.len() != 28 || word(0) == 0 || self.0.contains_key(&word(0)) {
            return Err(2);
        }
        let file = file.ok_or(2u32)?;
        let size = session.display.lock().unwrap().native();
        let (width, height, pitch) = (word(4), word(8), word(16));
        if (width, height) != (size.width, size.height) {
            return Err(2);
        }
        if word(12) != x12_wire::XRGB8888 || word(20) != 0 || word(24) != 0 {
            return Err(1);
        }
        check(&file, width, height, pitch, false)?;
        let bytes = file.metadata().map_err(|_| 2u32)?.len();
        let used: u64 = self.0.values().map(|b| b.bytes).sum();
        if self.0.len() >= 4 || bytes > 64 * 1024 * 1024 - used {
            return Err(3);
        }
        self.0.insert(
            word(0),
            Registration {
                file,
                bytes,
                width,
                height,
                pitch,
            },
        );
        Ok(Vec::new())
    }

    pub(super) fn resolve(&self, frame: &x12_wire::Frame) -> Result<(x12_wire::Frame, File), u32> {
        if frame.data.len() != 12 {
            return Err(2);
        }
        let mut words = frame
            .data
            .chunks_exact(4)
            .map(|b| u32::from_be_bytes(b.try_into().unwrap()));
        let [window, id, cookie] = std::array::from_fn(|_| words.next().unwrap());
        if id == 0 || cookie == 0 {
            return Err(2);
        }
        let b = self.0.get(&id).ok_or(4u32)?;
        // Reuse Core 33 admission, including current mode and active storage
        // checks. The outer request keeps its original reply opcode.
        let data = [
            window,
            b.width,
            b.height,
            x12_wire::XRGB8888,
            b.pitch,
            0,
            0,
            cookie,
        ]
        .into_iter()
        .flat_map(u32::to_be_bytes)
        .collect();
        let tracked = x12_wire::Frame {
            minor: x12_wire::PRIME_TRACKED,
            data,
            ..*frame
        };
        Ok((tracked, b.file.try_clone().map_err(|_| 3u32)?))
    }
}

pub(crate) fn check(file: &File, w: u32, h: u32, pitch: u32, i915: bool) -> Result<(), u32> {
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
    let exporter = if i915 {
        "exp_name:\ti915"
    } else {
        "exp_name:\tvirtio_gpu"
    };
    if !name.as_os_str().as_encoded_bytes().starts_with(b"/dmabuf:")
        || !info.lines().any(|s| s == exporter)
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

fn split_fences(
    op: u16,
    fence: Option<File>,
    extra: Option<File>,
) -> Result<(Option<File>, Option<File>), u32> {
    Ok(match (op, fence, extra) {
        (x12_wire::PRIME_FENCED, Some(a), Some(b)) => (Some(a), Some(b)),
        (x12_wire::PRIME_ACQUIRE, Some(a), None) => (Some(a), None),
        (x12_wire::PRIME_SYNCOBJ, Some(b), None) => (None, Some(b)),
        (
            x12_wire::PRIME_ASYNC
            | x12_wire::PRIME_TRACKED
            | x12_wire::PRIME_FLIP
            | x12_wire::PRIME_END,
            None,
            None,
        ) => (None, None),
        _ => return Err(2),
    })
}

pub fn submit(
    session: &Session,
    port: Option<&InputPort>,
    frame: &x12_wire::Frame,
    file: Option<File>,
    fence: Option<File>,
    extra: Option<File>,
) -> io::Result<Result<Vec<u32>, u32>> {
    let (op, data) = (frame.minor, &frame.data);
    let Some(port) = port else { return Ok(Err(1)) };
    let Some(wake) = port.repaint.as_ref() else {
        return Ok(Err(1));
    };
    let end = op == x12_wire::PRIME_END;
    let length = match op {
        x12_wire::PRIME_END => 4,
        x12_wire::PRIME_ASYNC
        | x12_wire::PRIME_TRACKED
        | x12_wire::PRIME_ACQUIRE
        | x12_wire::PRIME_SYNCOBJ
        | x12_wire::PRIME_FENCED => 32,
        _ => 28,
    };
    if data.len() != length || file.is_some() == end {
        return Ok(Err(2));
    }
    let (acquire_fd, release) = match split_fences(op, fence, extra) {
        Ok(pair) => pair,
        Err(code) => return Ok(Err(code)),
    };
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
    let (tx, size, i915) = {
        let display = session.display.lock().unwrap();
        let Some(tx) = display.prime.clone() else {
            return Ok(Err(1));
        };
        if !display.prime_target(session.id, window) {
            return Ok(Err(4));
        }
        if display.prime_i915 && !matches!(op, x12_wire::PRIME_FLIP | x12_wire::PRIME_END) {
            return Ok(Err(1));
        }
        (tx, display.native(), display.prime_i915)
    };
    let buffer = if let Some(file) = file {
        if (word(4), word(8)) != (size.width, size.height) {
            return Ok(Err(2));
        }
        if word(12) != x12_wire::XRGB8888 || word(20) != 0 || word(24) != 0 {
            return Ok(Err(1));
        }
        let pitch = word(16);
        if let Err(e) = check(&file, size.width, size.height, pitch, i915) {
            return Ok(Err(e));
        }
        Some((file, pitch))
    } else {
        None
    };
    if let Some(fence) = acquire_fd.as_ref() {
        if let Err(code) = acquire(fence) {
            return Ok(Err(code));
        }
    }
    let (done, reply) = mpsc::channel();
    if tx
        .try_send(Request {
            size: (size.width, size.height),
            owner: session.id,
            window,
            cookie,
            buffer,
            release,
            acceptance: (op == x12_wire::PRIME_ASYNC).then(|| (port.outgoing.clone(), frame.seq)),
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

#[cfg(test)]
#[test]
fn fence_order_and_count() {
    use std::os::fd::AsRawFd;
    use x12_wire::{PRIME_ACQUIRE, PRIME_FENCED, PRIME_SYNCOBJ, PRIME_TRACKED};
    let file = || File::open("/dev/null").unwrap();
    let (a, b) = (file(), file());
    let expected = (a.as_raw_fd(), b.as_raw_fd());
    let (producer, release) = split_fences(PRIME_FENCED, Some(a), Some(b)).unwrap();
    assert_eq!(
        (producer.unwrap().as_raw_fd(), release.unwrap().as_raw_fd()),
        expected
    );
    for (op, count) in [
        (PRIME_TRACKED, 0),
        (PRIME_ACQUIRE, 1),
        (PRIME_SYNCOBJ, 1),
        (PRIME_FENCED, 2),
    ] {
        for actual in 0..=2 {
            let result = split_fences(op, (actual >= 1).then(file), (actual == 2).then(file));
            assert_eq!(result.is_ok(), actual == count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x12_wire::{Frame, PRIME_ASYNC, PRIME_DONE, PRIME_RELEASE};

    fn scene() -> (
        crate::Shared,
        mpsc::SyncSender<Frame>,
        mpsc::Receiver<Frame>,
    ) {
        let (tx, rx) = mpsc::sync_channel(16);
        let mut d = crate::display::Display::default();
        d.output = Some((
            crate::display::Size {
                width: 1,
                height: 1,
            },
            1,
            1,
        ));
        d.wm.attach(7, tx.clone());
        d.execute(7, 7, &[1, 0, 0, 1, 1], None).unwrap();
        let image = crate::Image {
            id: 1,
            w: 1,
            h: 1,
            pixels: vec![0],
        };
        d.execute(7, 8, &[1, 1], Some(&image)).unwrap();
        assert!(d.prime_target(7, 1));
        (std::sync::Arc::new(std::sync::Mutex::new(d)), tx, rx)
    }

    #[test]
    fn retained_job_outlives_the_registration() {
        let (display, _tx, _rx) = scene();
        let session = Session { id: 7, display };
        let mut names = Retained::default();
        names.0.insert(
            5,
            Registration {
                file: x12_wire::shm::seal(&[1; 4]).unwrap(),
                bytes: 4,
                width: 1,
                height: 1,
                pitch: 4,
            },
        );
        let present = Frame {
            kind: 0,
            major: 0,
            minor: x12_wire::PRIME_PRESENT,
            seq: 9,
            time: 0,
            data: [1u32, 5, 42]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect(),
        };
        assert_eq!(Retained::default().resolve(&present).unwrap_err(), 4);
        let (tracked, file) = names.resolve(&present).unwrap();
        assert_eq!(tracked.minor, x12_wire::PRIME_TRACKED);
        assert_eq!(tracked.seq, 9);
        assert_eq!(
            tracked.data,
            [1u32, 1, 1, 1, 4, 0, 0, 42]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect::<Vec<_>>()
        );
        let forget = Frame {
            minor: x12_wire::PRIME_FORGET,
            data: 5u32.to_be_bytes().to_vec(),
            ..present
        };
        names.update(&session, &forget, None).unwrap();
        assert_eq!(names.resolve(&present).unwrap_err(), 4);
        assert_eq!(file.metadata().unwrap().len(), 4);
    }

    fn request(
        tx: &mpsc::SyncSender<Frame>,
        cookie: u32,
        file: &File,
    ) -> (Request, mpsc::Receiver<Result<(), u32>>) {
        let (done, rx) = mpsc::channel();
        (
            Request {
                size: (1, 1),
                owner: 7,
                window: 1,
                cookie,
                buffer: Some((file.try_clone().unwrap(), 4)),
                release: None,
                acceptance: Some((tx.clone(), 42)),
                done,
            },
            rx,
        )
    }

    fn ack(rx: &mpsc::Receiver<Frame>) {
        let f = rx.try_recv().unwrap();
        assert_eq!((f.kind, f.major, f.minor, f.seq), (1, 0, PRIME_ASYNC, 42));
        assert!(f.data.is_empty());
    }

    fn event(rx: &mpsc::Receiver<Frame>, minor: u16, cookie: u32, value: u32) {
        let f = rx.try_recv().unwrap();
        assert_eq!((f.kind, f.major, f.minor), (3, 2, minor));
        assert_eq!(
            f.data,
            [1, cookie, value]
                .into_iter()
                .flat_map(u32::to_be_bytes)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn async_ownership_survives_rejection_and_drops() {
        let (display, tx, rx) = scene();
        let a = x12_wire::shm::seal(&[1; 4]).unwrap();
        let b = x12_wire::shm::seal(&[2; 4]).unwrap();
        let mut active = None;
        let (job, reply) = request(&tx, 10, &a);
        dispatch(job, &display, &mut active, true, |_, _, _| {
            ack(&rx);
            assert_eq!(reply.try_recv(), Ok(Ok(())));
            assert!(rx.try_recv().is_err());
            Ok(Ok(()))
        })
        .unwrap();
        event(&rx, PRIME_DONE, 10, 1);
        for (cookie, file) in [(11, &a), (10, &b)] {
            let (job, reply) = request(&tx, cookie, file);
            dispatch(job, &display, &mut active, true, |_, _, _| {
                panic!("busy frame reached DRM")
            })
            .unwrap();
            assert_eq!(reply.try_recv(), Ok(Err(2)));
            assert!(rx.try_recv().is_err());
        }
        let (job, reply) = request(&tx, 11, &b);
        dispatch(job, &display, &mut active, true, |_, _, _| Ok(Err(1))).unwrap();
        assert_eq!(reply.try_recv(), Ok(Ok(())));
        ack(&rx);
        event(&rx, PRIME_DONE, 11, 2);
        event(&rx, PRIME_RELEASE, 11, 4);
        assert!(rx.try_recv().is_err());
        // The dropped storage and cookie are reusable. The old frame is still active.
        let (job, _reply) = request(&tx, 11, &b);
        dispatch(job, &display, &mut active, true, |_, _, _| Ok(Ok(()))).unwrap();
        ack(&rx);
        event(&rx, PRIME_DONE, 11, 1);
        event(&rx, PRIME_RELEASE, 10, 1);
        active.take().unwrap().release(&display, 3);
        event(&rx, PRIME_RELEASE, 11, 3);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn paused_or_ineligible_drops_but_unknown_flip_never_releases() {
        let (display, tx, rx) = scene();
        let a = x12_wire::shm::seal(&[1; 4]).unwrap();
        let mut active = None;
        for running in [false, true] {
            if running {
                display
                    .lock()
                    .unwrap()
                    .execute(7, 7, &[2, 0, 0, 1, 1], None)
                    .unwrap();
            }
            let (job, _reply) = request(&tx, 12, &a);
            dispatch(job, &display, &mut active, running, |_, _, _| {
                panic!("unexpected flip")
            })
            .unwrap();
            ack(&rx);
            event(&rx, PRIME_DONE, 12, 2);
            event(&rx, PRIME_RELEASE, 12, 4);
            assert!(active.is_none() && rx.try_recv().is_err());
        }
        display.lock().unwrap().execute(7, 9, &[2], None).unwrap();
        let (job, _reply) = request(&tx, 13, &a);
        assert!(dispatch(job, &display, &mut active, true, |_, _, _| Err(
            io::ErrorKind::TimedOut.into()
        ))
        .is_err());
        ack(&rx);
        assert!(rx.try_recv().is_err());
    }
}
