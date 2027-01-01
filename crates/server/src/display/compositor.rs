//! Optional display-thread composition. Client readback stays owner-filtered.
use super::{Display, Size, WindowFrame};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd},
    ptr::NonNull,
    sync::{mpsc, Arc, Weak},
    time::Duration,
};

#[repr(C)]
struct Layer {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pixels: *const u32,
    texture: u32,
    snapshot: *mut u32,
    buffer: u32,
    opaque: u32,
}

extern "C" {
    fn x12_comp_time_ns() -> u64;
    #[cfg(feature = "kms")]
    fn x12_comp_layout(ctx: *mut c_void, w: u32, h: u32, split: u32, ratios: *const u32) -> i32;
    #[cfg(any(feature = "kms", test))]
    fn x12_comp_enable_output(ctx: *mut c_void, w: u32, h: u32, extended: i32) -> i32;
    #[cfg(feature = "kms")]
    fn x12_comp_keep_xrgb(ctx: *mut c_void, fd: i32, pitch: u32) -> u32;
    fn x12_comp_fault(ctx: *mut c_void) -> i32;
    fn x12_comp_export(ctx: *mut c_void, pitch: *mut u32, right: *mut i32) -> i32;
    fn x12_comp_recover_output(ctx: *mut c_void, out: *mut u32, count: usize) -> i32;
    fn x12_comp_snapshot(buffer: u32, out: *mut u32, len: usize) -> i32;
    fn x12_comp_can_import(ctx: *mut c_void) -> i32;
    fn x12_comp_import(ctx: *mut c_void, fd: i32, w: i32, h: i32, pitch: i32) -> u32;
    fn glGenBuffers(count: i32, names: *mut u32);
    fn glDeleteBuffers(count: i32, names: *const u32);
    #[cfg(test)]
    fn x12_comp_drawn_pixels(ctx: *mut c_void) -> u64;
    #[cfg(test)]
    fn x12_comp_uploads(ctx: *mut c_void) -> u64;
    #[cfg(test)]
    fn x12_comp_uploaded_bytes(ctx: *mut c_void) -> u64;
    fn x12_comp_patch(
        ctx: *mut c_void,
        buffer: u32,
        first: usize,
        count: usize,
        pixels: *const u32,
    );
    fn glDeleteTextures(count: i32, names: *const u32);
    fn x12_comp_open(fd: i32) -> *mut c_void;
    fn x12_comp_close(ctx: *mut c_void);
    fn x12_comp_draw(
        ctx: *mut c_void,
        rects: *const [u32; 4],
        rect_count: usize,
        pixels: usize,
        out: *mut u32,
        layers: *const Layer,
        count: usize,
    ) -> i32;
}

// Bound per-window bookkeeping and the number of GL calls per update.
// None means that only a complete upload can establish a new baseline.
const MAX_SPANS: usize = 256;

pub(super) struct Changes {
    base: Weak<WindowFrame>,
    spans: crate::output::Bands,
}

impl Changes {
    fn from_frame(frame: &Arc<WindowFrame>) -> Self {
        Self {
            base: Arc::downgrade(frame),
            spans: Vec::new(),
        }
    }
}

pub(super) fn record_row(
    changes: &mut Option<Changes>,
    row: std::ops::Range<usize>,
    old: &[u32],
    new: &[u32],
) {
    if changes.is_none() {
        return;
    }
    if let Some(span) = super::damage::changed_span(&old[row.clone()], &new[row.clone()]) {
        record(changes, row.start + span.start..row.start + span.end);
    }
}

pub(super) fn record(changes: &mut Option<Changes>, span: std::ops::Range<usize>) {
    let Some(delta) = changes else { return };
    if let Some(last) = delta.spans.last_mut() {
        if span.start <= last.end && last.start <= span.end {
            last.start = last.start.min(span.start);
            last.end = last.end.max(span.end);
            return;
        }
    }
    if delta.spans.len() == MAX_SPANS {
        crate::output::normalize(&mut delta.spans);
        if delta.spans.len() == MAX_SPANS {
            *changes = None;
            return;
        }
    }
    delta.spans.push(span);
}

const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_ENTRIES: usize = 64;

fn transparent_pixel(pixels: &[u32]) -> Option<usize> {
    // Reduce whole blocks without a branch per opaque pixel. Locate the
    // first nonzero transparency byte exactly for subsequent partial edits.
    for (i, block) in pixels.chunks(64).enumerate() {
        if block.iter().fold(0, |bits, p| bits | p) >> 24 != 0 {
            return block.iter().position(|p| p >> 24 != 0).map(|j| 64 * i + j);
        }
    }
    None
}

struct Cached {
    // Only a CPU-resident frame with no transparent pixel is known opaque.
    transparent: Option<usize>,
    buffer: u32,
    bytes: usize,
    // Weak keeps the allocation identity unique without pinning CPU pixels.
    // Arc::make_mut dissociates it on partial updates, even in place.
    frame: Weak<WindowFrame>,
}

impl Drop for Cached {
    fn drop(&mut self) {
        unsafe { glDeleteBuffers(1, &self.buffer) }
    }
}

pub(crate) struct Renderer {
    cache: BTreeMap<(u32, u32), Cached>,
    cache_limit: usize,
    profile: bool,
    ctx: NonNull<c_void>,
    _device: Option<File>,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.cache.clear();
        unsafe { x12_comp_close(self.ctx.as_ptr()) }
    }
}

impl Renderer {
    fn check_gpu(&self) -> io::Result<()> {
        if unsafe { x12_comp_fault(self.ctx.as_ptr()) } != 0 {
            return Err(io::Error::other(
                "GPU completion uncertain; refusing to publish frame",
            ));
        }
        Ok(())
    }

    #[cfg(any(feature = "kms", test))]
    pub(crate) fn enable_output(&mut self, size: Size, extended: bool) -> bool {
        unsafe {
            x12_comp_enable_output(self.ctx.as_ptr(), size.width, size.height, extended.into()) != 0
        }
    }

    #[cfg(feature = "kms")]
    pub(crate) fn configure_layout(&mut self, size: Size, layout: super::extended::Layout) -> bool {
        // The compositor copies all four validated ratio terms before returning.
        unsafe {
            x12_comp_layout(
                self.ctx.as_ptr(),
                size.width,
                size.height,
                layout.split,
                layout.ratios.as_ptr(),
            ) != 0
        }
    }

    // Synchronous PRIME pins the sender until the flip and snapshot commit.
    // Keep the old cache intact when the driver rejects the new page.
    #[cfg(feature = "kms")]
    pub(crate) fn direct(
        &mut self,
        shared: &crate::Shared,
        key: (u32, u32),
        file: &File,
        pitch: u32,
        flip: impl FnOnce() -> io::Result<Result<(), u32>>,
    ) -> io::Result<Result<(), u32>> {
        self.check_gpu()?;
        let size = shared.lock().unwrap().native();
        let len = size.width as usize * size.height as usize;
        if len * 4 > self.cache_limit {
            return Ok(Err(3));
        }
        let buffer = unsafe { x12_comp_keep_xrgb(self.ctx.as_ptr(), file.as_raw_fd(), pitch) };
        self.check_gpu()?;
        if buffer == 0 {
            return Ok(Err(1));
        }
        let frame = Arc::new(WindowFrame {
            len,
            pixels: Default::default(),
        });
        let snapshot = Cached {
            buffer,
            bytes: len * 4,
            transparent: None,
            frame: Arc::downgrade(&frame),
        };
        if !shared.lock().unwrap().prime_target(key.0, key.1) {
            return Ok(Err(4));
        }
        if let Err(code) = flip()? {
            return Ok(Err(code));
        }
        // Other clients can add windows while the kernel completes the flip.
        let mut display = shared.lock().unwrap();
        let win = display
            .stack
            .iter_mut()
            .find(|w| (w.owner, w.id) == key)
            .ok_or_else(|| io::Error::other("Direct window disappeared during flip"))?;
        win.changes = Some(Changes::from_frame(&frame));
        win.frame = Some(frame);
        // Eligibility required a sole window. No other live GPU snapshots
        // can be added while the display thread owns this submission.
        self.cache.clear();
        self.cache.insert(key, snapshot);
        Ok(Ok(()))
    }

