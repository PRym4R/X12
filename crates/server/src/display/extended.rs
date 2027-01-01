// Top-aligned, equal physical modes with independent logical extents.
use super::{Display, Size};
use x12_wire::scale::Scale;

#[derive(Clone, Copy)]
pub(crate) struct Layout {
    pub ratios: [u32; 4],
    pub split: u32,
    width: u32,
    height: u32,
    logical: Size,
}

type Patch = (u32, u32, u32, Vec<u32>);

impl Layout {
    #[cfg(any(feature = "kms", test))]
    pub fn new(native: Size, left: (u32, u32), right: &str) -> Option<Self> {
        let (n, d) = right.split_once('/')?;
        let ratios = [left.0, left.1, n.parse().ok()?, d.parse().ok()?];
        // Keep the fragment shader's signed integer hit formula in range.
        if native.width % 2 != 0
            || native.width < 2
            || native.height == 0
            || ratios
                .chunks_exact(2)
                .any(|r| r[1] == 0 || r[0] < r[1] || r[0] > 65535 || r[0] > r[1].saturating_mul(4))
        {
            return None;
        }
        let mut layout = Self {
            ratios,
            split: 0,
            width: native.width / 2,
            height: native.height,
            logical: native,
        };
        let size = |side| {
            let s = layout.scale(side);
            (
                s.hit(i64::from(layout.width - 1)).unwrap() as u32 + 1,
                s.hit(i64::from(layout.height - 1)).unwrap() as u32 + 1,
            )
        };
        let (lw, lh) = size(0);
        let (rw, rh) = size(1);
        layout.split = lw;
        layout.logical = Size {
            width: lw + rw,
            height: lh.max(rh),
        };
        Some(layout)
    }

    fn scale(self, side: usize) -> Scale {
        Scale::new(self.ratios[2 * side], self.ratios[2 * side + 1]).unwrap()
    }

    pub fn hit(self, x: u32, y: u32) -> (u32, u32) {
        let side = usize::from(x >= self.width);
        let s = self.scale(side);
        let hit = |p| s.hit(i64::from(p)).unwrap() as u32;
        (
            hit(x - side as u32 * self.width) + side as u32 * self.split,
            hit(y),
        )
    }

    // Keep the pointer at the same logical height when crossing the seam.
    pub fn cross_y(self, old_x: u32, x: u32, y: u32) -> u32 {
        if (old_x < self.width) == (x < self.width) {
            return y;
        }
        let row = self.hit(old_x, y).1;
        let s = self.scale(usize::from(x >= self.width));
        s.physical_edge(row.into())
            .unwrap()
            .min(i64::from(self.height - 1)) as u32
    }

    // Map logical damage into one or two physical patches. Clip at the
    // panel boundary before sampling, including the last fractional pixel.
    pub fn project(self, patches: Vec<Patch>) -> Vec<Patch> {
        let mut result = Vec::new();
        for (x, y, w, pixels) in patches {
            let h = pixels.len() as u32 / w;
            for side in 0..2 {
                let s = self.scale(side);
                let base = side as u32 * self.split;
                let edge = |v: u32, max: u32| {
                    s.physical_edge(i64::from(v)).unwrap().min(max.into()) as u32
                };
                let l = edge(x.saturating_sub(base), self.width);
                let r = edge((x + w).saturating_sub(base), self.width);
                let t = edge(y, self.height);
                let b = edge(y + h, self.height);
                if l >= r || t >= b {
                    continue;
                }
                let cols: Vec<_> = (l..r)
                    .map(|px| s.hit(px.into()).unwrap() as u32 + base - x)
                    .collect();
                let mut mapped = Vec::with_capacity(((r - l) * (b - t)) as usize);
                for py in t..b {
                    let row = (s.hit(py.into()).unwrap() as u32 - y) * w;
                    mapped.extend(cols.iter().map(|&col| pixels[(row + col) as usize]));
                }
                result.push((side as u32 * self.width + l, t, r - l, mapped));
            }
        }
        result
    }
}

impl Display {
    #[cfg(any(feature = "kms", test))]
    pub(crate) fn configure_pair(&mut self, right: &str) -> std::io::Result<()> {
        let (size, n, d) = self.output.unwrap();
        let layout = Layout::new(size, (n, d), right).ok_or_else(|| {
            std::io::Error::other("Expected output ratios 1/1 through 4/1 with terms up to 65535")
        })?;
        self.size = layout.logical;
        self.layout = Some(layout);
        Ok(())
    }

