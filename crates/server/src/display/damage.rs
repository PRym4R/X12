use super::{
    controls::{BAR, TILE},
    Display, Image, Size, Window,
};
use std::ops::Range;
use std::sync::Arc;

// One union per scanline bounds storage even when many Presents coalesce.
pub(crate) struct Damage {
    size: Size,
    scale: Option<x12_wire::scale::Scale>,
    rows: Vec<Range<u32>>,
    overlay: Vec<[u32; 5]>,
    shelf: Vec<(u32, u32, Arc<[u32]>)>,
    pub(super) full: bool,
}

// Trim unchanged edges in the source row before mapping to output space.
pub(super) fn changed_span(old: &[u32], new: &[u32]) -> Option<Range<usize>> {
    debug_assert_eq!(old.len(), new.len());
    if old == new {
        return None;
    }
    let different = |(a, b)| a != b;
    let left = old.iter().zip(new).position(different)?;
    let right = old.iter().zip(new).rposition(different)? + 1;
    Some(left..right)
}

impl Damage {
    // Resolve both outer edges exactly as the compositor does. A 1:1
    // source follows logical hit targets. Other sources sample across
    // the whole unclipped destination, so round the mapped bounds out.
    fn axis(&self, origin: i32, logical: u32, buffer: u32, start: u32, end: u32) -> Range<i32> {
        let edge = |p: i32| {
            self.scale
                .map_or(p, |s| s.physical_edge(i64::from(p)).unwrap() as i32)
        };
        if logical == buffer {
            return edge(origin + start as i32)..edge(origin + end as i32);
        }
        let lo = edge(origin);
        let extent = (edge(origin + logical as i32) - lo) as u64;
        let divisor = u64::from(buffer);
        lo + (extent * u64::from(start) / divisor) as i32
            ..lo + (extent * u64::from(end)).div_ceil(divisor) as i32
    }

    pub(super) fn region(&mut self, w: &Window, [x, y, right, bottom]: [u32; 4]) {
        if self.full || w.chrome.hidden {
            return;
        }
        let cols = self.axis(w.x, w.w, w.buffer.0, x, right);
        for row in self.axis(w.y, w.h, w.buffer.1, y, bottom) {
            self.span(row, cols.start, cols.end);
        }
    }
    fn span(&mut self, y: i32, left: i32, right: i32) {
        let Some(row) = self.rows.get_mut(y as usize) else {
            return;
        };
        let x = left.max(0) as u32;
        let end = right.clamp(0, self.size.width as i32) as u32;
        if x < end {
            row.start = row.start.min(x);
            row.end = row.end.max(end);
        }
    }

    pub(super) fn expose(&mut self, w: &Window) {
        if w.frame.is_some() {
            self.region(w, [0, 0, w.buffer.0, w.buffer.1]);
        }
    }

    pub(super) fn present(&mut self, w: &mut Window, im: &Image, resized: bool) {
        if self.full || w.chrome.hidden {
            #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
            {
                w.changes = None;
            }
            return;
        }
        let width = im.w as usize;
        for (y, new) in im.pixels.chunks_exact(width).enumerate() {
            let mut span = 0..width;
            if let Some(old) = w
                .frame
                .as_ref()
                .filter(|_| !resized)
                .and_then(|f| f.pixels.get())
            {
                let old = &old[y * width..(y + 1) * width];
                let Some(changed) = changed_span(old, new) else {
                    continue;
                };
                span = changed;
            }
            #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
            super::compositor::record(&mut w.changes, y * width + span.start..y * width + span.end);
            self.region(
                w,
                [span.start as u32, y as u32, span.end as u32, y as u32 + 1],
            );
        }
    }
}

impl Display {
    pub(crate) fn track_damage(&mut self) {
        let size = self.scene_size();
        self.damage = Some(Damage {
            size,
            scale: self
                .output
                .filter(|&(_, n, d)| self.layout.is_none() && n != d)
                .and_then(|(_, n, d)| x12_wire::scale::Scale::new(n, d)),
            rows: vec![size.width..0; size.height as usize],
            overlay: Vec::new(),
            shelf: Vec::new(),
            full: true,
        });
    }

