//! One-axis transforms for negotiated surface scaling and physical output.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    num: i128,
    den: i128,
}

impl Scale {
    pub fn new(num: u32, den: u32) -> Option<Self> {
        (num != 0 && den != 0).then_some(Self {
            num: num.into(),
            den: den.into(),
        })
    }

    /// Surface-local allocation covers the entire logical extent.
    pub fn buffer_pixels(self, logical: u32) -> Option<u32> {
        let pixels = (i128::from(logical) * self.num + self.den - 1) / self.den;
        u32::try_from(pixels).ok().filter(|&n| n != 0)
    }

    /// Both sides of an output-local edge round ties towards positive infinity.
    pub fn physical_edge(self, logical: i64) -> Option<i64> {
        let doubled = i128::from(logical) * self.num * 2;
        i64::try_from((doubled + self.den).div_euclid(2 * self.den)).ok()
    }

    /// Greatest logical edge mapped at or before the given physical pixel.
    pub fn hit(self, physical: i64) -> Option<i64> {
        let limit = (2 * i128::from(physical) + 1) * self.den - 1;
        i64::try_from(limit.div_euclid(2 * self.num)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_tiles_and_hit_testing() {
        for (n, d) in [(1, 1), (5, 4), (3, 2), (2, 1), (2, 3)] {
            let s = Scale::new(n, d).unwrap();
            let mut next = s.physical_edge(-513).unwrap();
            for x in -513..513 {
                let left = s.physical_edge(x).unwrap();
                let right = s.physical_edge(x + 1).unwrap();
                assert_eq!(left, next);
                for p in left..right {
                    assert_eq!(s.hit(p), Some(x));
                }
                next = right;
            }
            assert_eq!(next, s.physical_edge(513).unwrap());
        }
    }

    #[test]
    fn independent_surface_and_output_scales() {
        let buffer = Scale::new(2, 1).unwrap();
        let output = Scale::new(5, 4).unwrap();
        assert_eq!(
            [320, 200].map(|n| buffer.buffer_pixels(n)),
            [Some(640), Some(400)]
        );
        assert_eq!(
            [320, 200].map(|n| output.physical_edge(n)),
            [Some(400), Some(250)]
        );
        assert_eq!(
            [-2, 0, 1, 2, 3, 4].map(|n| output.physical_edge(n).unwrap()),
            [-2, 0, 1, 3, 4, 5]
        );
        assert_eq!(output.buffer_pixels(1), Some(2));
    }

    #[test]
    fn extreme_values_fail_without_wrapping() {
        assert!(Scale::new(0, 1).is_none() && Scale::new(1, 0).is_none());
        let large = Scale::new(u32::MAX, 1).unwrap();
        assert_eq!(large.physical_edge(i64::MIN), None);
        assert_eq!(large.buffer_pixels(u32::MAX), None);
        assert_eq!(Scale::new(1, u32::MAX).unwrap().hit(i64::MAX), None);
    }
}
