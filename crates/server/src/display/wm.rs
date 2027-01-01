use super::{Display, Size};
use std::{collections::HashMap, sync::mpsc::SyncSender};
use x12_wire::Frame;
use x12_wire::{HOVER, KEY_UP, LEFT_UP, MASK_STATE, WHEEL};

type Target = (u32, u32);

#[derive(Clone, Copy)]
pub(crate) struct Geometry {
    pub minimum: (u32, u32),
    pub grip: u32,
    pub title_flags: u32,
    pub body_flags: u32,
}
impl Default for Geometry {
    fn default() -> Self {
        Self {
            minimum: (120, 80),
            grip: 12,
            title_flags: 7,
            body_flags: 3,
        }
    }
}
#[derive(Default)]
pub(crate) struct Policy {
    pub(crate) unmanaged: bool,
    pub(crate) geometry: Geometry,
    pub(super) focus: Option<Target>,
    dragging: bool,
    pub(super) tracking: bool,
    held: std::collections::BTreeSet<u32>,
    pressed: Option<(Target, u32, u32)>,
    pub(super) corner: Option<(i32, i32)>,
    pub(super) outputs: HashMap<u32, SyncSender<Frame>>,
    pub(super) composing: bool,
    pub(super) russian: bool,
    pub(crate) scale_watchers: std::collections::HashSet<u32>,
    #[cfg(unix)]
    sockets: HashMap<u32, std::os::unix::net::UnixStream>,
}

impl Policy {
    pub(crate) fn reset_keys(&mut self) {
        self.cancel_text();
        if let Some(target) = self.focus {
            for code in std::mem::take(&mut self.held) {
                self.emit(target, KEY_UP, code, 0);
            }
        }
    }
    fn release_button(&mut self) {
        if let Some((target, x, y)) = self.pressed.take() {
            self.emit(target, LEFT_UP, x, y);
        }
    }
    pub(super) fn set_focus(&mut self, target: Option<Target>) {
        if self.focus != target {
            self.reset_keys();
            self.release_button();
            self.focus = target;
        }
    }
    pub(super) fn update_subscription(&mut self, target: Target, mask: u32) {
        if self.focus == Some(target) && mask & (MASK_STATE | 8) != (MASK_STATE | 8) {
            if !self.held.is_empty() {
                self.reset_keys();
            }
        }
        if self.pressed.is_some_and(|p| p.0 == target)
            && mask & (MASK_STATE | 1) != (MASK_STATE | 1)
        {
            self.release_button();
        }
    }
    pub(super) fn scale_changed(&self, n: u32, d: u32) {
        for &owner in &self.scale_watchers {
            if let Some(tx) = self.outputs.get(&owner) {
                let frame = Frame {
                    kind: 3,
                    major: 3,
                    minor: 1,
                    seq: 0,
                    time: 0,
                    data: [0, n, d].into_iter().flat_map(u32::to_be_bytes).collect(),
                };
                if tx.try_send(frame).is_err() {
                    #[cfg(unix)]
                    self.shutdown(owner);
                }
            }
        }
    }
    pub(crate) fn feedback(&self, owner: u32, minor: u16, data: Vec<u8>) -> bool {
        if let Some(tx) = self.outputs.get(&owner) {
            let frame = Frame {
                kind: 3,
                major: 2,
                minor,
                seq: 0,
                time: 0,
                data,
            };
            if tx.try_send(frame).is_err() {
                #[cfg(unix)]
                self.shutdown(owner);
                return false;
            }
            return true;
        }
        false
    }
    #[cfg(unix)]
    pub fn attach_socket(
        &mut self,
        owner: u32,
        socket: std::os::unix::net::UnixStream,
        tx: SyncSender<Frame>,
    ) {
        self.sockets.insert(owner, socket);
        self.attach(owner, tx);
    }
    #[cfg(unix)]
    pub fn shutdown(&self, owner: u32) -> bool {
        self.sockets
            .get(&owner)
            .is_some_and(|socket| socket.shutdown(std::net::Shutdown::Both).is_ok())
    }
    pub fn attach(&mut self, owner: u32, tx: SyncSender<Frame>) {
        self.outputs.insert(owner, tx);
    }
    pub(super) fn forget(&mut self, owner: u32, id: Option<u32>) {
        if self
            .pressed
            .is_some_and(|((o, w), _, _)| o == owner && id.is_none_or(|i| i == w))
        {
            self.release_button();
        }
        if id.is_none() {
            self.scale_watchers.remove(&owner);
            self.outputs.remove(&owner);
            #[cfg(unix)]
            self.sockets.remove(&owner);
        }
        if self
            .focus
            .is_some_and(|(o, w)| o == owner && (id.is_none() || id == Some(w)))
        {
            self.set_focus(None);
            self.dragging = false;
            self.tracking = false;
            self.corner = None;
        }
    }
    pub(super) fn emit(&self, (owner, id): Target, minor: u16, a: u32, b: u32) -> bool {
        if let Some(tx) = self.outputs.get(&owner) {
            let event = Frame {
                kind: 3,
                major: 1,
                minor,
                seq: 0,
                time: 0,
                data: [id, a, b].into_iter().flat_map(u32::to_be_bytes).collect(),
            };
            if tx.try_send(event).is_ok() {
                return true;
            }
            // Never block under the display lock or silently lose transitions.
            // Closing both directions wakes a blocked reader and writer.
            #[cfg(unix)]
            self.shutdown(owner);
        }
        false
    }
}