    // Return None for a full refresh. Adjacent equal spans share one snapshot.
    pub(crate) fn take_damage(&mut self, force: bool) -> Option<Vec<[u32; 4]>> {
        // The preview can extend beyond the window or disappear before
        // the client accepts a resize. Compare with the last painted frame.
        if self.decorated {
            // Keep the previous immutable thumbnails until we can account
            // for both removed and newly occupied slots.
            let shelf: Vec<_> = self.shelf().map(|(x, y, p)| (x, y, p.clone())).collect();
            let d = self.damage.as_mut()?;
            if !force && !d.full {
                let previous = std::mem::take(&mut d.shelf);
                for i in 0..previous.len().max(shelf.len()) {
                    let old = previous.get(i);
                    let new = shelf.get(i);
                    if old == new {
                        continue;
                    }
                    for &(x, y, _) in old.into_iter().chain(new) {
                        for row in y..y + BAR {
                            d.span(row as i32, x as i32, (x + TILE) as i32);
                        }
                    }
                }
            }
            d.shelf = shelf;
            let overlay = self.active_overlay();
            if self.damage.as_ref()?.overlay != overlay {
                let next = overlay.to_vec();
                let d = self.damage.as_mut()?;
                let old = std::mem::take(&mut d.overlay);

                if !force && !d.full {
                    for &[x, y, w, h, _] in old.iter().chain(&next) {
                        for row in y..y + h {
                            d.span(row as i32, x as i32, (x + w) as i32);
                        }
                    }
                }
                d.overlay = next;
            }
        }
        let d = self.damage.as_mut()?;
        let full = force
            || d.full
            || (self.overlay.is_some() && !self.decorated)
            || (!self.decorated && self.stack.iter().any(|w| w.chrome.hidden));
        d.full = false;
        let mut rects = Vec::new();
        if !full {
            let mut y = 0;
            while y < d.rows.len() {
                let start = y;
                let row = &d.rows[y];
                y += 1;
                while y < d.rows.len() && d.rows[y] == *row {
                    y += 1;
                }
                if !row.is_empty() {
                    rects.push([
                        row.start,
                        start as u32,
                        row.end - row.start,
                        (y - start) as u32,
                    ]);
                }
            }
        }
        d.rows.fill(d.size.width..0);
        (!full).then_some(rects)
    }

