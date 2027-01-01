use super::Image;
#[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod compositor;
mod controls;
mod damage;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod decor;
pub(crate) mod extended;
mod text;
pub(crate) mod wm;
use x12_wire::{HEADER, MAX};

pub(crate) const WIDTH: u32 = 640;
pub(crate) const HEIGHT: u32 = 400;
const WINDOWS: usize = 16;
fn over(src: u32, dst: u32) -> u32 {
    let t = src >> 24;
    if t == 0 {
        return src;
    }
    if t == 255 {
        return dst;
    }
    let channel =
        |shift: u32| (((src >> shift) & 255) * (255 - t) + ((dst >> shift) & 255) * t + 127) / 255;
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}
const TILE: u32 = ((MAX - HEADER) / 4) as u32;

#[test]
#[ignore = "exhaustive release-mode check in CI"]
fn exhaustive_alpha() {
    for alpha in 0..=255u32 {
        for fg in 0..=255u32 {
            for bg in 0..=255u32 {
                // Independent reference: interpolate in floating point.
                // The odd denominator rules out exact half-way ties.
                let reference = |a: u32, b: u32| {
                    (b as f64 + (a as f64 - b as f64) * (alpha as f64 / 255.0)).round() as u32
                };
                let src = ((255 - alpha) << 24) | (fg << 16) | (bg << 8) | (255 - fg);
                let dst = (bg << 16) | (fg << 8) | (255 - bg);
                let expected = (reference(fg, bg) << 16)
                    | (reference(bg, fg) << 8)
                    | reference(255 - fg, 255 - bg);
                assert_eq!(over(src, dst), expected, "alpha={alpha} fg={fg} bg={bg}");
            }
        }
    }
}

// An imported frame can live in the renderer cache until a CPU consumer
// needs it. The allocation identity also pins the baseline for row updates.
#[derive(Clone)]
struct WindowFrame {
    len: usize,
    pixels: std::sync::OnceLock<Vec<u32>>,
}

impl From<Vec<u32>> for WindowFrame {
    fn from(pixels: Vec<u32>) -> Self {
        Self {
            len: pixels.len(),
            pixels: pixels.into(),
        }
    }
}

impl WindowFrame {
    // Recycle only unpinned CPU storage. A new Arc keeps the cache identity
    // distinct from the weak baseline, even when the pixels reuse an address.
    fn snapshot(old: Option<std::sync::Arc<Self>>, source: &[u32]) -> std::sync::Arc<Self> {
        let mut pixels = old
            .and_then(|frame| std::sync::Arc::try_unwrap(frame).ok())
            .and_then(|frame| frame.pixels.into_inner())
            .filter(|pixels| pixels.len() == source.len())
            .unwrap_or_default();
        pixels.clear();
        pixels.extend_from_slice(source);
        std::sync::Arc::new(pixels.into())
    }

    fn cpu(&self) -> &[u32] {
        let pixels = self
            .pixels
            .get()
            .expect("CPU access requires a resident snapshot");
        debug_assert_eq!(pixels.len(), self.len);
        pixels
    }
}

struct Window {
    chrome: controls::State,
    generation: u64,
    owner: u32,
    id: u32,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    mask: u32,
    title: u32,
    layout_origin: Option<(u32, u32)>,
    pending: Option<(u32, u32)>,
    layout_wait: Option<std::time::Instant>,
    frame: Option<std::sync::Arc<WindowFrame>>,
    #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
    changes: Option<compositor::Changes>,
    buffer: (u32, u32),
    ratio: (u32, u32),
}

#[derive(Default)]
pub struct Display {
    clipboard: Option<(u32, Vec<u8>)>,
    pub(crate) output: Option<(Size, u32, u32)>,
    pub(crate) layout: Option<extended::Layout>,
    pub(crate) kms_feedback: bool,
    #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
    pub(crate) egl_import: bool,
    #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
    pub(crate) egl_pending: Option<compositor::Import>,
    #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
    pub(crate) egl_reads: Vec<compositor::Readback>,
    #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
    pub(crate) prime: Option<std::sync::mpsc::SyncSender<super::prime::Request>>,
    #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
    pub(crate) prime_syncobj: bool,
    #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
    pub(crate) prime_i915: bool,
    pub(crate) waiting: Vec<Flip>,
    pub(crate) damage: Option<damage::Damage>,
    pub(crate) size: Size,
    #[cfg(unix)]
    pub(crate) controller: crate::manager::Controller,
    pub(crate) decorated: bool,
    pub(crate) slots: Vec<(u32, u32)>,
    overlay: Option<([u32; 6], Vec<[u32; 5]>)>,
    stack: Vec<Window>,
    generation: u64,
    pub(crate) wm: wm::Policy,
}

