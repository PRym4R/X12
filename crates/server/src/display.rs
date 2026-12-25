use super::Image;
mod controls;
mod damage;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) mod decor;
pub(crate) mod wm;
use x12_wire::{HEADER, MAX};

pub(crate) const WIDTH: u32 = 640;
pub(crate) const HEIGHT: u32 = 400;
const WINDOWS: usize = 16;
const TILE: u32 = ((MAX - HEADER) / 4) as u32;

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
    frame: Option<std::sync::Arc<Vec<u32>>>,
}

#[derive(Default)]
pub struct Display {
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
            (8, &[id, source]) => {
                let win = self
                    .stack
                    .iter_mut()
                    .find(|win| win.owner == owner && win.id == id)
                    .ok_or(4u32)?;
                let im = image.filter(|i| i.id == source).ok_or(4u32)?;
                let resize = win.pending == Some((im.w, im.h));
                if resize {
                    if let Some(d) = &mut self.damage {
                        d.expose(win);
                    }
                }
                if win.pending == Some((im.w, im.h)) {
                    win.w = im.w;
                    win.h = im.h;
                    win.x = win
                        .x
                        .clamp(1 - im.w as i32, (self.size.width - im.w) as i32);
                    win.y = win
                        .y
                        .clamp(1 - im.h as i32, (self.size.height - im.h) as i32);
                    win.pending = None;
                    win.layout_wait = None;
                    if let Some((x, y)) = win.layout_origin.take() {
                        win.x = x as i32;
                        win.y = y as i32;
                    }
                    win.finish_transition();
                } else if (im.w, im.h) != (win.w, win.h) {
                    return Err(2);
                }
                if win.chrome.hidden {
                    win.chrome.sprite = None;
                }
                if let Some(d) = &mut self.damage {
                    d.present(win, im, resize);
                }
                win.frame = Some(std::sync::Arc::new(im.pixels.clone()));
            }
            (9, &[id]) => {
                let index = self
                    .stack
                    .iter()
                    .position(|win| win.owner == owner && win.id == id)
                    .ok_or(4u32)?;
                self.wm.forget(owner, Some(id));
                let removed = self.stack.remove(index);
                if let Some(d) = &mut self.damage {
                    d.expose(&removed);
                }
            }
            (10, &[x, y, w, h]) => {
                if !self.size.fits(x, y, w, h) {
                    return Err(2);
                }
                if w * h > TILE {
                    return Err(3);
                }
                return Ok(self.snapshot(Some(owner), x, y, w, h));
            }
            (11, &[id, mask, title]) => {
                let win = self
                    .stack
                    .iter_mut()
                    .find(|w| w.owner == owner && w.id == id)
                    .ok_or(4u32)?;
                if mask > 63 || title > win.h || win.pending.is_some_and(|(_, h)| title > h) {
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
                win.mask = mask;
                win.title = title;
                if mask == 0 {
                    self.wm.forget(owner, Some(id));
                }
            }
            (6..=11, _) => return Err(2),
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
    pub fn disconnect(&mut self, owner: u32) {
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
        let mut out = vec![0; (w * h) as usize];
        for win in &self.stack {
            if win.chrome.hidden {
                continue;
            }
            if viewer.is_some_and(|owner| owner != win.owner) {
                continue;
            }
            let Some(frame) = &win.frame else { continue };
            let left = (x as i32).max(win.x);
            let right = ((x + w) as i32).min(win.x + win.w as i32);
            if left >= right {
                continue;
            }
            let count = (right - left) as usize;
            let sx = (left - win.x) as u32;
            for row in (y as i32).max(win.y)..((y + h) as i32).min(win.y + win.h as i32) {
                let sy = (row - win.y) as u32;
                let src = (sy * win.w + sx) as usize;
                let dst = ((row as u32 - y) * w + (left as u32 - x)) as usize;
                out[dst..dst + count].copy_from_slice(&frame[src..src + count]);
                if viewer.is_none() && sy < win.title && win.controls() {
                    win.paint_controls(&mut out[dst..dst + count], sx, sy);
                }
            }
        }
        out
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