    pub(crate) fn patches(&mut self, force: bool) -> Option<Vec<(u32, u32, u32, Vec<u32>)>> {
        Some(
            self.take_damage(force)?
                .into_iter()
                .map(|[x, y, w, h]| {
                    let mut pixels = self.compose(None, x, y, w, h, self.layout.is_none());
                    self.paint_overlay(&mut pixels, x, y, w);
                    if self.decorated {
                        self.paint_shelf(&mut pixels, x, y, w);
                    }
                    (x, y, w, pixels)
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_patches_match_full_output() {
        for (n, d) in [(5, 4), (3, 2), (2, 1)] {
            let mut display = Display::default();
            display.output = Some((
                Size {
                    width: 32,
                    height: 24,
                },
                n,
                d,
            ));
            display.track_damage();
            assert!(display.patches(false).is_none());
            display.insert_window(1, 1, -1, 1, 9, 6).unwrap();
            let mut scene = vec![0; 32 * 24];
            for scale in [1, 2, 1] {
                let mut im = Image {
                    id: 1,
                    w: 9 * scale,
                    h: 6 * scale,
                    pixels: vec![0x118877; (54 * scale * scale) as usize],
                };
                for i in 0..im.pixels.len() {
                    im.pixels[i] = 0x80abcdef;
                    let (x, y) = (i as u32 % im.w, i as u32 / im.w);
                    display
                        .execute(1, 25, &[1, 1, 9, 6, scale, 1, x, y, 1, 1], Some(&im))
                        .unwrap();
                    for (px, py, w, data) in display.patches(false).unwrap() {
                        for (j, row) in data.chunks_exact(w as usize).enumerate() {
                            let at = (py as usize + j) * 32 + px as usize;
                            scene[at..at + row.len()].copy_from_slice(row);
                        }
                    }
                    assert_eq!(scene, display.compose(None, 0, 0, 32, 24, true));
                }
            }
        }
    }

    fn check(d: &mut Display, scene: &mut [u32]) -> usize {
        let mut count = 0;
        for (x, y, w, pixels) in d.patches(false).expect("unexpected full repaint") {
            count += pixels.len();
            for (dy, row) in pixels.chunks_exact(w as usize).enumerate() {
                let start = (y as usize + dy) * d.size.width as usize + x as usize;
                scene[start..start + row.len()].copy_from_slice(row);
            }
        }
        assert_eq!(scene, d.desktop());
        count
    }

    #[test]
    fn decorated_edits_and_resize_preview_match_full_composition() {
        let mut d = Display::default();
        d.decorated = true;
        d.track_damage();
        let (tx, events) = std::sync::mpsc::sync_channel(4);
        d.wm.attach(1, tx);
        d.insert_window(1, 1, 10, 20, 200, 100).unwrap();
        let mut im = Image {
            id: 1,
            w: 200,
            h: 100,
            pixels: vec![0x123456; 20000],
        };
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        d.execute(1, 11, &[1, 7, 24], None).unwrap();
        d.wm.set_focus(Some((1, 1)));
        let refresh = |d: &mut Display| {
            let key = d.overlay_key().unwrap();
            let [x, y, w, h, _, flags] = key;
            let color = 0xeeee00 + flags;
            d.overlay = Some((
                key,
                vec![[x + w - 1, y, 1, h, color], [x, y + h - 1, w, 1, color]],
            ));
        };
        refresh(&mut d);
        assert!(d.patches(true).is_none());
        let mut scene = d.desktop();
        im.pixels[50 * 200 + 20] = 0xabcdef;
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        assert_eq!(check(&mut d, &mut scene), 1);
        assert_eq!(check(&mut d, &mut scene), 0);
        // A client update under the border must not erase it.
        im.pixels[199] = 0xffffff;
        d.execute(
            1,
            x12_wire::PRESENT_DAMAGE,
            &[1, 1, 200, 100, 1, 1, 199, 0, 1, 1],
            Some(&im),
        )
        .unwrap();
        assert_eq!(check(&mut d, &mut scene), 1);
        for cancel in [true, false] {
            d.wm.corner = Some((0, 0));
            assert!(d.move_focus(80, 60, true));
            refresh(&mut d);
            assert!((1..280 * 160).contains(&check(&mut d, &mut scene)));
            assert!(d.move_focus(-120, -70, true));
            refresh(&mut d);
            assert!((1..280 * 160).contains(&check(&mut d, &mut scene)));
            if cancel {
                d.cancel_drag();
                assert!(events.try_recv().is_err());
            } else {
                d.release();
                assert_eq!(events.try_recv().unwrap().minor, 3);
            }
            // A delayed helper response must not leave a stale outline.
            assert!(check(&mut d, &mut scene) > 0);
            refresh(&mut d);
            assert!(check(&mut d, &mut scene) > 0);
        }
        im.w = 160;
        im.h = 90;
        im.pixels.resize(160 * 90, 0);
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        refresh(&mut d);
        assert_eq!(check(&mut d, &mut scene), 200 * 100);
    }

    #[test]
    fn shelf_tracks_updates_reordering_and_restoration() {
        let mut d = Display::default();
        d.decorated = true;
        d.slots = vec![(0, 370), (48, 370), (96, 370)];
        d.track_damage();
        let mut background = Image {
            id: 1,
            w: 640,
            h: 400,
            pixels: vec![0x112233; 640 * 400],
        };
        d.insert_window(1, 1, 0, 0, 640, 400).unwrap();
        d.execute(1, 8, &[1, 1], Some(&background)).unwrap();
        let mut im = Image {
            id: 1,
            w: 80,
            h: 40,
            pixels: vec![7; 80 * 40],
        };
        for owner in 2..=4 {
            d.insert_window(owner, 1, 100 * owner as i32, 20, 80, 40)
                .unwrap();
            d.execute(owner, 8, &[1, 1], Some(&im)).unwrap();
            d.execute(owner, 11, &[1, 39, 20], None).unwrap();
        }
        let thumbnail = |d: &mut Display, owner, color| {
            let w = d.stack.iter_mut().find(|w| w.owner == owner).unwrap();
            w.chrome.sprite = Some((w.sprite_key(), vec![color; 48 * 30].into()));
        };
        assert!(d.patches(true).is_none());
        let mut scene = d.desktop();
        for owner in 2..=4 {
            let hit = d.hit(100 * owner + 10, 25).unwrap();
            d.apply_control(hit, 1);
            thumbnail(&mut d, owner, owner);
            assert_eq!(
                check(&mut d, &mut scene),
                80 * 40 + (owner as usize - 1) * 48 * 30
            );
        }
        assert_eq!(check(&mut d, &mut scene), 0);
        let under = 380 * 640 + 52;
        background.pixels[under] = 0xabcdef;
        d.execute(1, 8, &[1, 1], Some(&background)).unwrap();
        assert_eq!(check(&mut d, &mut scene), 1);
        assert_eq!(scene[under], 3);
        im.pixels[0] = 9;
        d.execute(3, 8, &[1, 1], Some(&im)).unwrap();
        thumbnail(&mut d, 3, 9);
        assert_eq!(check(&mut d, &mut scene), 48 * 30);
        assert_eq!(scene[under], 9);
        d.disconnect(3);
        assert_eq!(check(&mut d, &mut scene), 2 * 48 * 30);
        assert_eq!(scene[under], 2);
        assert!(d.shelf_press(50, 380));
        assert_eq!(check(&mut d, &mut scene), 80 * 40 + 48 * 30);
        assert_eq!(scene[under], 0xabcdef);
        assert!(d.restore_recent());
        assert_eq!(check(&mut d, &mut scene), 80 * 40 + 48 * 30);
        assert_eq!(check(&mut d, &mut scene), 0);
    }

    #[test]
    fn decorated_move_restores_old_border() {
        let mut d = Display::default();
        d.decorated = true;
        d.track_damage();
        d.insert_window(1, 1, 4, 3, 64, 32).unwrap();
        let image = Image {
            id: 1,
            w: 64,
            h: 32,
            pixels: vec![0x80446688; 64 * 32],
        };
        d.execute(1, 8, &[1, 1], Some(&image)).unwrap();
        d.wm.set_focus(Some((1, 1)));
        let win = &mut d.stack[0];
        win.title = 18;
        win.mask = 32;
        win.chrome.sprite = Some((win.sprite_key(), vec![0xabcdef; 36 * 18].into()));
        let decorate = |d: &mut Display| {
            let key = d.overlay_key().unwrap();
            let [x, y, w, h, _, _] = key;
            d.overlay = Some((
                key,
                vec![[x, y, w, 1, 0xffffff], [x + w - 1, y, 1, h, 0xffffff]],
            ));
        };
        decorate(&mut d);
        assert!(d.patches(true).is_none());
        let mut scene = d.desktop();
        for (dx, dy) in [(10, 4), (-14, -7), (90, 50)] {
            assert!(d.move_focus(dx, dy, false));
            decorate(&mut d);
            assert!(check(&mut d, &mut scene) <= 2 * 64 * 32);
            let [x, y, _, _, _, _] = d.overlay_key().unwrap();
            let at = (y * d.size.width + x) as usize;
            assert_eq!(scene[at], 0xffffff);
            assert_eq!(scene[at + d.size.width as usize], 0xabcdef);
        }
        let hit = d.hit(95, 55).unwrap();
        d.apply_control(hit, 1);
        assert_eq!(check(&mut d, &mut scene), 64 * 32);
    }

    #[test]
    fn patches_match_full_composition() {
        let mut d = Display::default();
        d.track_damage();
        assert!(d.patches(false).is_none());
        let mut scene = d.desktop();
        let mut im = Image {
            id: 1,
            w: 8,
            h: 8,
            pixels: vec![7; 64],
        };
        d.insert_window(1, 1, -2, -3, 8, 8).unwrap();
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        assert_eq!(check(&mut d, &mut scene), 30);
        im.pixels[63] = 9;
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        assert_eq!(check(&mut d, &mut scene), 1);
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        assert_eq!(check(&mut d, &mut scene), 0);
        d.insert_window(2, 1, 3, 2, 8, 8).unwrap();
        d.execute(2, 8, &[1, 1], Some(&im)).unwrap();
        im.pixels[63] = 12;
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        check(&mut d, &mut scene);
        d.wm.set_focus(Some((2, 1)));
        assert!(d.move_focus(20, 20, false));
        assert_eq!(check(&mut d, &mut scene), 128);
        d.disconnect(2);
        check(&mut d, &mut scene);
        d.stack[0].propose(4, 4);
        im.w = 4;
        im.h = 4;
        im.pixels.truncate(16);
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        check(&mut d, &mut scene);
        d.execute(1, 9, &[1], None).unwrap();
        check(&mut d, &mut scene);
    }
}
