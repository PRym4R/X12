use super::{Display, Image, Size, Window};
use std::ops::Range;

// One union per scanline bounds storage even when many Presents coalesce.
pub(crate) struct Damage {
    size: Size,
    rows: Vec<Range<u32>>,
    pub(super) full: bool,
}

impl Damage {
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
            for y in w.y..w.y + w.h as i32 {
                self.span(y, w.x, w.x + w.w as i32);
            }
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
            self.span(
                w.y + y as i32,
                w.x + span.start as i32,
                w.x + span.end as i32,
            );
        }
    }
}

impl Display {
    pub(crate) fn track_damage(&mut self) {
        self.damage = Some(Damage {
            size: self.size,
            rows: vec![self.size.width..0; self.size.height as usize],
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
        d.rows.fill(self.size.width..0);
        if full {
            return None;
        }
        Some(
            rects
                .into_iter()
                .map(|(x, y, w, h)| (x, y, w, self.snapshot(None, x, y, w, h)))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