    // Only the display thread maps SSBOs. Keep ownership of the snapshot
    // independent of the caller's window ID and of future submissions.
    fn download(&mut self, key: (u32, u32), frame: &Arc<WindowFrame>) -> io::Result<()> {
        if frame.pixels.get().is_some() {
            return Ok(());
        }
        self.check_gpu()?;
        let entry = self
            .cache
            .get_mut(&key)
            .filter(|e| e.frame.as_ptr() == Arc::as_ptr(frame) && e.bytes == frame.len * 4)
            .ok_or_else(|| io::Error::other("missing EGL window storage"))?;
        let mut pixels = vec![0; frame.len];
        if unsafe { x12_comp_snapshot(entry.buffer, pixels.as_mut_ptr(), pixels.len()) } == 0 {
            return Err(io::Error::other("EGL window readback failed"));
        }
        if unsafe { x12_comp_fault(self.ctx.as_ptr()) } != 0 {
            return Err(io::Error::other("GPU lost during snapshot readback"));
        }
        entry.transparent = transparent_pixel(&pixels);
        #[cfg(test)]
        eprintln!("EGL deferred readback pixels={}", pixels.len());
        frame
            .pixels
            .set(pixels)
            .map_err(|_| io::Error::other("duplicate EGL readback"))
    }

    pub(crate) fn clear_cache(&mut self) -> io::Result<()> {
        // Include in-flight scene snapshots, even after client disconnect.
        let held: Vec<_> = self
            .cache
            .iter()
            .filter_map(|(&key, entry)| Some((key, entry.frame.upgrade()?)))
            .collect();
        for (key, frame) in held {
            self.download(key, &frame)?;
        }
        self.cache.clear();
        Ok(())
    }

    fn prepare(&mut self, windows: &[Snapshot], layers: &mut [Layer]) {
        // Retain storage across same-size updates. Only reuse pixels from
        // the current snapshot or the exact baseline of its recorded edits.
        let mut budget = self.cache_limit;
        self.cache.retain(|key, cached| {
            if cached.bytes <= budget
                && windows
                    .iter()
                    .any(|win| win.key == *key && win.frame.len * 4 == cached.bytes)
            {
                budget -= cached.bytes;
                true
            } else {
                false
            }
        });
        for (win, layer) in windows.iter().zip(layers) {
            if let Some(entry) = self.cache.get_mut(&win.key) {
                layer.buffer = entry.buffer;
                if entry.frame.as_ptr() == Arc::as_ptr(&win.frame) {
                    layer.pixels = std::ptr::null();
                } else {
                    if let Some(delta) = win.changes.as_ref().filter(|delta| {
                        layer.texture == 0 && Weak::ptr_eq(&delta.base, &entry.frame)
                    }) {
                        // A single known transparent pixel suffices. If it
                        // disappears, another may exist outside the edits.
                        if let Some(i) = entry.transparent {
                            if win.frame.cpu()[i] >> 24 == 0 {
                                entry.transparent = transparent_pixel(win.frame.cpu());
                            }
                        } else {
                            entry.transparent = delta.spans.iter().find_map(|span| {
                                transparent_pixel(&win.frame.cpu()[span.clone()])
                                    .map(|i| span.start + i)
                            });
                        }
                        for span in &delta.spans {
                            // The baseline matches this allocation's last draw.
                            // A checked slice bounds both source and GPU offsets.
                            let pixels = &win.frame.cpu()[span.clone()];
                            unsafe {
                                x12_comp_patch(
                                    self.ctx.as_ptr(),
                                    entry.buffer,
                                    span.start,
                                    pixels.len(),
                                    pixels.as_ptr(),
                                );
                            }
                        }
                        layer.pixels = std::ptr::null();
                    } else if layer.texture == 0 {
                        entry.transparent = transparent_pixel(win.frame.cpu());
                    }
                    entry.frame = Arc::downgrade(&win.frame);
                }
                // Imports replace the cached pixels during this draw.
                layer.opaque = u32::from(
                    layer.texture == 0
                        && win.frame.pixels.get().is_some()
                        && entry.transparent.is_none(),
                );
                continue;
            }
            let bytes = win.frame.len * 4;
            if bytes > budget || self.cache.len() >= CACHE_ENTRIES {
                continue;
            }
            let mut buffer = 0;
            unsafe { glGenBuffers(1, &mut buffer) };
            if buffer == 0 {
                continue;
            }
            layer.buffer = buffer;
            budget -= bytes;
            let transparent = transparent_pixel(win.frame.cpu());
            layer.opaque = u32::from(layer.texture == 0 && transparent.is_none());
            self.cache.insert(
                win.key,
                Cached {
                    transparent,
                    buffer,
                    bytes,
                    frame: Arc::downgrade(&win.frame),
                },
            );
        }
    }

    #[cfg(test)]
    fn uploads(&self) -> u64 {
        unsafe { x12_comp_uploads(self.ctx.as_ptr()) }
    }

    #[cfg(test)]
    fn uploaded_bytes(&self) -> u64 {
        unsafe { x12_comp_uploaded_bytes(self.ctx.as_ptr()) }
    }

    pub(crate) fn configured() -> Option<Self> {
        let value = std::env::var("X12_EGL_COMPOSE").ok()?;
        let device = if value == "surfaceless" {
            None
        } else {
            let valid = value
                .strip_prefix("/dev/dri/renderD")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if !valid {
                eprintln!("Invalid X12_EGL_COMPOSE, using CPU composition");
                return None;
            }
            match File::options().read(true).write(true).open(value) {
                Ok(file) => Some(file),
                Err(e) => {
                    eprintln!("EGL render node unavailable ({e}), using CPU composition");
                    return None;
                }
            }
        };
        let renderer = Self::open(device);
        // Exercise the scratch path with a 64x64 texture in the fixture.
        #[cfg(test)]
        let renderer = renderer.map(|mut r| {
            if fixture() {
                r.cache_limit = 8192;
            }
            r
        });
        if renderer.is_none() {
            eprintln!("EGL initialization failed, using CPU composition");
        }
        renderer
    }

    pub(crate) fn imports_enabled(&self) -> bool {
        #[cfg(test)]
        if fixture() {
            return true;
        }
        std::env::var("X12_EGL_IMPORT").as_deref() == Ok("linear")
            && unsafe { x12_comp_can_import(self.ctx.as_ptr()) != 0 }
    }

    fn texture(&self, job: &Import) -> u32 {
        #[cfg(test)]
        if fixture() {
            return fixture_texture(job);
        }
        unsafe {
            x12_comp_import(
                self.ctx.as_ptr(),
                job.file.as_raw_fd(),
                job.w as i32,
                job.h as i32,
                job.pitch as i32,
            )
        }
    }