    pub(crate) fn scene_size(&self) -> Size {
        self.layout.map_or_else(|| self.native(), |l| l.logical)
    }

    // A physical read may straddle two widely separated logical rows.
    // Compose only the contributing tile on each side, keeping owner filtering.
    pub(super) fn read_pair(
        &self,
        layout: Layout,
        viewer: Option<u32>,
        [x, y, w, h]: [u32; 4],
        out: &mut [u32],
    ) {
        for side in 0..2 {
            let left = x.max(side * layout.width);
            let right = (x + w).min((side + 1) * layout.width);
            if left >= right {
                continue;
            }
            let (sx, sy) = layout.hit(left, y);
            let (ex, ey) = layout.hit(right - 1, y + h - 1);
            let width = ex - sx + 1;
            let tile = self.compose(viewer, sx, sy, width, ey - sy + 1, false);
            let cols: Vec<_> = (left..right).map(|px| layout.hit(px, y).0 - sx).collect();
            for row in 0..h {
                let src = (layout.hit(left, y + row).1 - sy) * width;
                let dst = (row * w + left - x) as usize;
                for (i, &col) in cols.iter().enumerate() {
                    out[dst + i] = tile[(src + col) as usize];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_scale_partial_damage_and_private_reads() {
        for (left, right) in [((1, 1), "3/2"), ((5, 4), "1/1"), ((3, 2), "5/4")] {
            let mut d = Display::default();
            let native = Size {
                width: 82,
                height: 31,
            };
            d.set_output(native, left.0, left.1).unwrap();
            d.configure_pair(right).unwrap();
            let l = d.layout.unwrap();
            assert_eq!(d.logical_point(40, 0), (l.split - 1, 0));
            assert_eq!(d.logical_point(41, 0), (l.split, 0));
            assert_eq!(
                d.logical_point(40, 9).1,
                d.logical_point(41, l.cross_y(40, 41, 9)).1
            );
            let mut im = crate::Image {
                id: 1,
                w: 8,
                h: 6,
                pixels: (1..=48).collect(),
            };
            d.execute(1, 7, &[1, l.split - 4, 2, 8, 6], None).unwrap();
            d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
            let mut screen = d.compose(None, 0, 0, 82, 31, true);
            d.track_damage();
            assert!(d.patches(true).is_none());
            for step in 0..3 {
                im.pixels[10..15].fill(88 + step);
                d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
                for (x, y, w, data) in l.project(d.patches(false).unwrap()) {
                    for (i, row) in data.chunks_exact(w as usize).enumerate() {
                        let at = (y as usize + i) * 82 + x as usize;
                        screen[at..at + row.len()].copy_from_slice(row);
                    }
                }
                let mut full = vec![0; 82 * 31];
                d.compose_full_into(&mut full);
                assert_eq!(screen, full);
                let logical = d.desktop();
                for y in 0..31 {
                    for x in 0..82 {
                        let (lx, ly) = d.logical_point(x, y);
                        assert_eq!(
                            screen[(y * 82 + x) as usize],
                            logical[(ly * d.size.width + lx) as usize]
                        );
                    }
                }
                let tile = d
                    .execute(1, x12_wire::READ_OUTPUT, &[35, 4, 12, 1], None)
                    .unwrap();
                assert_eq!(tile, &screen[4 * 82 + 35..4 * 82 + 47]);
                assert_eq!(
                    d.execute(2, x12_wire::READ_OUTPUT, &[35, 4, 12, 1], None)
                        .unwrap(),
                    vec![0; 12]
                );
            }
            assert!(d.change_scale("2/1").is_none());
        }
    }

    #[test]
    fn mixed_scale_limits_and_rounding() {
        let size = Size {
            width: 1600,
            height: 600,
        };
        let l = Layout::new(size, (1, 1), "3/2").unwrap();
        assert_eq!((l.logical.width, l.logical.height), (1333, 600));
        assert_eq!(l.hit(1599, 599), (1332, 399));
        assert_eq!(l.cross_y(799, 800, 599), 599);
        for bad in ["0/0", "1/2", "5/1", "65536/65536", "3"] {
            assert!(Layout::new(size, (1, 1), bad).is_none());
        }
    }
}
