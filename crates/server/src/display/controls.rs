use super::{Display, Window};
#[cfg(test)]
use super::{HEIGHT, WIDTH};
use std::sync::Arc;
type Rect = (i32, i32, u32, u32);
pub(super) enum Transition {
    Maximize(Rect),
    Restore(Rect),
}
#[derive(Default)]
pub(super) struct State {
    pub sprite: Option<([u32; 4], Arc<[u32]>)>,
    pub hidden: bool,
    pub restore: Option<Rect>,
    pub transition: Option<Transition>,
}

impl Window {
    pub(super) fn controls(&self) -> bool {
        self.mask & 32 != 0 && self.title >= 18 && self.w >= 54
    }
    fn buttons(&self) -> u32 {
        if self.mask & 4 != 0 {
            3
        } else {
            2
        }
    }
    pub(super) fn finish_transition(&mut self) {
        match self.chrome.transition.take() {
            Some(Transition::Maximize(old)) => {
                self.chrome.restore = Some(old);
                self.x = 0;
                self.y = 0;
            }
            Some(Transition::Restore((x, y, _, _))) => {
                self.chrome.restore = None;
                self.x = x;
                self.y = y;
            }
            None => {}
        }
    }
    pub(super) fn sprite_key(&self) -> [u32; 4] {
        if self.chrome.hidden {
            [2, self.w, self.h, 0]
        } else {
            [
                1,
                4 + 16 * self.buttons(),
                self.title,
                self.chrome.restore.is_some() as u32,
            ]
        }
    }
    fn sprite(&self) -> Option<&Arc<[u32]>> {
        let (key, data) = self.chrome.sprite.as_ref()?;
        (*key == self.sprite_key()).then_some(data)
    }
    pub(super) fn paint_controls(&self, row: &mut [u32], left: u32, y: u32) {
        let Some(data) = self.sprite() else { return };
        let width = self.sprite_key()[1];
        if left >= width {
            return;
        }
        let start = (y * width + left) as usize;
        for (p, &color) in row.iter_mut().zip(&data[start..((y + 1) * width) as usize]) {
            *p = color & 0xffffff;
        }
    }
}

pub(super) const TILE: u32 = 48;
pub(super) const BAR: u32 = 30;
impl Display {
    fn unhide(&mut self, index: usize) {
        let mut w = self.stack.remove(index);
        w.chrome.hidden = false;
        if let Some(d) = &mut self.damage {
            d.expose(&w);
        }
        self.cancel_drag();
        self.wm.set_focus(Some((w.owner, w.id)));
        self.stack.push(w);
    }
    pub fn restore_recent(&mut self) -> bool {
        if let Some(i) = self.stack.iter().rposition(|w| w.chrome.hidden) {
            self.unhide(i);
            true
        } else {
            false
        }
    }
    fn slots(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        // Headless XWM1-5 compatibility.
        self.slots.iter().copied().chain(
            (0..if self.decorated {
                0
            } else {
                self.size.width / TILE
            })
                .map(move |n| (n * TILE, self.size.height - BAR)),
        )
    }
    pub(super) fn shelf(&self) -> impl Iterator<Item = (u32, u32, &Arc<[u32]>)> {
        self.stack
            .iter()
            .rev()
            .filter(|w| w.chrome.hidden)
            .zip(self.slots())
            .filter_map(|(w, (x, y))| Some((x, y, w.sprite()?)))
    }