    fn open(device: Option<File>) -> Option<Self> {
        let fd = device.as_ref().map_or(-1, AsRawFd::as_raw_fd);
        let ctx = NonNull::new(unsafe { x12_comp_open(fd) })?;
        Some(Self {
            cache: BTreeMap::new(),
            cache_limit: CACHE_BYTES,
            profile: std::env::var("X12_EGL_PROFILE").as_deref() == Ok("1"),
            ctx,
            _device: device,
        })
    }
}

pub(crate) struct Readback {
    frames: Vec<((u32, u32), Arc<WindowFrame>)>,
    reply: mpsc::Sender<bool>,
}

// The session serializes requests. Never wait for the display worker while
// holding the display lock, and never map another client's buffers.
pub(crate) fn ensure_cpu(
    session: &crate::Session,
    port: Option<&crate::InputPort>,
    op: u16,
    data: &[u8],
) -> io::Result<()> {
    let target = match op {
        10 | x12_wire::READ_OUTPUT => None,
        x12_wire::PRESENT_DAMAGE | x12_wire::PRESENT_DAMAGE_ASYNC if data.len() >= 4 => {
            Some(u32::from_be_bytes(data[..4].try_into().unwrap()))
        }
        _ => return Ok(()),
    };
    let mut d = session.display.lock().unwrap();
    let frames: Vec<_> = d
        .stack
        .iter()
        .filter(|w| w.owner == session.id && target.is_none_or(|id| w.id == id))
        .filter_map(|w| {
            let frame = w.frame.as_ref()?;
            frame
                .pixels
                .get()
                .is_none()
                .then(|| ((w.owner, w.id), frame.clone()))
        })
        .collect();
    if frames.is_empty() {
        return Ok(());
    }
    let wake = port
        .and_then(|p| p.repaint.as_ref())
        .ok_or(io::ErrorKind::BrokenPipe)?;
    let (reply, rx) = mpsc::channel();
    d.egl_reads.push(Readback { frames, reply });
    if wake.try_send((u16::MAX, 0, 0)).is_err() {
        d.egl_reads.pop();
        return Err(io::ErrorKind::WouldBlock.into());
    }
    drop(d);
    if rx.recv_timeout(Duration::from_secs(5)) != Ok(true) {
        return Err(io::Error::other("EGL snapshot unavailable"));
    }
    Ok(())
}

pub(crate) fn serve_reads(shared: &crate::Shared, renderer: &mut Option<Renderer>) {
    let reads = std::mem::take(&mut shared.lock().unwrap().egl_reads);
    for read in reads {
        let ok = read.frames.iter().all(|(key, frame)| {
            frame.pixels.get().is_some()
                || renderer
                    .as_mut()
                    .is_some_and(|r| r.download(*key, frame).is_ok())
        });
        let _ = read.reply.send(ok);
    }
}

pub(crate) struct Import {
    pub(crate) owner: u32,
    window: u32,
    w: u32,
    h: u32,
    pitch: u32,
    file: File,
    reply: mpsc::Sender<Result<Vec<u32>, u32>>,
}

impl Import {
    pub(crate) fn reject(self, code: u32) {
        let _ = self.reply.send(Err(code));
    }
}

fn validate(file: &File, w: u32, h: u32, pitch: u32) -> Result<(), u32> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().map_err(|_| 2u32)?;
    if w == 0
        || h == 0
        || w > 4096
        || h > 2160
        || pitch % 4 != 0
        || pitch < w * 4
        || pitch > 32768
        || meta.len() < u64::from(pitch) * u64::from(h)
    {
        return Err(2);
    }
    if meta.len() > 64 * 1024 * 1024 {
        return Err(3);
    }
    #[cfg(test)]
    if fixture() {
        return if pitch == 4 * w && meta.is_file() && x12_wire::shm::immutable(file) {
            Ok(())
        } else {
            Err(2)
        };
    }
    let fd = file.as_raw_fd();
    let path = std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| 1u32)?;
    if meta.mode() & 0o170000 != 0 || !path.as_os_str().as_encoded_bytes().starts_with(b"/dmabuf:")
    {
        return Err(2);
    }
    Ok(())
}

pub(crate) fn submit(
    session: &crate::Session,
    port: Option<&crate::InputPort>,
    data: &[u8],
    file: Option<File>,
) -> io::Result<Result<Vec<u32>, u32>> {
    let Some(wake) = port.and_then(|p| p.repaint.as_ref()) else {
        return Ok(Err(1));
    };
    let Some(file) = file else {
        return Ok(Err(2));
    };
    if data.len() != 16 {
        return Ok(Err(2));
    }
    let mut words = data
        .chunks_exact(4)
        .map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    let [window, w, h, pitch] = std::array::from_fn(|_| words.next().unwrap());
    if let Err(e) = validate(&file, w, h, pitch) {
        return Ok(Err(e));
    }
    let owner = session.id;
    let (reply, rx) = mpsc::channel();
    {
        let mut d = session.display.lock().unwrap();
        if !d.egl_import {
            return Ok(Err(1));
        }
        if d.egl_pending.is_some()
            || d.waiting
                .iter()
                .any(|p| p.key.session == owner && p.key.surface == window)
        {
            return Ok(Err(3));
        }
        let Some(win) = d
            .stack
            .iter()
            .find(|v| v.owner == owner && v.id == window && v.frame.is_some())
        else {
            return Ok(Err(4));
        };
        if (win.w, win.h) != (w, h) {
            return Ok(Err(2));
        }
        d.egl_pending = Some(Import {
            owner,
            window,
            w,
            h,
            pitch,
            file,
            reply,
        });
        if wake.try_send((u16::MAX, 0, 0)).is_err() {
            d.egl_pending = None;
            return Ok(Err(3));
        }
    }
    // A lost worker or timeout cannot establish retirement. Close the
    // transport instead of returning a recoverable rejection.
    rx.recv_timeout(Duration::from_secs(5))
        .map_err(|_| io::ErrorKind::BrokenPipe.into())
}

struct Snapshot {
    changes: Option<Changes>,
    key: (u32, u32),
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    frame: Arc<WindowFrame>,
}

pub(crate) struct Scene {
    rects: Vec<[u32; 4]>,
    size: Size,
    windows: Vec<Snapshot>,
}

impl Display {
    pub(crate) fn egl_scene(&mut self, force: bool) -> Option<Scene> {
        if self.overlay.is_some()
            || self.layout.is_none() && self.output.is_some_and(|(_, n, d)| n != d)
        {
            return None;
        }
        for win in &self.stack {
            if win.chrome.hidden || win.controls() {
                return None;
            }
            let Some(frame) = &win.frame else { continue };
            if win.buffer != (win.w, win.h) || frame.len != win.w as usize * win.h as usize {
                return None;
            }
            // The imported window replaces its entire source. Include its
            // visible bounds even if no ordinary present marked damage.
            if self
                .egl_pending
                .as_ref()
                .is_some_and(|job| (job.owner, job.window) == (win.owner, win.id))
            {
                if let Some(d) = &mut self.damage {
                    d.expose(win);
                }
            }
        }
        let size = self.scene_size();
        let mut rects = self
            .take_damage(force)
            .unwrap_or_else(|| vec![[0, 0, size.width, size.height]]);
        // Bound dispatch count. Import must visit the entire source once,
        // including the part outside the screen needed for future exposure.
        if rects.len() > 64 || (self.egl_pending.is_some() && rects.len() > 1) {
            let left = rects.iter().map(|r| r[0]).min().unwrap();
            let right = rects.iter().map(|r| r[0] + r[2]).max().unwrap();
            let top = rects[0][1];
            let last = rects.last().unwrap();
            rects = vec![[left, top, right - left, last[1] + last[3] - top]];
        }
        let mut windows = Vec::new();
        // Keep the previous upload baseline when no draw will consume it.
        if !rects.is_empty() {
            for win in &mut self.stack {
                let Some(frame) = &win.frame else { continue };
                // Changes arriving while the worker renders this snapshot belong
                // to the next draw. A skipped draw cannot match its baseline.
                let mut changes = win.changes.replace(Changes::from_frame(frame));
                if let Some(delta) = &mut changes {
                    crate::output::normalize(&mut delta.spans);
                }
                windows.push(Snapshot {
                    changes,
                    key: (win.owner, win.id),
                    x: win.x,
                    y: win.y,
                    w: win.w,
                    h: win.h,
                    frame: frame.clone(),
                });
            }
        }
        Some(Scene {
            rects,
            size,
            windows,
        })
    }
}