pub(crate) struct Flip {
    pub key: x12_wire::presentation::Submission,
    pub timeline: std::sync::Arc<std::sync::Mutex<x12_wire::presentation::Timeline>>,
    pub data: Vec<u8>,
}

impl Flip {
    pub fn finish(self, display: &Display, shown: bool) {
        use x12_wire::presentation::{Event, Outcome};
        let outcome = if shown {
            Outcome::Presented
        } else {
            Outcome::Dropped
        };
        if self
            .timeline
            .lock()
            .unwrap()
            .notify(Event::FrameDone(self.key, outcome))
            .is_err()
        {
            #[cfg(unix)]
            display.wm.shutdown(self.key.session);
            return;
        }
        display
            .wm
            .feedback(self.key.session, if shown { 3 } else { 4 }, self.data);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Size {
    pub width: u32,
    pub height: u32,
}

impl Default for Size {
    fn default() -> Self {
        Self {
            width: WIDTH,
            height: HEIGHT,
        }
    }
}

impl Size {
    pub fn image_pixels(self) -> u64 {
        (u64::from(self.width) * u64::from(self.height))
            .max(u64::from(super::LIMIT).pow(2))
            .min(u64::from(u32::MAX))
    }
    pub fn fits(self, x: u32, y: u32, w: u32, h: u32) -> bool {
        x < self.width
            && y < self.height
            && w > 0
            && h > 0
            && w <= self.width - x
            && h <= self.height - y
    }
    pub fn image_limit(self) -> u32 {
        super::LIMIT.max(self.width).max(self.height)
    }
}

impl Window {
    fn propose(&mut self, width: u32, height: u32) {
        self.pending = Some((width, height));
        self.layout_wait = Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
    }
}

impl Display {
    pub fn configure_output(&mut self, native: Size) -> std::io::Result<()> {
        let bad = || std::io::Error::other("X12_OUTPUT_SCALE must be a ratio from 1/1 to 4/1");
        let (n, d) = match std::env::var_os("X12_OUTPUT_SCALE") {
            None => (1u32, 1u32),
            Some(value) => {
                let (n, d) = value
                    .to_str()
                    .and_then(|s| s.split_once('/'))
                    .ok_or_else(bad)?;
                (n.parse().map_err(|_| bad())?, d.parse().map_err(|_| bad())?)
            }
        };
        self.set_output(native, n, d).ok_or_else(bad)
    }

    fn set_output(&mut self, native: Size, n: u32, d: u32) -> Option<()> {
        if d == 0 || n < d || u64::from(n) > 4 * u64::from(d) {
            return None;
        }
        self.output = Some((native, n, d));
        let (x, y) = self.logical_point(native.width - 1, native.height - 1);
        self.size = Size {
            width: x + 1,
            height: y + 1,
        };
        Some(())
    }

    #[cfg(feature = "kms")]
    pub(crate) fn resize_output(&mut self, native: Size) {
        let (_, n, d) = self.output.expect("configured KMS output");
        self.set_output(native, n, d).expect("existing scale");
        self.cancel_drag();
        self.track_damage();
        // Live-scale subscribers can query the new dimensions via GetOutput.
        self.wm.scale_changed(n, d);
    }

    pub(crate) fn change_scale(&mut self, ratio: &str) -> Option<()> {
        let (native, old_n, old_d) = self.output?;
        let (n, d) = ratio.split_once('/')?;
        let (n, d) = (n.parse::<u32>().ok()?, d.parse::<u32>().ok()?);
        if d == 0 || self.decorated || self.layout.is_some() {
            return None;
        }
        if u64::from(n) * u64::from(old_d) == u64::from(old_n) * u64::from(d) {
            return Some(());
        }
        self.set_output(native, n, d)?;
        self.cancel_drag();
        if self.damage.is_some() {
            self.track_damage();
        }
        self.wm.scale_changed(n, d);
        Some(())
    }

    pub fn native(&self) -> Size {
        self.output.map_or(self.size, |o| o.0)
    }
    #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn prime_target(&self, owner: u32, window: u32) -> bool {
        let [w] = self.stack.as_slice() else {
            return false;
        };
        w.owner == owner
            && w.id == window
            && w.frame.is_some()
            && (!self.prime_i915 || w.buffer == (w.w, w.h))
            && !w.chrome.hidden
            && !self.decorated
            && self.overlay.is_none()
            && self.waiting.is_empty()
            && self.output.is_some_and(|(size, n, d)| {
                n == d && (w.x, w.y, w.w, w.h) == (0, 0, size.width, size.height)
            })
    }
    pub fn logical_point(&self, x: u32, y: u32) -> (u32, u32) {
        if let Some(layout) = self.layout {
            return layout.hit(x, y);
        }
        let Some((_, n, d)) = self.output else {
            return (x, y);
        };
        let scale = x12_wire::scale::Scale::new(n, d).unwrap();
        let hit = |p: u32| scale.hit(i64::from(p)).unwrap() as u32;
        (hit(x), hit(y))
    }

    fn supersede(&mut self, owner: u32, surface: u32) {
        if let Some(i) = self
            .waiting
            .iter()
            .position(|p| p.key.session == owner && p.key.surface == surface)
        {
            self.waiting.remove(i).finish(self, false);
        }
    }
    // Expire the layout barrier only. A late matching Present is still legal.
    #[cfg(unix)]
    pub(crate) fn expire_layout_wait(&mut self, now: std::time::Instant) {
        for w in &mut self.stack {
            if w.layout_wait.is_some_and(|end| end <= now) {
                w.layout_wait = None;
                w.layout_origin = None;
            }
        }
    }
    #[cfg(unix)]
    pub(crate) fn layout_deadline(&self) -> Option<std::time::Instant> {
        self.stack.iter().filter_map(|w| w.layout_wait).min()
    }
    #[cfg(unix)]
    fn tiled(&self) -> impl Iterator<Item = &Window> {
        self.stack.iter().filter(|w| {
            w.frame.is_some()
                && !w.chrome.hidden
                && w.mask & 4 != 0
                && w.chrome.restore.is_none()
                && (w.pending.is_none() || w.layout_wait.is_some())
        })
    }
    #[cfg(unix)]
    pub(crate) fn layout_targets(&self) -> Option<Vec<u64>> {
        self.tiled()
            .map(|w| w.pending.is_none().then_some(w.generation))
            .collect()
    }
    #[cfg(unix)]
    pub(crate) fn apply_layout(&mut self, ids: &[u64], rects: &[[u32; 4]]) -> bool {
        if self.layout_targets().as_deref() != Some(ids)
            || ids.len() != rects.len()
            || self.tiled().zip(rects).any(|(w, &[x, y, width, height])| {
                height < w.title || !self.size.fits(x, y, width, height)
            })
        {
            return false;
        }
        self.cancel_drag();
        let mut delivered = true;
        for (&id, &[x, y, width, height]) in ids.iter().zip(rects) {
            let w = self.stack.iter_mut().find(|w| w.generation == id).unwrap();
            if (w.w, w.h) == (width, height) {
                w.x = x as i32;
                w.y = y as i32;
            } else if self.wm.emit((w.owner, w.id), 3, width, height) {
                w.propose(width, height);
                w.layout_origin = Some((x, y));
            } else {
                delivered = false;
            }
        }
        delivered
    }
    pub(crate) fn check_create(
        &self,
        owner: u32,
        id: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
    ) -> Result<(), u32> {
        if id == 0
            || !self.size.fits(x, y, w, h)
            || self
                .stack
                .iter()
                .any(|win| win.owner == owner && win.id == id)
        {
            return Err(2);
        }
        if self.stack.iter().filter(|win| win.owner == owner).count() >= WINDOWS {
            return Err(3);
        }
        Ok(())
    }
    pub(crate) fn insert_window(
        &mut self,
        owner: u32,
        id: u32,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> Result<(), u32> {
        // Widen before adding untrusted dimensions. Accepted origins are
        // consequently bounded by the display and one window extent.
        if !self.size.fits(0, 0, w, h)
            || x >= self.size.width as i32
            || y >= self.size.height as i32
            || i64::from(x) + i64::from(w) <= 0
            || i64::from(y) + i64::from(h) <= 0
        {
            return Err(2);
        }
        self.check_create(owner, id, 0, 0, w, h)?;
        self.generation = self.generation.checked_add(1).ok_or(3u32)?;
        self.stack.push(Window {
            chrome: Default::default(),
            generation: self.generation,
            owner,
            id,
            x,
            y,
            w,
            h,
            mask: 0,
            title: 0,
            layout_origin: None,
            pending: None,
            layout_wait: None,
            frame: None,
            #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
            changes: None,
            buffer: (w, h),
            ratio: (1, 1),
        });
        Ok(())
    }
    pub fn execute(
        &mut self,
        owner: u32,
        op: u16,
        args: &[u32],
        image: Option<&Image>,
    ) -> Result<Vec<u32>, u32> {
        match (op, args) {
            (6, []) => {
                return Ok(vec![
                    self.size.width,
                    self.size.height,
                    WINDOWS as u32,
                    TILE,
                ])
            }
            (7, &[id, x, y, w, h]) => {
                self.check_create(owner, id, x, y, w, h)?;
                self.insert_window(owner, id, x as i32, y as i32, w, h)?;
            }
            (x12_wire::GET_OUTPUT, []) => {
                let (size, n, d) = self.output.unwrap_or((self.size, 1, 1));
                return Ok(vec![size.width, size.height, n, d]);
            }
            (8, &[id, source])
            | (x12_wire::PRESENT_SCALED, &[id, source, _, _, _, _])
            | (x12_wire::PRESENT_DAMAGE, &[id, source, _, _, _, _, ..]) => {
                let win = self
                    .stack
                    .iter_mut()
                    .find(|win| win.owner == owner && win.id == id)
                    .ok_or(4u32)?;
                let im = image.filter(|i| i.id == source).ok_or(4u32)?;
                let logical = if op == 8 {
                    (im.w, im.h)
                } else {
                    let (w, h, n, d) = (args[2], args[3], args[4], args[5]);
                    let s = x12_wire::scale::Scale::new(n, d).ok_or(2u32)?;
                    if n < d
                        || u64::from(n) > 4 * u64::from(d)
                        || s.buffer_pixels(w) != Some(im.w)
                        || s.buffer_pixels(h) != Some(im.h)
                    {
                        return Err(2);
                    }
                    (w, h)
                };
                let ratio = if op == 8 { (1, 1) } else { (args[4], args[5]) };
                let resize = win.pending == Some(logical);
                let mut rects = Vec::new();
                if op == x12_wire::PRESENT_DAMAGE {
                    let tail = &args[6..];
                    if tail.is_empty()
                        || tail.len() % 4 != 0
                        || tail.len() / 4 > x12_wire::MAX_RECTS
                    {
                        return Err(2);
                    }
                    // Validate the complete list before applying a pending resize.
                    for r in tail.chunks_exact(4) {
                        if r[2] == 0 || r[3] == 0 {
                            return Err(2);
                        }
                        let clip = |p: u32, len: u32, max: u32| {
                            let start = i64::from(p as i32);
                            (
                                start.clamp(0, i64::from(max)) as u32,
                                (start + i64::from(len)).clamp(0, i64::from(max)) as u32,
                            )
                        };
                        let (x, right) = clip(r[0], r[2], im.w);
                        let (y, bottom) = clip(r[1], r[3], im.h);
                        if x < right && y < bottom {
                            rects.push([x, y, right, bottom]);
                        }
                    }
                }
                let partial = op == x12_wire::PRESENT_DAMAGE
                    && !resize
                    && win.frame.is_some()
                    && win.buffer == (im.w, im.h)
                    && u64::from(win.ratio.0) * u64::from(ratio.1)
                        == u64::from(ratio.0) * u64::from(win.ratio.1);
                if resize {
                    if let Some(d) = &mut self.damage {
                        d.expose(win);
                    }
                    win.w = logical.0;
                    win.h = logical.1;
                    win.x = win.x.clamp(
                        1 - win.w as i32,
                        self.size.width.saturating_sub(win.w) as i32,
                    );
                    win.y = win.y.clamp(
                        1 - win.h as i32,
                        self.size.height.saturating_sub(win.h) as i32,
                    );
                    win.pending = None;
                    win.layout_wait = None;
                    if let Some((x, y)) = win.layout_origin.take() {
                        win.x = x as i32;
                        win.y = y as i32;
                    }
                    win.finish_transition();
                } else if logical != (win.w, win.h) {
                    return Err(2);
                }
                if win.chrome.hidden {
                    win.chrome.sprite = None;
                }
                let old_buffer = win.buffer;
                win.buffer = (im.w, im.h);
                win.ratio = ratio;
                if partial {
                    for &[x, y, right, bottom] in &rects {
                        if let Some(d) = &mut self.damage {
                            d.region(win, [x, y, right, bottom]);
                        }
                        let pixels = std::sync::Arc::make_mut(win.frame.as_mut().unwrap())
                            .pixels
                            .get_mut()
                            .ok_or(3u32)?;
                        for row in y..bottom {
                            let range = (row * im.w + x) as usize..(row * im.w + right) as usize;
                            #[cfg(all(
                                feature = "egl",
                                target_os = "linux",
                                target_arch = "x86_64"
                            ))]
                            compositor::record_row(
                                &mut win.changes,
                                range.clone(),
                                pixels,
                                &im.pixels,
                            );
                            pixels[range.clone()].copy_from_slice(&im.pixels[range]);
                        }
                    }
                } else {
                    #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
                    if resize
                        || old_buffer != logical
                        || (im.w, im.h) != logical
                        || op == x12_wire::PRESENT_DAMAGE
                        || self.damage.is_none()
                    {
                        win.changes = None;
                    }
                    if let Some(d) = &mut self.damage {
                        if (im.w, im.h) != logical || op == x12_wire::PRESENT_DAMAGE {
                            d.region(win, [0, 0, im.w, im.h]);
                        } else {
                            d.present(win, im, resize || old_buffer != logical);
                        }
                    }
                    win.frame = Some(WindowFrame::snapshot(win.frame.take(), &im.pixels));
                }
                self.supersede(owner, id);
            }
            (9, &[id]) => {
                let index = self
                    .stack
                    .iter()
                    .position(|win| win.owner == owner && win.id == id)
                    .ok_or(4u32)?;
                self.wm.forget(owner, Some(id));
                let removed = self.stack.remove(index);
                self.supersede(owner, id);
                if let Some(d) = &mut self.damage {
                    d.expose(&removed);
                }
            }
            (10 | x12_wire::READ_OUTPUT, &[x, y, w, h]) => {
                let physical = op == x12_wire::READ_OUTPUT;
                if !(if physical { self.native() } else { self.size }).fits(x, y, w, h) {
                    return Err(2);
                }
                if w * h > TILE {
                    return Err(3);
                }
                return Ok(self.compose(Some(owner), x, y, w, h, physical));
            }
            (11, &[id, mask, title]) => {
                let win = self
                    .stack
                    .iter_mut()
                    .find(|w| w.owner == owner && w.id == id)
                    .ok_or(4u32)?;
                if mask > 255 || title > win.h || win.pending.is_some_and(|(_, h)| title > h) {
                    return Err(2);
                }
                if win.chrome.restore.is_some()
                    && (mask & 36 != 36 || title > win.chrome.restore.unwrap().3)
                {
                    return Err(2);
                }
                if mask & 4 == 0 || (mask & 32 == 0 && win.chrome.transition.is_some()) {
                    win.chrome.transition = None;
                    win.layout_origin = None;
                    win.pending = None;
                    win.layout_wait = None;
                    if self.wm.focus == Some((owner, id)) {
                        self.wm.corner = None;
                    }
                }
                if mask & 17 != 17 && self.wm.focus == Some((owner, id)) {
                    self.wm.tracking = false;
                }
                if mask & 32 == 0 {
                    win.chrome.hidden = false;
                }
                if let Some(d) = &mut self.damage {
                    d.full = true;
                }
                if mask & x12_wire::MASK_TEXT == 0 && self.wm.focus == Some((owner, id)) {
                    self.wm.cancel_text();
                }
                self.wm.update_subscription((owner, id), mask);
                win.mask = mask;
                win.title = title;
                if mask == 0 {
                    self.wm.forget(owner, Some(id));
                }
            }
            (6..=11 | 21..=23, _) => return Err(2),
            _ => return Err(1),
        }
        Ok(vec![])
    }

    #[cfg(unix)]
    pub(crate) fn detach_policy(&mut self) {
        self.cancel_drag();
        self.wm.unmanaged = true;
        for w in &mut self.stack {
            w.chrome.hidden = false;
            w.chrome.restore = None;
            w.chrome.transition = None;
            w.layout_origin = None;
        }
    }
    pub fn clipboard(&mut self, owner: u32, write: bool, data: &[u8]) -> Result<Vec<u8>, u32> {
        if self.wm.focus.map(|(session, _)| session) != Some(owner) {
            return Err(4);
        }
        if write {
            if !x12_wire::valid_clipboard(data) {
                return Err(2);
            }
            self.clipboard = (!data.is_empty()).then(|| (owner, data.to_vec()));
            Ok(Vec::new())
        } else if data.is_empty() {
            Ok(self
                .clipboard
                .as_ref()
                .map(|(_, text)| text.clone())
                .unwrap_or_default())
        } else {
            Err(2)
        }
    }

    pub fn disconnect(&mut self, owner: u32) {
        #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
        if self.egl_pending.as_ref().is_some_and(|p| p.owner == owner) {
            self.egl_pending = None;
        }
        if matches!(&self.clipboard, Some((id, _)) if *id == owner) {
            self.clipboard = None;
        }
        self.waiting.retain(|p| p.key.session != owner);
        self.wm.forget(owner, None);
        if let Some(d) = &mut self.damage {
            for w in self.stack.iter().filter(|w| w.owner == owner) {
                d.expose(w);
            }
        }
        self.stack.retain(|win| win.owner != owner);
    }

    // Only the server compositor may request an unfiltered view.
    pub(crate) fn snapshot(&self, viewer: Option<u32>, x: u32, y: u32, w: u32, h: u32) -> Vec<u32> {
        self.compose(viewer, x, y, w, h, false)
    }
    pub(crate) fn compose(
        &self,
        viewer: Option<u32>,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        physical: bool,
    ) -> Vec<u32> {
        let mut out = vec![0; (w * h) as usize];
        if let Some(layout) = self.layout.filter(|_| physical) {
            self.read_pair(layout, viewer, [x, y, w, h], &mut out);
        } else {
            self.compose_layers(&self.stack, viewer, [x, y, w, h], physical, &mut out);
        }
        out
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn compose_full_into(&self, out: &mut [u32]) {
        let Size {
            width: w,
            height: h,
        } = self.native();
        assert_eq!(out.len(), (w * h) as usize);
        if let Some(layout) = self.layout {
            self.read_pair(layout, None, [0, 0, w, h], out);
            return;
        }
        // A full-size opaque base replaces every previous pixel. Check the
        // transparency bytes in bulk before skipping the clear and blend.
        let mut layers = self.stack.as_slice();
        let base = layers
            .first()
            .filter(|win| {
                !win.chrome.hidden
                    && !win.controls()
                    && win.x == 0
                    && win.y == 0
                    && (win.w, win.h) == (w, h)
                    && win.buffer == (w, h)
                    && self.output.is_none_or(|(_, n, d)| n == d)
            })
            .and_then(|win| win.frame.as_deref())
            .map(WindowFrame::cpu)
            .filter(|pixels| pixels.iter().fold(0u32, |a, b| a | b) >> 24 == 0);
        if let Some(pixels) = base {
            out.copy_from_slice(pixels);
            layers = &layers[1..];
        } else {
            out.fill(0);
        }
        self.compose_layers(layers, None, [0, 0, w, h], true, out);
    }

    fn compose_layers(
        &self,
        layers: &[Window],
        viewer: Option<u32>,
        [x, y, w, h]: [u32; 4],
        physical: bool,
        out: &mut [u32],
    ) {
        let scale = self
            .output
            .filter(|&(_, n, d)| physical && n != d)
            .map(|(_, n, d)| x12_wire::scale::Scale::new(n, d).unwrap());
        let edge = |v: i32| scale.map_or(v, |s| s.physical_edge(i64::from(v)).unwrap() as i32);
        for win in layers {
            if win.chrome.hidden {
                continue;
            }
            if viewer.is_some_and(|owner| owner != win.owner) {
                continue;
            }
            let Some(frame) = &win.frame else { continue };
            let frame = frame.cpu();
            let (wx, wy) = (edge(win.x), edge(win.y));
            let (ex, ey) = (edge(win.x + win.w as i32), edge(win.y + win.h as i32));
            let left = (x as i32).max(wx);
            let right = ((x + w) as i32).min(ex);
            if left >= right {
                continue;
            }
            let count = (right - left) as usize;
            let sx = (left - wx) as u32;
            let (bw, bh) = win.buffer;
            let sample = |i: u32, b: u32, extent: i32, origin: i32, logical: u32| {
                if let Some(s) = scale.filter(|_| b == logical) {
                    return (s.hit(i64::from(edge(origin)) + i64::from(i)).unwrap()
                        - i64::from(origin)) as u32;
                }
                ((2 * i + 1) * b) / (2 * extent as u32)
            };
            let cols: Vec<_> = if bw == (ex - wx) as u32 {
                Vec::new()
            } else {
                (sx..sx + count as u32)
                    .map(|i| sample(i, bw, ex - wx, win.x, win.w) as usize)
                    .collect()
            };
            for row in (y as i32).max(wy)..((y + h) as i32).min(ey) {
                let sy = (row - wy) as u32;
                let src = (sample(sy, bh, ey - wy, win.y, win.h) * bw) as usize;
                let dst = ((row as u32 - y) * w + (left as u32 - x)) as usize;
                if cols.is_empty() {
                    let offset = src + sx as usize;
                    for (d, &p) in out[dst..dst + count]
                        .iter_mut()
                        .zip(&frame[offset..offset + count])
                    {
                        *d = over(p, *d);
                    }
                } else {
                    for (d, &col) in out[dst..dst + count].iter_mut().zip(&cols) {
                        *d = over(frame[src + col], *d);
                    }
                }
                if viewer.is_none() && sy < win.title && win.controls() {
                    win.paint_controls(&mut out[dst..dst + count], sx, sy);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn reject_invalid_or_stale_layout_before_moving_any_window() {
        let mut d = Display::default();
        let im = Image {
            id: 1,
            w: 1,
            h: 1,
            pixels: vec![7],
        };
        let add = |d: &mut Display, id| {
            d.execute(1, 7, &[id, 0, 0, 1, 1], None).unwrap();
            d.execute(1, 8, &[id, 1], Some(&im)).unwrap();
            d.execute(1, 11, &[id, 4, 0], None).unwrap();
        };
        add(&mut d, 1);
        add(&mut d, 2);
        let ids = d.layout_targets().unwrap();
        assert!(!d.apply_layout(&ids, &[[10, 0, 1, 1], [WIDTH, 0, 1, 1]]));
        assert_eq!(d.stack[0].x, 0);
        d.execute(1, 9, &[2], None).unwrap();
        add(&mut d, 2);
        assert!(!d.apply_layout(&ids, &[[10, 0, 1, 1], [20, 0, 1, 1]]));
        assert_eq!(d.stack[0].x, 0);
    }
    #[test]
    fn shared_stack_private_reads() {
        let mut d = Display::default();
        for owner in [1, 2] {
            let im = Image {
                id: 7,
                w: 1,
                h: 1,
                pixels: vec![owner],
            };
            d.execute(owner, 7, &[7, 0, 0, 1, 1], None).unwrap();
            d.execute(owner, 8, &[7, 7], Some(&im)).unwrap();
        }
        assert_eq!(d.snapshot(None, 0, 0, 1, 1), vec![2]);
        assert_eq!(d.execute(1, 10, &[0, 0, 1, 1], None).unwrap(), vec![1]);
        d.disconnect(2);
        assert_eq!(d.snapshot(None, 0, 0, 1, 1), vec![1]);
        d.disconnect(1);
        assert_eq!(d.snapshot(None, 0, 0, 1, 1), vec![0]);
    }
}

#[test]
fn snapshot_reuses_only_unpinned_storage() {
    use std::sync::Arc;
    let first = WindowFrame::snapshot(None, &[1, 2]);
    let baseline = Arc::downgrade(&first);
    let address = first.cpu().as_ptr();
    let next = WindowFrame::snapshot(Some(first), &[3, 4]);
    assert_eq!(next.cpu().as_ptr(), address);
    assert!(baseline.upgrade().is_none());
    assert!(!baseline.ptr_eq(&Arc::downgrade(&next)));
    let held = next.clone();
    let last = WindowFrame::snapshot(Some(next), &[5, 6]);
    assert_eq!(held.cpu(), &[3, 4]);
    assert_eq!(last.cpu(), &[5, 6]);
}
