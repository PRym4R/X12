use super::{Display, Image, Size, Window};
use std::ops::Range;

// One union per scanline bounds storage even when many Presents coalesce.
pub(crate) struct Damage {
    size: Size,
    scale: Option<x12_wire::scale::Scale>,
    rows: Vec<Range<u32>>,
    pub(super) full: bool,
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
        if self.full {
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
        if w.chrome.hidden {
            self.full = true;
        } else if w.frame.is_some() {
            self.region(w, [0, 0, w.buffer.0, w.buffer.1]);
        }
    }

    pub(super) fn present(&mut self, w: &Window, im: &Image, resized: bool) {
        if self.full || w.chrome.hidden {
            self.full = true;
            return;
        }
        let width = im.w as usize;
        for (y, new) in im.pixels.chunks_exact(width).enumerate() {
            let mut span = 0..width;
            if let Some(old) = w.frame.as_ref().filter(|_| !resized) {
                let old = &old[y * width..(y + 1) * width];
                if old == new {
                    continue;
                }
                let different = |(a, b)| a != b;
                span.start = old.iter().zip(new).position(different).unwrap();
                span.end = old.iter().zip(new).rposition(different).unwrap() + 1;
            }
            self.region(
                w,
                [span.start as u32, y as u32, span.end as u32, y as u32 + 1],
            );
        }
    }
}

impl Display {
    pub(crate) fn track_damage(&mut self) {
        let size = self.native();
        self.damage = Some(Damage {
            size,
            scale: self
                .output
                .filter(|&(_, n, d)| n != d)
                .and_then(|(_, n, d)| x12_wire::scale::Scale::new(n, d)),
            rows: vec![size.width..0; size.height as usize],
            full: true,
        });
    }

    // Return None for a full refresh. Adjacent equal spans share one snapshot.
    pub(crate) fn patches(&mut self, force: bool) -> Option<Vec<(u32, u32, u32, Vec<u32>)>> {
        let d = self.damage.as_mut()?;
        let full =
            force || d.full || self.overlay.is_some() || self.stack.iter().any(|w| w.chrome.hidden);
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
                    rects.push((
                        row.start,
                        start as u32,
                        row.end - row.start,
                        (y - start) as u32,
                    ));
                }
            }
        }
        d.rows.fill(d.size.width..0);
        if full {
            return None;
        }
        Some(
            rects
                .into_iter()
                .map(|(x, y, w, h)| (x, y, w, self.compose(None, x, y, w, h, true)))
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