// Success means the replacement flip has completed. A definite rejection
// can recover the packed scene. An uncertain flip must stop the loop.
pub(crate) type SubmitPage<'a> = &'a mut dyn FnMut(&File, u32, Option<&File>) -> io::Result<bool>;

impl Scene {
    // Run without the display lock. A failed draw must replay these exact
    // frames, since later submissions have separate completion records.
    pub(crate) fn draw_patches(
        &self,
        renderer: &mut Option<Renderer>,
        pending: Option<Import>,
        shared: &crate::Shared,
        submit: Option<SubmitPage<'_>>,
    ) -> io::Result<Vec<(u32, u32, u32, Vec<u32>)>> {
        let (w, h) = (self.size.width, self.size.height);
        if self.rects.is_empty() {
            if let Some(job) = pending {
                job.reject(4);
            }
            return Ok(Vec::new());
        }
        let total: usize = self.rects.iter().map(|r| (r[2] * r[3]) as usize).sum();
        let mut out = if submit.is_some() {
            Vec::new()
        } else {
            vec![0; total]
        };
        let mut layers: Vec<_> = self
            .windows
            .iter()
            .map(|win| Layer {
                x: win.x,
                y: win.y,
                w: win.w as i32,
                h: win.h as i32,
                pixels: win
                    .frame
                    .pixels
                    .get()
                    .map_or(std::ptr::null(), |v| v.as_ptr()),
                texture: 0,
                snapshot: std::ptr::null_mut(),
                buffer: 0,
                opaque: 0,
            })
            .collect();
        if let Some(r) = renderer {
            let imported =
                pending.and_then(|job| {
                    let Some(i) = self.windows.iter().position(|s| {
                        s.key == (job.owner, job.window) && (s.w, s.h) == (job.w, job.h)
                    }) else {
                        job.reject(4);
                        return None;
                    };
                    let texture = r.texture(&job);
                    if texture == 0 {
                        job.reject(1);
                        return None;
                    }
                    layers[i].texture = texture;
                    Some((job, texture, i))
                });
            let profile = r.profile && submit.is_some();
            let mark = || {
                if profile {
                    unsafe { x12_comp_time_ns() }
                } else {
                    0
                }
            };
            let prepare = mark();
            r.prepare(&self.windows, &mut layers);
            let draw = mark();
            let mut immediate = None;
            let mut replacement = 0;
            if let Some((_, _, i)) = &imported {
                let layer = &mut layers[*i];
                let old = &self.windows[*i].frame;
                if layer.buffer == 0 {
                    let pixels = immediate.insert(vec![0u32; old.len]);
                    layer.snapshot = pixels.as_mut_ptr();
                    #[cfg(test)]
                    eprintln!("EGL scratch readback pixels={}", old.len);
                } else if old.pixels.get().is_none() {
                    // Preserve the last accepted GPU-only frame until this
                    // replacement succeeds. A failed draw must replay it.
                    unsafe { glGenBuffers(1, &mut replacement) };
                    if replacement != 0 {
                        layer.buffer = replacement;
                    } else {
                        r.download(self.windows[*i].key, old)?;
                    }
                }
            }
            // The snapshots pin each checked w*h array until the synchronous
            // draw returns. Only this thread owns the EGL context.
            let ok = unsafe {
                x12_comp_draw(
                    r.ctx.as_ptr(),
                    self.rects.as_ptr(),
                    self.rects.len(),
                    total,
                    if submit.is_some() {
                        std::ptr::null_mut()
                    } else {
                        out.as_mut_ptr()
                    },
                    layers.as_ptr(),
                    layers.len(),
                )
            };
            let export = mark();
            let importing = imported.is_some();
            if let Err(err) = r.check_gpu() {
                return self.gpu_failure(renderer, shared, importing, err);
            }
            if let Some((job, texture, i)) = imported {
                unsafe { glDeleteTextures(1, &texture) };
                if ok != 0 {
                    let mut d = shared.lock().unwrap();
                    if let Some(win) = d
                        .stack
                        .iter_mut()
                        .find(|v| v.owner == job.owner && v.id == job.window)
                    {
                        let frame = Arc::new(match immediate {
                            Some(pixels) => WindowFrame::from(pixels),
                            None => WindowFrame {
                                len: self.windows[i].frame.len,
                                pixels: Default::default(),
                            },
                        });
                        if let Some(entry) = r.cache.get_mut(&(job.owner, job.window)) {
                            if replacement != 0 {
                                std::mem::swap(&mut replacement, &mut entry.buffer);
                            }
                            entry.frame = Arc::downgrade(&frame);
                            // Opacity is unknown until a CPU consumer asks.
                            entry.transparent = None;
                            #[cfg(test)]
                            eprintln!("EGL retained import pixels={}", frame.len);
                        }
                        win.changes = Some(Changes::from_frame(&frame));
                        win.frame = Some(frame);
                        let _ = job.reply.send(Ok(Vec::new()));
                    }
                }
                if replacement != 0 {
                    unsafe { glDeleteBuffers(1, &replacement) };
                }
                // On failure drop the sender without authorizing reuse.
            }
            if ok != 0 {
                #[cfg(test)]
                eprintln!(
                    "EGL layers={} uploads={} bytes={} output_pixels={}",
                    layers.len(),
                    r.uploads(),
                    r.uploaded_bytes(),
                    total
                );
                if let Some(submit) = submit {
                    let mut pitch = 0;
                    let mut right_fd = -1;
                    let fd = unsafe { x12_comp_export(r.ctx.as_ptr(), &mut pitch, &mut right_fd) };
                    let right = (right_fd >= 0).then(|| unsafe { File::from_raw_fd(right_fd) });
                    // Take ownership before checking for a late reset.
                    let page = (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) });
                    if let Err(err) = r.check_gpu() {
                        return self.gpu_failure(renderer, shared, importing, err);
                    }
                    if let Some(page) = page {
                        let ready = mark();
                        if submit(&page, pitch, right.as_ref())? {
                            // Emit after the callback so logging cannot delay this commit.
                            if profile {
                                eprintln!("EGL profile layers={} prepare_ns={prepare} draw_ns={draw} export_ns={export} ready_ns={ready}", layers.len());
                            }
                            return Ok(Vec::new());
                        }
                    }
                    r.check_gpu()?;
                    // The CPU buffers may be arbitrarily stale. Recover the
                    // complete accepted image, even for a one-pixel patch.
                    out.resize(w as usize * h as usize, 0);
                    if unsafe {
                        x12_comp_recover_output(r.ctx.as_ptr(), out.as_mut_ptr(), out.len())
                    } == 0
                    {
                        return Err(io::Error::other("EGL output recovery failed"));
                    }
                    r.check_gpu()?;
                    return Ok(vec![(0, 0, w, out)]);
                }
                // Reuse the readback buffer for a single rectangle.
                if let &[[x, y, width, _]] = self.rects.as_slice() {
                    return Ok(vec![(x, y, width, out)]);
                }
                let mut start = 0;
                return Ok(self
                    .rects
                    .iter()
                    .map(|&[x, y, width, height]| {
                        let end = start + (width * height) as usize;
                        let pixels = out[start..end].to_vec();
                        start = end;
                        (x, y, width, pixels)
                    })
                    .collect());
            }
            eprintln!("EGL draw failed, switching to CPU composition");
            shared.lock().unwrap().egl_import = false;
            r.clear_cache()?;
            *renderer = None;
        }
        Ok(self.cpu_replay(out))
    }

    // Only before submission. A failed flip may still own the page.
    fn gpu_failure(
        &self,
        renderer: &mut Option<Renderer>,
        shared: &crate::Shared,
        importing: bool,
        err: io::Error,
    ) -> io::Result<Vec<(u32, u32, u32, Vec<u32>)>> {
        if importing
            || self
                .windows
                .iter()
                .any(|win| win.frame.pixels.get().is_none())
        {
            return Err(err);
        }
        eprintln!("{err}, disabling EGL and redrawing CPU snapshots");
        shared.lock().unwrap().egl_import = false;
        *renderer = None;
        Ok(self.cpu_replay(Vec::new()))
    }

    fn cpu_replay(&self, mut out: Vec<u32>) -> Vec<(u32, u32, u32, Vec<u32>)> {
        let (w, h) = (self.size.width, self.size.height);
        out.resize(w as usize * h as usize, 0);
        out.fill(0);
        for win in &self.windows {
            for (i, &pixel) in win.frame.cpu().iter().enumerate() {
                let x = win.x + (i % win.w as usize) as i32;
                let y = win.y + (i / win.w as usize) as i32;
                if (x as u32) < w && (y as u32) < h {
                    let dst = &mut out[y as usize * w as usize + x as usize];
                    *dst = super::over(pixel, *dst);
                }
            }
        }
        vec![(0, 0, w, out)]
    }

    #[cfg(test)]
    fn full_pixels(&self, renderer: &mut Option<Renderer>) -> Vec<u32> {
        assert_eq!(self.rects, [[0, 0, self.size.width, self.size.height]]);
        self.draw_patches(renderer, None, &crate::Shared::default(), None)
            .unwrap()
            .pop()
            .unwrap()
            .3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_failure_only_replays_complete_cpu_snapshots() {
        let shared = crate::Shared::default();
        shared.lock().unwrap().egl_import = true;
        let mut d = Display::default();
        d.size = Size {
            width: 3,
            height: 2,
        };
        d.insert_window(1, 1, 1, 0, 2, 2).unwrap();
        let image = crate::Image {
            id: 1,
            w: 2,
            h: 2,
            pixels: vec![1, 2, 3, 4],
        };
        d.execute(1, 8, &[1, 1], Some(&image)).unwrap();
        let mut scene = d.egl_scene(true).unwrap();
        scene.rects = vec![[1, 0, 1, 1]];
        let fail = |s: &Scene, importing| {
            s.gpu_failure(
                &mut None,
                &shared,
                importing,
                io::ErrorKind::TimedOut.into(),
            )
        };
        assert!(fail(&scene, true).is_err());
        assert!(shared.lock().unwrap().egl_import);
        assert_eq!(fail(&scene, false).unwrap(), vec![(0, 0, 3, d.desktop())]);
        assert!(!shared.lock().unwrap().egl_import);
        scene.windows[0].frame = Arc::new(WindowFrame {
            len: 4,
            pixels: Default::default(),
        });
        assert!(fail(&scene, false).is_err());
    }

    #[test]
    fn fragmented_updates_discard_the_baseline() {
        let frame = Arc::new(vec![0; 2 * (MAX_SPANS + 1)].into());
        let mut changes = Some(Changes::from_frame(&frame));
        for i in 0..MAX_SPANS {
            record(&mut changes, 2 * i..2 * i + 1);
        }
        assert!(changes.is_some());
        record(&mut changes, 2 * MAX_SPANS..2 * MAX_SPANS + 1);
        assert!(changes.is_none());
    }

    #[test]
    fn reject_regular_files_and_invalid_extents() {
        let file = x12_wire::shm::seal(&[0; 64]).unwrap();
        for (w, h, pitch) in [(0, 1, 4), (4, 4, 12), (4, 4, 17), (4, 5, 16), (4, 4, 16)] {
            assert_eq!(validate(&file, w, h, pitch), Err(2));
        }
    }

    fn verify_occlusion(renderer: &mut Option<Renderer>) {
        let mut d = Display::default();
        d.size = Size {
            width: 32,
            height: 24,
        };
        d.track_damage();
        let mut image = crate::Image {
            id: 1,
            w: 32,
            h: 24,
            pixels: vec![0x112233; 32 * 24],
        };
        d.insert_window(1, 1, 0, 0, 32, 24).unwrap();
        d.execute(1, 8, &[1, 1], Some(&image)).unwrap();
        let mut check = |d: &mut Display, expected| {
            let result = d.egl_scene(true).unwrap().full_pixels(renderer);
            assert_eq!(result, d.desktop());
            let ctx = renderer.as_ref().unwrap().ctx.as_ptr();
            assert_eq!(unsafe { x12_comp_drawn_pixels(ctx) }, expected);
            renderer.as_ref().unwrap().uploaded_bytes()
        };
        for (owner, x, y) in [(2, 4, 3), (3, 12, 8), (4, -5, -4)] {
            d.insert_window(owner, 1, x, y, 16, 12).unwrap();
            let top = crate::Image {
                id: 1,
                w: 16,
                h: 12,
                pixels: vec![owner * 0x192827; 16 * 12],
            };
            d.execute(owner, 8, &[1, 1], Some(&top)).unwrap();
            check(&mut d, 32 * 24);
        }
        d.insert_window(5, 1, 0, 0, 32, 24).unwrap();
        image.pixels.fill(0xff0000);
        d.execute(5, 8, &[1, 1], Some(&image)).unwrap();
        let before = check(&mut d, 32 * 24);
        image.pixels[5 * 32 + 7] = 0x80ff0000;
        d.execute(5, 8, &[1, 1], Some(&image)).unwrap();
        assert_eq!(check(&mut d, 2 * 32 * 24), before + 4);
        // A second translucent pixel must keep the background visible
        // when the original one is restored. Only upload the edited pixels.
        image.pixels[1] = 0xff000000;
        d.execute(5, 8, &[1, 1], Some(&image)).unwrap();
        assert_eq!(check(&mut d, 2 * 32 * 24), before + 8);
        image.pixels[5 * 32 + 7] = 0xff0000;
        d.execute(5, 8, &[1, 1], Some(&image)).unwrap();
        assert_eq!(check(&mut d, 2 * 32 * 24), before + 12);
        image.pixels[1] = 0xff0000;
        d.execute(5, 8, &[1, 1], Some(&image)).unwrap();
        assert_eq!(check(&mut d, 32 * 24), before + 16);

        // A grid exceeds the piece budget. Extra work must preserve the image.
        for owner in 2..=5 {
            d.disconnect(owner);
        }
        for owner in 6..=14 {
            let (x, y, w, h) = if owner == 6 {
                (0, 10, 32, 1)
            } else {
                ((owner as i32 - 6) * 3, 0, 1, 24)
            };
            d.insert_window(owner, 1, x, y, w, h).unwrap();
            let line = crate::Image {
                id: 1,
                w,
                h,
                pixels: vec![owner * 0x12345; (w * h) as usize],
            };
            d.execute(owner, 8, &[1, 1], Some(&line)).unwrap();
        }
        let result = d.egl_scene(true).unwrap().full_pixels(renderer);
        assert_eq!(result, d.desktop());
        let ctx = renderer.as_ref().unwrap().ctx.as_ptr();
        assert!(unsafe { x12_comp_drawn_pixels(ctx) } > 32 * 24);
    }

    fn verify_regions(renderer: &mut Option<Renderer>) {
        let mut d = Display::default();
        d.size = Size {
            width: 41,
            height: 151,
        };
        d.track_damage();
        let mut screen = vec![0; 41 * 151];
        let mut check = |d: &mut Display, expected: &[[u32; 4]]| {
            let scene = d.egl_scene(false).unwrap();
            assert_eq!(scene.rects, expected);
            let patches = scene
                .draw_patches(renderer, None, &crate::Shared::default(), None)
                .unwrap();
            assert!(renderer.is_some());
            assert_eq!(patches.len(), expected.len());
            for ((x, y, w, data), &[px, py, pw, ph]) in patches.into_iter().zip(expected) {
                assert_eq!((x, y, w, data.len()), (px, py, pw, (pw * ph) as usize));
                for (dy, row) in data.chunks_exact(w as usize).enumerate() {
                    let at = (dy + y as usize) * 41 + x as usize;
                    screen[at..at + row.len()].copy_from_slice(row);
                }
            }
            assert_eq!(screen, d.desktop());
        };
        let mut bottom = crate::Image {
            id: 1,
            w: 41,
            h: 151,
            pixels: vec![0x112233; 41 * 151],
        };
        d.insert_window(1, 1, 0, 0, 41, 151).unwrap();
        d.execute(1, 8, &[1, 1], Some(&bottom)).unwrap();
        check(&mut d, &[[0, 0, 41, 151]]);
        check(&mut d, &[]);
        let top = crate::Image {
            id: 1,
            w: 13,
            h: 9,
            pixels: vec![0x8080ff15; 13 * 9],
        };
        d.insert_window(2, 1, -2, 1, 13, 9).unwrap();
        d.execute(2, 8, &[1, 1], Some(&top)).unwrap();
        check(&mut d, &[[0, 1, 11, 9]]);
        // Two different strides in the packed result. The first patch
        // must also blend the unchanged translucent foreground.
        bottom.pixels[2 * 41 + 3] = 0xff0011;
        bottom.pixels[55 * 41 + 20..55 * 41 + 29].fill(0xabcdef);
        d.execute(1, 8, &[1, 1], Some(&bottom)).unwrap();
        check(&mut d, &[[3, 2, 1, 1], [20, 55, 9, 1]]);
        d.wm.set_focus(Some((2, 1)));
        assert!(d.move_focus(21, 20, false));
        check(&mut d, &[[0, 1, 11, 9], [19, 21, 13, 9]]);
        d.disconnect(2);
        check(&mut d, &[[19, 21, 13, 9]]);
        for y in (0..=128).step_by(2) {
            bottom.pixels[y * 41 + 7] = 0x123456;
        }
        d.execute(1, 8, &[1, 1], Some(&bottom)).unwrap();
        check(&mut d, &[[7, 0, 1, 129]]);
        d.disconnect(1);
        check(&mut d, &[[0, 0, 41, 151]]);
    }

    #[test]
    fn egl_matches_cpu_on_clipped_layers_and_reuse() {
        let mut renderer = Some(Renderer::open(None).expect("surfaceless GLES 3.1"));
        let mut d = Display::default();
        d.size = Size {
            width: 37,
            height: 23,
        };
        for (owner, x, y) in [(1, 0, 0), (2, -3, 1), (3, 20, -2)] {
            d.insert_window(owner, 1, x, y, 33, 21).unwrap();
            let im = crate::Image {
                id: 1,
                w: 33,
                h: 21,
                pixels: (0..33 * 21u32)
                    .map(|i| ((i % 256) << 24) | ((i * 701 + owner * 0x193827) & 0xffffff))
                    .collect(),
            };
            d.execute(owner, 8, &[1, 1], Some(&im)).unwrap();
        }
        let expected = d.desktop();
        let scene = d.egl_scene(true).unwrap();
        d.disconnect(2);
        assert_eq!(scene.full_pixels(&mut renderer), expected);
        assert_eq!(renderer.as_ref().unwrap().uploads(), 3);
        assert_eq!(scene.full_pixels(&mut None), expected);
        assert_eq!(
            d.egl_scene(true).unwrap().full_pixels(&mut renderer),
            d.desktop()
        );
        assert_eq!(renderer.as_ref().unwrap().uploads(), 3);
        assert_eq!(renderer.as_ref().unwrap().cache.len(), 2);
        drop(scene);

        let check = |d: &mut Display, renderer: &mut Option<Renderer>, uploads| {
            let pixels = d.egl_scene(true).unwrap().full_pixels(renderer);
            assert_eq!(pixels, d.desktop());
            assert_eq!(renderer.as_ref().unwrap().uploads(), uploads);
        };
        d.stack.reverse();
        d.stack[0].x = -1;
        check(&mut d, &mut renderer, 3);

        // No other strong reference remains. Arc::make_mut must still
        // invalidate the cached frame when just one pixel changes.
        let mut im = crate::Image {
            id: 1,
            w: 33,
            h: 21,
            pixels: vec![0x112233; 33 * 21],
        };
        d.execute(
            1,
            x12_wire::PRESENT_DAMAGE,
            &[1, 1, 33, 21, 1, 1, 5, 4, 1, 1],
            Some(&im),
        )
        .unwrap();
        check(&mut d, &mut renderer, 4);
        assert_eq!(
            renderer.as_ref().unwrap().uploaded_bytes(),
            3 * 33 * 21 * 4 + 4
        );
        check(&mut d, &mut renderer, 4);

        // Reuse a window ID between draws and replace its entire contents.
        d.execute(1, 9, &[1], None).unwrap();
        d.insert_window(1, 1, 0, 0, 33, 21).unwrap();
        im.pixels.fill(0xabcdef);
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        check(&mut d, &mut renderer, 5);

        // Two disjoint edits and a later overlap arrive before a single draw.
        let patch = |d: &mut Display, im: &crate::Image, x, width| {
            d.execute(
                1,
                x12_wire::PRESENT_DAMAGE,
                &[1, 1, 33, 21, 1, 1, x, 0, width, 1],
                Some(im),
            )
            .unwrap();
        };
        let bytes = renderer.as_ref().unwrap().uploaded_bytes();
        im.pixels[10..14].fill(1);
        patch(&mut d, &im, 10, 4);
        im.pixels[1] = 2;
        patch(&mut d, &im, 0, 5);
        im.pixels[12..16].fill(3);
        patch(&mut d, &im, 12, 4);
        check(&mut d, &mut renderer, 7);
        assert_eq!(renderer.as_ref().unwrap().uploaded_bytes(), bytes + 7 * 4);

        // A full Present with the same pixels needs no data transfer.
        d.track_damage();
        d.patches(true);
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        check(&mut d, &mut renderer, 7);
        im.pixels[32] = 4;
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        check(&mut d, &mut renderer, 8);
        assert_eq!(renderer.as_ref().unwrap().uploaded_bytes(), bytes + 8 * 4);

        // A skipped snapshot breaks the baseline. The next patch must not
        // leave pixels from the skipped draw stale.
        im.pixels[6] = 5;
        patch(&mut d, &im, 6, 1);
        drop(d.egl_scene(true).unwrap());
        im.pixels[7] = 6;
        patch(&mut d, &im, 7, 1);
        check(&mut d, &mut renderer, 9);
        assert_eq!(
            renderer.as_ref().unwrap().uploaded_bytes(),
            bytes + (8 + 33 * 21) * 4
        );

        // One layer fits. The other streams through the scratch buffer.
        renderer.as_mut().unwrap().cache_limit = 33 * 21 * 4;
        check(&mut d, &mut renderer, 10);
        check(&mut d, &mut renderer, 11);
        assert_eq!(renderer.as_ref().unwrap().cache.len(), 1);
        d.disconnect(1);
        d.disconnect(3);
        check(&mut d, &mut renderer, 11);
        assert!(renderer.as_ref().unwrap().cache.is_empty());
        d.output = Some((d.size, 5, 4));
        assert!(d.egl_scene(true).is_none());
        renderer.as_mut().unwrap().cache_limit = CACHE_BYTES;
        verify_regions(&mut renderer);
        verify_occlusion(&mut renderer);
    }
}