#[cfg(all(test, unix))]
#[test]
fn full_input_queue_closes_only_its_socket() {
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::sync_channel;
    let mut policy = Policy::default();
    let (slow, mut peer) = UnixStream::pair().unwrap();
    peer.set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    let (tx, _rx) = sync_channel(1);
    policy.attach_socket(1, slow, tx);
    let (tx, rx) = sync_channel(1);
    policy.attach(2, tx);
    assert!(policy.emit((1, 1), 1, 0, 0));
    assert!(!policy.emit((1, 1), 2, 57, 1));
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert!(policy.emit((2, 1), 2, 57, 1));
    assert_eq!(rx.try_recv().unwrap().minor, 2);
    policy.forget(1, None);
    assert!(!policy.shutdown(1));
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hit {
    generation: u64,
    pub fields: [u32; 11],
}

impl Hit {
    pub fn default_action(self, policy: Geometry) -> [u32; 3] {
        let [_, _, x, y, _, _, _, ly, title, _, _] = self.fields;
        [
            if ly < title {
                policy.title_flags
            } else {
                policy.body_flags
            },
            x,
            y,
        ]
    }
    pub fn clipped(self) -> bool {
        let [_, _, x, y, w, h, ..] = self.fields;
        !self.size().fits(x, y, w, h)
    }
    fn size(self) -> Size {
        Size {
            width: self.fields[9],
            height: self.fields[10],
        }
    }
    pub fn valid(self, [flags, x, y]: [u32; 3]) -> bool {
        let [_, _, _, _, w, h, _, ly, title, _, _] = self.fields;
        flags <= 7
            && (flags & 4 == 0 || (flags & 1 != 0 && ly < title))
            && (self.size().fits(x, y, w, h) || (x, y) == (self.fields[2], self.fields[3]))
    }
}

impl Display {
    pub fn hit(&self, x: u32, y: u32) -> Option<Hit> {
        if x >= self.size.width || y >= self.size.height {
            return None;
        }
        let (x, y) = (x as i32, y as i32);
        let win = self.stack.iter().rev().find(|w| {
            !w.chrome.hidden
                && w.frame.is_some()
                && x >= w.x
                && y >= w.y
                && x < w.x + w.w as i32
                && y < w.y + w.h as i32
        })?;
        if win.mask == 0 {
            return None;
        }
        Some(Hit {
            generation: win.generation,
            fields: [
                win.owner,
                win.id,
                win.x as u32,
                win.y as u32,
                win.w,
                win.h,
                (x - win.x) as u32,
                (y - win.y) as u32,
                if self.wm.unmanaged { 0 } else { win.title },
                self.size.width,
                self.size.height,
            ],
        })
    }
    pub fn apply_press(&mut self, x: u32, y: u32, hit: Option<Hit>, action: [u32; 3]) {
        self.wm.corner = None;
        self.wm.release_button();
        self.wm.cancel_text();
        self.wm.dragging = false;
        self.wm.tracking = false;
        let Some(hit) = hit else {
            self.wm.set_focus(None);
            return;
        };
        // Never deliver a delayed decision to a replacement window.
        if self.hit(x, y) != Some(hit) || !hit.valid(action) {
            self.wm.set_focus(None);
            return;
        }
        let [owner, id, _, _, _, _, lx, ly, title, _, _] = hit.fields;
        let index = self
            .stack
            .iter()
            .position(|w| w.generation == hit.generation)
            .unwrap();
        let mut win = self.stack.remove(index);
        let [flags, left, top] = action;
        // A policy click can both reposition and raise a window.
        if let Some(d) = &mut self.damage {
            d.expose(&win);
        }
        win.x = left as i32;
        win.y = top as i32;
        if let Some(d) = &mut self.damage {
            d.expose(&win);
        }
        self.wm.set_focus((flags & 1 != 0).then_some((owner, id)));
        self.wm.dragging = flags & 4 != 0;
        let grip = self.wm.geometry.grip;
        if !self.wm.unmanaged
            && !hit.clipped()
            && win.chrome.restore.is_none()
            && win.mask & 4 != 0
            && win.w >= grip
            && win.h >= title + grip
            && ly >= title
            && win.w - lx <= grip
            && win.h - ly <= grip
            && flags & 3 == 3
        {
            if win.pending.is_none() {
                self.wm.corner = Some((0, 0));
            }
        } else if ly >= title && win.mask & 1 != 0 {
            let sent = self.wm.emit((owner, id), 1, lx, ly);
            if sent && win.mask & MASK_STATE != 0 {
                self.wm.pressed = Some(((owner, id), lx, ly));
            }
            self.wm.tracking = sent && flags & 1 != 0 && win.mask & 16 != 0;
        }
        if flags & 2 != 0 {
            self.stack.push(win)
        } else {
            self.stack.insert(index, win)
        }
    }
    #[cfg(test)]
    fn press(&mut self, x: u32, y: u32) {
        let h = self.hit(x, y);
        self.apply_press(
            x,
            y,
            h,
            h.map(|hit| hit.default_action(self.wm.geometry))
                .unwrap_or_default(),
        );
    }
    pub fn resize_focus(&mut self, dx: i32, dy: i32) {
        if self.wm.unmanaged || self.wm.corner.is_some() {
            return;
        }
        let Some(target) = self.wm.focus else { return };
        let Some(w) = self.stack.iter_mut().find(|w| (w.owner, w.id) == target) else {
            return;
        };
        if w.chrome.restore.is_some() || w.mask & 4 == 0 || w.pending.is_some() {
            return;
        }
        let width = (w.w as i32).saturating_add(dx).clamp(
            self.wm.geometry.minimum.0.min(w.w).min(self.size.width) as i32,
            self.size.width as i32,
        ) as u32;
        let height = (w.h as i32).saturating_add(dy).clamp(
            self.wm
                .geometry
                .minimum
                .1
                .min(w.h)
                .max(w.title)
                .min(self.size.height) as i32,
            self.size.height as i32,
        ) as u32;
        if (width, height) != (w.w, w.h) && self.wm.emit(target, 3, width, height) {
            w.propose(width, height);
        }
    }
    pub fn cancel_drag(&mut self) {
        self.wm.release_button();
        self.wm.dragging = false;
        self.wm.tracking = false;
        self.wm.corner = None;
    }
    fn pointer_target(&self, x: u32, y: u32) -> Option<(Target, u32, u32)> {
        let [owner, id, _, _, _, _, lx, ly, title, _, _] = self.hit(x, y)?.fields;
        let w = self.stack.iter().find(|w| (w.owner, w.id) == (owner, id))?;
        (ly >= title && w.mask & MASK_STATE != 0).then_some(((owner, id), lx, ly))
    }
    pub fn wheel(&self, x: u32, y: u32, dx: i32, dy: i32) {
        if let Some((target, _, _)) = self.pointer_target(x, y) {
            self.wm.emit(target, WHEEL, dx as u32, dy as u32);
        }
    }
    pub fn pointer_motion(&mut self, x: u32, y: u32) {
        if let Some((target, lx, ly)) = &mut self.wm.pressed {
            if let Some(w) = self.stack.iter().find(|w| (w.owner, w.id) == *target) {
                *lx = (i64::from(x) - i64::from(w.x)).clamp(0, i64::from(w.w - 1)) as u32;
                *ly = (i64::from(y) - i64::from(w.y)).clamp(0, i64::from(w.h - 1)) as u32;
            }
        } else if !self.wm.tracking && !self.wm.dragging && self.wm.corner.is_none() {
            if let Some((target, lx, ly)) = self.pointer_target(x, y) {
                self.wm.emit(target, HOVER, lx, ly);
            }
        }
        if !self.wm.tracking {
            return;
        }
        if let Some(w) = self
            .stack
            .iter()
            .find(|w| Some((w.owner, w.id)) == self.wm.focus)
        {
            self.wm.emit(
                (w.owner, w.id),
                4,
                (i64::from(x) - i64::from(w.x)).clamp(0, i64::from(w.w - 1)) as u32,
                (i64::from(y) - i64::from(w.y)).clamp(0, i64::from(w.h - 1)) as u32,
            );
        }
    }
    pub fn release(&mut self) {
        self.wm.release_button();
        self.wm.dragging = false;
        self.wm.tracking = false;
        if let Some((dx, dy)) = self.wm.corner.take() {
            let Some(win) = self
                .stack
                .iter()
                .find(|w| Some((w.owner, w.id)) == self.wm.focus)
            else {
                return;
            };
            let (width, height) = preview(win, dx, dy, self.wm.geometry, self.size);
            self.resize_focus(
                (width as i32) - (win.w as i32),
                (height as i32) - (win.h as i32),
            );
        }
    }
    pub fn apply_initial_focus(&mut self, owner: u32, id: u32) {
        if self
            .stack
            .iter()
            .any(|w| w.owner == owner && w.id == id && w.frame.is_some() && w.mask != 0)
        {
            self.wm.set_focus(Some((owner, id)));
        }
    }
    pub fn keyboard(&mut self, code: u32, state: u32, alt: bool) -> bool {
        let Some(target) = self.wm.focus else {
            return false;
        };
        let Some(win) = self
            .stack
            .iter()
            .find(|w| (w.owner, w.id) == target && !w.chrome.hidden)
        else {
            return false;
        };
        let raw = win.mask & 8 != 0;
        let paired = raw && win.mask & MASK_STATE != 0;
        if state & 1 == 0 {
            if paired && self.wm.held.remove(&code) {
                self.wm.emit(target, KEY_UP, code, state & 6);
            }
            return paired;
        }
        if matches!(code, 42 | 54 | 29 | 97 | 56 | 100) && !paired {
            return false;
        }
        if paired {
            if state & 8 != 0 {
                if !self.wm.held.contains(&code) {
                    return true;
                }
            } else if !self.wm.held.insert(code) {
                return true;
            }
        }
        if raw {
            self.wm.emit(target, 2, code, state);
        }
        let text = win.mask & x12_wire::MASK_TEXT != 0 && self.wm.type_key(code, state, alt);
        raw || text
    }
    pub fn key(&self, code: u32) {
        if let Some(target) = self.wm.focus {
            if self
                .stack
                .iter()
                .any(|w| (w.owner, w.id) == target && w.mask & 2 != 0)
            {
                self.wm.emit(target, 2, code, 1);
            }
        }
    }
    pub fn move_focus(&mut self, dx: i32, dy: i32, drag: bool) -> bool {
        if self.wm.unmanaged {
            return false;
        }
        if let Some((x, y)) = &mut self.wm.corner {
            if !drag {
                return false;
            }
            *x = x.saturating_add(dx);
            *y = y.saturating_add(dy);
            return true;
        }
        if drag && !self.wm.dragging {
            return false;
        }
        if let Some(win) = self
            .stack
            .iter_mut()
            .find(|w| Some((w.owner, w.id)) == self.wm.focus)
        {
            if win.chrome.restore.is_some() {
                return false;
            }
            if let Some(damage) = &mut self.damage {
                damage.expose(win);
            }
            win.x = win
                .x
                .saturating_add(dx)
                .clamp(0, self.size.width.saturating_sub(win.w) as i32);
            win.y = win
                .y
                .saturating_add(dy)
                .clamp(0, self.size.height.saturating_sub(win.h) as i32);
            if let Some(damage) = &mut self.damage {
                damage.expose(win);
            }
            return true;
        }
        false
    }
    pub(super) fn overlay_key(&self) -> Option<[u32; 6]> {
        let w = self
            .stack
            .iter()
            .rev()
            .find(|w| !w.chrome.hidden && w.frame.is_some())
            .filter(|w| Some((w.owner, w.id)) == self.wm.focus)?;
        if !self.size.fits(w.x as u32, w.y as u32, w.w, w.h) {
            return None;
        }
        let (width, height, flags) = if let Some((dx, dy)) = self.wm.corner {
            let (a, b) = preview(w, dx, dy, self.wm.geometry, self.size);
            (a, b, 1)
        } else {
            (
                w.w,
                w.h,
                if w.chrome.restore.is_none() && w.mask & 4 != 0 {
                    2
                } else {
                    0
                },
            )
        };
        Some([w.x as u32, w.y as u32, width, height, w.title, flags])
    }
    pub fn desktop(&self) -> Vec<u32> {
        let mut p = self.snapshot(None, 0, 0, self.size.width, self.size.height);
        self.paint_overlay(&mut p, 0, 0, self.size.width);
        self.paint_shelf(&mut p, 0, 0, self.size.width);
        p
    }

    pub(super) fn active_overlay(&self) -> &[[u32; 5]] {
        match &self.overlay {
            Some((key, rects)) if Some(*key) == self.overlay_key() => rects,
            _ => &[],
        }
    }

    pub(super) fn paint_overlay(&self, pixels: &mut [u32], x: u32, y: u32, width: u32) {
        let rects = self.active_overlay();
        if rects.is_empty() {
            return;
        }
        let height = pixels.len() as u32 / width;
        for &[rx, ry, rw, rh, rgb] in rects {
            let left = rx.max(x);
            let right = (rx + rw).min(x + width);
            if left >= right {
                continue;
            }
            for row in ry.max(y)..(ry + rh).min(y + height) {
                let start = ((row - y) * width + (left - x)) as usize;
                pixels[start..start + (right - left) as usize].fill(rgb);
            }
        }
    }
}

fn preview(
    win: &super::Window,
    dx: i32,
    dy: i32,
    policy: Geometry,
    size: super::Size,
) -> (u32, u32) {
    let width = (win.w as i32).saturating_add(dx).clamp(
        win.w.min(policy.minimum.0) as i32,
        size.width as i32 - win.x,
    );
    let height = (win.h as i32).saturating_add(dy).clamp(
        win.h.min(policy.minimum.1).max(win.title) as i32,
        size.height as i32 - win.y,
    );
    (width as u32, height as u32)
}
#[test]
fn drag_across_output_boundary() {
    let mut d = Display::default();
    d.size = super::Size {
        width: 1600,
        height: 600,
    };
    let image = crate::Image {
        id: 1,
        w: 4,
        h: 4,
        pixels: vec![0x137ba5; 16],
    };
    d.execute(1, 7, &[1, 796, 1, 4, 4], None).unwrap();
    d.execute(1, 8, &[1, 1], Some(&image)).unwrap();
    d.execute(1, 11, &[1, 3, 1], None).unwrap();
    d.press(796, 1);
    for (dx, left) in [(2, 798), (2, 800), (-4, 796)] {
        assert!(d.move_focus(dx, 0, true));
        let pixels = d.compose(None, 795, 1, 10, 1, true);
        for (i, p) in pixels.into_iter().enumerate() {
            assert_eq!(
                p,
                if (left..left + 4).contains(&(795 + i)) {
                    0x137ba5
                } else {
                    0
                }
            );
        }
    }
    d.release();
}

#[test]
fn drag_between_different_scales() {
    let mut d = Display::default();
    d.set_output(
        super::Size {
            width: 1600,
            height: 600,
        },
        1,
        1,
    )
    .unwrap();
    d.configure_pair("3/2").unwrap();
    let im = crate::Image {
        id: 1,
        w: 4,
        h: 4,
        pixels: vec![7; 16],
    };
    d.execute(1, 7, &[1, 796, 10, 4, 4], None).unwrap();
    d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
    d.execute(1, 11, &[1, 3, 1], None).unwrap();
    d.press(796, 10);
    let mut old = (796, 10);
    for (x, expected) in [(798, 26), (800, 36), (796, 16)] {
        let y = d.layout.unwrap().cross_y(old.0, x, old.1);
        let (ax, ay) = d.logical_point(old.0, old.1);
        let (bx, by) = d.logical_point(x, y);
        assert_eq!(by, 10);
        assert!(d.move_focus(bx as i32 - ax as i32, by as i32 - ay as i32, true));
        let px = d.compose(None, 795, 10, 12, 11, true);
        assert_eq!(px.iter().filter(|&&v| v == 7).count(), expected);
        old = (x, y);
    }
    d.release();
}

#[test]
fn same_id_drag_and_reuse() {
    use crate::Image;
    let mut d = Display::default();
    let im = Image {
        id: 1,
        w: 4,
        h: 4,
        pixels: vec![0; 16],
    };
    for owner in [1, 2] {
        d.execute(owner, 7, &[1, owner, 1, 4, 4], None).unwrap();
        d.execute(owner, 8, &[1, 1], Some(&im)).unwrap();
        d.execute(owner, 11, &[1, 3, 1], None).unwrap();
    }
    d.press(3, 2);
    assert_eq!(d.wm.focus, Some((2, 1)));
    assert!(!d.move_focus(5, 5, true));
    d.press(1, 1);
    assert_eq!(d.wm.focus, Some((1, 1)));
    assert!(d.move_focus(1, 0, true));
    d.release();
    assert!(!d.move_focus(1, 0, true));
    d.execute(1, 9, &[1], None).unwrap();
    assert_eq!(d.wm.focus, None);
    d.press(3, 2);
    d.disconnect(2);
    assert_eq!(d.wm.focus, None);
}

#[test]
fn corner_commits_on_release_only() {
    use crate::Image;
    let mut d = Display::default();
    let im = Image {
        id: 1,
        w: 200,
        h: 100,
        pixels: vec![0; 20000],
    };
    let (tx, events) = std::sync::mpsc::sync_channel(4);
    d.wm.attach(1, tx);
    d.execute(1, 7, &[7, 400, 250, 200, 100], None).unwrap();
    d.execute(1, 8, &[7, 1], Some(&im)).unwrap();
    d.execute(1, 11, &[7, 7, 24], None).unwrap();
    d.press(596, 346);
    d.move_focus(-100, -90, true);
    assert_eq!(d.overlay_key(), Some([400, 250, 120, 80, 24, 1]));
    d.cancel_drag();
    d.release();
    assert!(events.try_recv().is_err());
    d.press(596, 346);
    d.move_focus(100, 100, true);
    assert!(events.try_recv().is_err());
    d.release();
    let f = events.try_recv().unwrap();
    assert_eq!(f.minor, 3);
    assert_eq!(
        f.data,
        [7u32, 240, 150]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect::<Vec<_>>()
    );
    assert_eq!(d.stack[0].w, 200);
    d.release();
    assert!(events.try_recv().is_err());
}