    pub(super) fn paint_shelf(&self, p: &mut [u32], x: u32, y: u32, width: u32) {
        let height = p.len() as u32 / width;
        for (left, top, src) in self.shelf() {
            let start = left.max(x);
            let end = (left + TILE).min(x + width);
            if start >= end {
                continue;
            }
            let count = (end - start) as usize;
            for row in top.max(y)..(top + BAR).min(y + height) {
                let dst = ((row - y) * width + (start - x)) as usize;
                let offset = ((row - top) * TILE + (start - left)) as usize;
                p[dst..dst + count].copy_from_slice(&src[offset..offset + count]);
            }
        }
    }
    pub fn shelf_press(&mut self, x: u32, y: u32) -> bool {
        if x >= self.size.width || y >= self.size.height {
            return false;
        }
        let slot = self
            .slots()
            .position(|(a, b)| x >= a && x < a + TILE && y >= b && y < b + BAR);
        if let Some(slot) = slot {
            if let Some((i, _)) = self
                .stack
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, w)| w.chrome.hidden)
                .nth(slot)
            {
                self.unhide(i);
                return true;
            }
        }
        false
    }
    pub fn title_op(&self, hit: super::wm::Hit) -> u32 {
        let [owner, id, _, _, _, _, _, ly, title, _, _] = hit.fields;
        match self.stack.iter().find(|w| (w.owner, w.id) == (owner, id)) {
            Some(w) if ly < title && w.controls() => 1 + w.buttons(),
            _ => 1,
        }
    }
    pub fn control_press(&mut self, x: u32, y: u32) -> bool {
        if self.shelf_press(x, y) {
            return true;
        }
        let Some(hit) = self.hit(x, y) else {
            return false;
        };
        let [owner, id, _, _, _, _, lx, ly, title, _, _] = hit.fields;
        let index = self
            .stack
            .iter()
            .position(|w| (w.owner, w.id) == (owner, id))
            .unwrap();
        let w = &self.stack[index];
        if !w.controls() || ly >= title || lx < 4 || lx >= 4 + 16 * w.buttons() {
            return false;
        }
        let action = if self.decorated {
            let Some(sprite) = w.sprite() else {
                return false;
            };
            let code = sprite[(ly * w.sprite_key()[1] + lx) as usize] >> 24;
            if code == 0 || code > w.buttons() {
                return false;
            }
            code - 1
        } else {
            (lx - 4) / 16
        };
        self.apply_control(hit, action);
        true
    }
    pub fn apply_control(&mut self, hit: super::wm::Hit, button: u32) {
        let [owner, id, ..] = hit.fields;
        let index = self
            .stack
            .iter()
            .position(|w| (w.owner, w.id) == (owner, id))
            .unwrap();
        self.cancel_drag();
        let mut w = self.stack.remove(index);
        if button != 0 {
            if let Some(d) = &mut self.damage {
                d.expose(&w);
            }
        }
        match button {
            0 => {
                self.wm.emit((owner, id), 5, 0, 0);
                self.stack.insert(index, w);
                return;
            }
            1 => {
                w.chrome.hidden = true;
                if self.wm.focus == Some((owner, id)) {
                    self.wm.set_focus(None);
                }
            }
            _ => {
                self.wm.set_focus(Some((owner, id)));
                if w.pending.is_none() {
                    let (width, height, action) = match w.chrome.restore {
                        Some(rect) => (rect.2, rect.3, Transition::Restore(rect)),
                        None => (
                            self.size.width,
                            self.size.height,
                            Transition::Maximize((w.x, w.y, w.w, w.h)),
                        ),
                    };
                    if self.wm.emit((owner, id), 3, width, height) {
                        w.propose(width, height);
                        w.chrome.transition = Some(action);
                    }
                }
            }
        }
        self.stack.push(w);
    }
}

#[test]
fn minimize_restore_maximize_and_request_close() {
    use crate::Image;
    let mut d = Display::default();
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    d.wm.attach(1, tx);
    let small = Image {
        id: 1,
        w: 120,
        h: 90,
        pixels: vec![55; 120 * 90],
    };
    let big = Image {
        id: 1,
        w: WIDTH,
        h: HEIGHT,
        pixels: vec![77; (WIDTH * HEIGHT) as usize],
    };
    d.execute(1, 7, &[9, 30, 50, 120, 90], None).unwrap();
    d.execute(1, 8, &[9, 1], Some(&small)).unwrap();
    d.execute(1, 11, &[9, 39, 24], None).unwrap();
    assert!(d.control_press(58, 62));
    assert!(d.hit(100, 100).is_none());
    assert_eq!(d.snapshot(Some(1), 100, 100, 1, 1), [0]);
    assert!(d.control_press(12, 385));
    assert!(d.control_press(74, 62));
    assert_eq!(rx.recv().unwrap().minor, 3);
    assert!(d.hit(639, 399).is_none());
    d.execute(1, 8, &[9, 1], Some(&big)).unwrap();
    assert!(d.hit(639, 399).is_some());
    d.control_press(44, 12);
    assert_eq!(rx.recv().unwrap().minor, 3);
    d.execute(1, 8, &[9, 1], Some(&small)).unwrap();
    assert!(d.hit(30, 50).is_some());
    assert!(d.hit(29, 49).is_none());
    d.control_press(42, 62);
    assert_eq!(rx.recv().unwrap().minor, 5);
    assert!(d.hit(30, 50).is_some());
    d.execute(1, 9, &[9], None).unwrap();
    assert!(d.hit(30, 50).is_none());
}