#[cfg(test)]
fn verify_scanout_pages(node: &std::ffi::OsStr) {
    use std::os::unix::fs::MetadataExt;
    let device = File::options().read(true).write(true).open(node).unwrap();
    let mut r = Renderer::open(Some(device)).expect("physical GLES renderer");
    let mut d = Display::default();
    // Exercise padding at the right edge and workgroups crossing both edges.
    d.size = Size {
        width: 641,
        height: 401,
    };
    assert!(r.enable_output(d.size, false));
    let mut renderer = Some(r);
    d.track_damage();
    let mut bg = crate::Image {
        id: 1,
        w: 641,
        h: 401,
        pixels: (0..641 * 401).map(|n| (n * 53) & 0xffffff).collect(),
    };
    let fg = crate::Image {
        id: 1,
        w: 47,
        h: 31,
        pixels: vec![0x8042cafe; 47 * 31],
    };
    #[cfg(feature = "kms")]
    let card = std::env::var_os("X12_EGL_TEST_CARD")
        .map(|path| File::options().read(true).write(true).open(path).unwrap());
    #[cfg(feature = "kms")]
    let mut page_pitch = 0;
    let mut pages = Vec::new();
    let mut checked = 0;
    for step in 0..7 {
        match step {
            0 => (), // An empty desktop must also be initialized.
            1 => {
                d.insert_window(1, 1, 0, 0, 641, 401).unwrap();
                d.execute(1, 8, &[1, 1], Some(&bg)).unwrap();
            }
            2 => {
                d.insert_window(2, 1, -3, 16, 47, 31).unwrap();
                d.execute(2, 8, &[1, 1], Some(&fg)).unwrap();
            }
            3 => {
                bg.pixels[18 * 641 + 4] ^= 0xffffff;
                bg.pixels[641 * 401 - 1] ^= 0xffffff;
                d.execute(1, 8, &[1, 1], Some(&bg)).unwrap();
            }
            4 => d.disconnect(2),
            _ => {
                bg.pixels[step] ^= 0xffffff;
                d.execute(1, 8, &[1, 1], Some(&bg)).unwrap();
            }
        }
        let expected = d.desktop();
        let scene = d.egl_scene(false).unwrap();
        let mut submit = |file: &File, pitch: u32, _: Option<&File>| -> io::Result<bool> {
            checked += 1;
            #[cfg(feature = "kms")]
            {
                page_pitch = pitch;
            }
            #[cfg(feature = "kms")]
            if let Some(card) = &card {
                extern "C" {
                    fn x12_kms_check_page(card: i32, dma: i32, w: u32, h: u32, pitch: u32) -> i32;
                }
                let register = |stride| unsafe {
                    x12_kms_check_page(card.as_raw_fd(), file.as_raw_fd(), 641, 401, stride)
                };
                assert_eq!(register(640 * 4), 22); // EINVAL before import
                let status = register(pitch);
                if status != 0 {
                    return Err(io::Error::from_raw_os_error(status));
                }
                eprintln!("KMS registered and removed page {step} pitch={pitch}");
            }
            let index = step % 2;
            let inode = file.metadata()?.ino();
            if step < 2 {
                pages.push(file.try_clone()?);
                if step == 1 {
                    assert_ne!(inode, pages[0].metadata()?.ino());
                }
            }
            assert_eq!(inode, pages[index].metadata()?.ino());
            let actual = std::process::Command::new("python3")
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../tests/egl-output.py"
                ))
                .args(["641", "401", &pitch.to_string()])
                .stdin(file.try_clone()?)
                .stderr(std::process::Stdio::inherit())
                .output()?;
            assert!(actual.status.success());
            assert_eq!(actual.stdout.len(), expected.len() * 4);
            for (i, (a, b)) in actual.stdout.chunks_exact(4).zip(&expected).enumerate() {
                assert_eq!(a, (b | 0xff000000).to_le_bytes(), "step {step} pixel {i}");
            }
            // Simulate a definite rejection on the last single-pixel edit.
            Ok(step != 6)
        };
        let patches = scene
            .draw_patches(
                &mut renderer,
                None,
                &crate::Shared::default(),
                Some(&mut submit),
            )
            .unwrap();
        if step == 6 {
            assert_eq!(patches.len(), 1);
            assert!(patches[0].3 == expected);
        } else {
            assert!(patches.is_empty());
        }
        assert!(renderer.is_some());
    }
    assert_eq!(checked, 7);

    #[cfg(feature = "kms")]
    {
        // Real i915 DMA-BUF, simulated flip outcomes. Use an unrelated
        // ordinary frame to catch restoration of stale client pixels.
        let shared = crate::Shared::default();
        let baseline = crate::Image {
            id: 1,
            w: 641,
            h: 401,
            pixels: vec![0x776655; 641 * 401],
        };
        {
            let mut display = shared.lock().unwrap();
            display.set_output(d.size, 1, 1).unwrap();
            display.prime_i915 = true;
            display.insert_window(1, 1, 0, 0, 641, 401).unwrap();
            display.execute(1, 8, &[1, 1], Some(&baseline)).unwrap();
        }
        crate::prime::check(&pages[0], 641, 401, page_pitch, true).unwrap();
        let r = renderer.as_mut().unwrap();
        r.direct(&shared, (1, 1), &pages[0], page_pitch, || Ok(Ok(())))
            .unwrap()
            .unwrap();
        assert_eq!(
            r.direct(&shared, (1, 1), &pages[1], page_pitch, || Ok(Err(1)))
                .unwrap(),
            Err(1)
        );
        if std::env::var_os("X12_EGL_TEST_SNAPSHOT").is_some() {
            let saved = &r.cache[&(1, 1)];
            let mut captured = vec![0u32; bg.pixels.len()];
            assert_ne!(
                unsafe { x12_comp_snapshot(saved.buffer, captured.as_mut_ptr(), captured.len()) },
                0
            );
            for (i, (actual, expected)) in captured.iter().zip(&bg.pixels).enumerate() {
                assert_eq!(
                    actual,
                    expected,
                    "direct snapshot pixel ({}, {})",
                    i % 641,
                    i / 641
                );
            }
            eprintln!("PASS: independent GPU snapshot readback before overlay");
        }
        let mut display = shared.lock().unwrap();
        display.insert_window(2, 1, -3, 16, 47, 31).unwrap();
        display.execute(2, 8, &[1, 1], Some(&fg)).unwrap();
        assert!(!display.prime_target(1, 1));
        d.insert_window(2, 1, -3, 16, 47, 31).unwrap();
        d.execute(2, 8, &[1, 1], Some(&fg)).unwrap();
        let actual = display.egl_scene(true).unwrap().full_pixels(&mut renderer);
        let expected = d.desktop();
        assert_eq!(actual.len(), expected.len());
        for (i, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
            assert_eq!(
                actual,
                expected,
                "direct overlay pixel ({}, {})",
                i % 641,
                i / 641
            );
        }
        display.disconnect(2);
        let actual = display.egl_scene(true).unwrap().full_pixels(&mut renderer);
        assert_eq!(actual.len(), bg.pixels.len());
        for (i, (actual, expected)) in actual.iter().zip(&bg.pixels).enumerate() {
            assert_eq!(
                actual,
                expected,
                "direct exposure pixel ({}, {})",
                i % 641,
                i / 641
            );
        }
        assert!(display.stack[0]
            .frame
            .as_ref()
            .unwrap()
            .pixels
            .get()
            .is_none());
        assert!(renderer.is_some());
        eprintln!("PASS: retained direct XRGB, rejected replacement, overlay and exposure (simulated flips)");
        // Keep the same GPU-only source while clipping, expanding and
        // restoring the output. Verify the exported pages independently.
        for (width, height) in [(640u32, 400u32), (1366, 768), (641, 401)] {
            eprintln!("Testing GPU resize {width}x{height}");
            let size = Size { width, height };
            assert!(renderer.as_mut().unwrap().enable_output(size, false));
            display.resize_output(size);
            let scene = display.egl_scene(false).unwrap();
            assert_eq!(scene.rects, [[0, 0, width, height]]);
            let mut checked = false;
            let mut verify = |file: &File, pitch: u32, _: Option<&File>| -> io::Result<bool> {
                if let Some(card) = &card {
                    extern "C" {
                        fn x12_kms_check_page(
                            card: i32,
                            dma: i32,
                            w: u32,
                            h: u32,
                            pitch: u32,
                        ) -> i32;
                    }
                    assert_eq!(
                        unsafe {
                            x12_kms_check_page(
                                card.as_raw_fd(),
                                file.as_raw_fd(),
                                width,
                                height,
                                pitch,
                            )
                        },
                        0
                    );
                    eprintln!("KMS registered and removed resized {width}x{height} pitch={pitch}");
                }
                let actual = std::process::Command::new("python3")
                    .arg(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../tests/egl-output.py"
                    ))
                    .args([width.to_string(), height.to_string(), pitch.to_string()])
                    .stdin(file.try_clone()?)
                    .stderr(std::process::Stdio::inherit())
                    .output()?;
                assert!(actual.status.success());
                assert_eq!(actual.stdout.len(), (width * height * 4) as usize);
                for (i, pixel) in actual.stdout.chunks_exact(4).enumerate() {
                    let (x, y) = (i % width as usize, i / width as usize);
                    let expected = if x < 641 && y < 401 {
                        bg.pixels[y * 641 + x]
                    } else {
                        0
                    };
                    assert_eq!(
                        pixel,
                        (expected | 0xff000000).to_le_bytes(),
                        "output pixel {i}"
                    );
                }
                checked = true;
                Ok(true)
            };
            let patches = scene
                .draw_patches(
                    &mut renderer,
                    None,
                    &crate::Shared::default(),
                    Some(&mut verify),
                )
                .unwrap();
            assert!(checked && patches.is_empty());
            assert!(display.stack[0]
                .frame
                .as_ref()
                .unwrap()
                .pixels
                .get()
                .is_none());
            eprintln!("PASS: resized GPU output {width}x{height}, retained window, no modeset");
        }
    }

    // An uncertain completion must abort without retry or CPU recovery.
    let mut attempts = 0;
    let mut timeout = |_: &File, _: u32, _: Option<&File>| -> io::Result<bool> {
        attempts += 1;
        Err(io::ErrorKind::TimedOut.into())
    };
    let error = d
        .egl_scene(true)
        .unwrap()
        .draw_patches(
            &mut renderer,
            None,
            &crate::Shared::default(),
            Some(&mut timeout),
        )
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(attempts, 1);
    eprintln!("PASS: simulated flip timeout propagated after one submission");
    eprintln!(
        "PASS: two GBM pages, 7 frames at 641x401 and simulated rejection recovery (no KMS flip)"
    );
}

#[test]
fn egl_socket_output() {
    // The Python parent owns the temporary directory and stops the display
    // worker after reading the file. Only the test binary exposes this path.
    if let Some(dir) = std::env::var_os("X12_TEST_EGL_DIRECTORY") {
        let root = std::path::Path::new(&dir);
        let file = File::create_new(root.join("pixels")).unwrap();
        crate::demo::render(
            crate::output::Output::Fb(file, [640, 400, 32, 2560]),
            Some(&root.join("session")),
            None,
            None,
            None,
        )
        .unwrap();
        return;
    }
    if let Some(node) = std::env::var_os("X12_EGL_TEST_SCANOUT") {
        verify_scanout_pages(&node);
        return;
    }
    let status = std::process::Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/egl-compose.py"
        ))
        .arg(std::env::current_exe().unwrap())
        .status()
        .unwrap();
    assert!(status.success());
}

// Only the child test binary substitutes sealed BGRA pixels for a driver
// import. Dispatch, clipping, blending, synchronization and replies are real.
#[cfg(test)]
fn fixture() -> bool {
    std::env::var_os("X12_TEST_EGL_DIRECTORY").is_some()
        && std::env::var_os("X12_EGL_TEST_NODE").is_none()
}

#[cfg(test)]
fn fixture_texture(job: &Import) -> u32 {
    use std::os::unix::fs::FileExt;
    extern "C" {
        fn glGenTextures(n: i32, t: *mut u32);
        fn glBindTexture(target: u32, t: u32);
        fn glTexParameteri(target: u32, key: u32, value: i32);
        fn glTexImage2D(
            target: u32,
            level: i32,
            internal: i32,
            w: i32,
            h: i32,
            border: i32,
            format: u32,
            ty: u32,
            p: *const u8,
        );
    }
    let mut rgba = vec![0u8; (job.pitch * job.h) as usize];
    job.file.read_exact_at(&mut rgba, 0).unwrap();
    for p in rgba.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let mut texture = 0;
    unsafe {
        glGenTextures(1, &mut texture);
        glBindTexture(0x0de1, texture);
        glTexParameteri(0x0de1, 0x2801, 0x2600);
        glTexImage2D(
            0x0de1,
            0,
            0x8058,
            job.w as i32,
            job.h as i32,
            0,
            0x1908,
            0x1401,
            rgba.as_ptr(),
        );
    }
    texture
}
