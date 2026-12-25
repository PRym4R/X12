//! Reference layout rules for future buffer imports. No native handles or wire ABI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alpha {
    Opaque,
    Straight,
    Premultiplied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Linear,
    Backend { namespace: u32, modifier: u64 },
}

#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub storage: u32,
    pub offset: u64,
    pub stride: u64,
    pub layout: Layout,
}

pub struct Descriptor<'a> {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub alpha: Alpha,
    pub planes: &'a [Plane],
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported,
    Invalid,
    OutOfBounds,
}

impl Plane {
    fn extent(&self, row: u64, rows: u32, storage_len: u64) -> Result<std::ops::Range<u64>, Error> {
        if self.layout != Layout::Linear {
            return Err(Error::Unsupported);
        }
        if self.storage == 0 || row == 0 || rows == 0 || self.stride < row {
            return Err(Error::Invalid);
        }
        let end = self
            .stride
            .checked_mul(u64::from(rows - 1))
            .and_then(|n| n.checked_add(self.offset))
            .and_then(|n| n.checked_add(row))
            .filter(|&n| n <= storage_len)
            .ok_or(Error::OutOfBounds)?;
        Ok(self.offset..end)
    }
}

/// Reference-only two-plane 4:2:0 geometry. The adapter resolves canonical
/// storage IDs to trusted lengths. No YUV wire format is assigned here.
pub fn nv12_ranges(
    width: u32,
    height: u32,
    planes: [Plane; 2],
    storage: &std::collections::BTreeMap<u32, u64>,
) -> Result<[std::ops::Range<u64>; 2], Error> {
    let [y, uv] = planes;
    let size = |p: Plane| storage.get(&p.storage).copied().ok_or(Error::Invalid);
    let luma = y.extent(u64::from(width), height, size(y)?)?;
    let chroma = uv.extent(
        u64::from(width.div_ceil(2)) * 2,
        height.div_ceil(2),
        size(uv)?,
    )?;
    if y.storage == uv.storage && luma.start < chroma.end && chroma.start < luma.end {
        return Err(Error::Invalid);
    }
    Ok([luma, chroma])
}

impl Descriptor<'_> {
    /// Validate the packed linear profile against a trusted storage extent.
    /// A valid extent alone never grants a right to import or map the object.
    pub fn linear_range(&self, storage_len: u64) -> Result<std::ops::Range<u64>, Error> {
        let [plane] = self.planes else {
            return Err(Error::Unsupported);
        };
        if plane.layout != Layout::Linear
            || !matches!(
                (self.format, self.alpha),
                (crate::XRGB8888, Alpha::Opaque)
                    | (crate::ARGB8888, Alpha::Straight | Alpha::Premultiplied)
            )
        {
            return Err(Error::Unsupported);
        }
        plane.extent(u64::from(self.width) * 4, self.height, storage_len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_chroma_extent_and_storage_boundaries() {
        let y = Plane {
            storage: 1,
            offset: 1,
            stride: 6,
            layout: Layout::Linear,
        };
        let uv = Plane {
            storage: 2,
            offset: 2,
            stride: 8,
            layout: Layout::Linear,
        };
        let mut storage = std::collections::BTreeMap::from([(1, 18), (2, 16)]);
        let ranges = |uv, storage: &std::collections::BTreeMap<u32, u64>| {
            nv12_ranges(5, 3, [y, uv], storage)
        };
        assert_eq!(ranges(uv, &storage), Ok([1..18, 2..16]));
        storage.insert(2, 15);
        assert_eq!(ranges(uv, &storage), Err(Error::OutOfBounds));
        storage.insert(1, 32);
        let shared = Plane {
            storage: 1,
            offset: 18,
            ..uv
        };
        assert_eq!(ranges(shared, &storage), Ok([1..18, 18..32]));
        assert_eq!(
            ranges(
                Plane {
                    offset: 17,
                    ..shared
                },
                &storage
            ),
            Err(Error::Invalid)
        );
        assert_eq!(
            ranges(Plane { stride: 5, ..uv }, &storage),
            Err(Error::Invalid)
        );
        assert_eq!(
            ranges(
                Plane {
                    offset: u64::MAX,
                    ..uv
                },
                &storage
            ),
            Err(Error::OutOfBounds)
        );
        assert_eq!(
            ranges(Plane { storage: 3, ..uv }, &storage),
            Err(Error::Invalid)
        );
        assert_eq!(
            ranges(
                Plane {
                    layout: Layout::Backend {
                        namespace: 7,
                        modifier: 0
                    },
                    ..uv
                },
                &storage
            ),
            Err(Error::Unsupported)
        );
    }

    #[test]
    fn odd_stride_and_offset_are_valid_without_final_padding() {
        let p = Plane {
            storage: 1,
            offset: 5,
            stride: 13,
            layout: Layout::Linear,
        };
        let mut d = Descriptor {
            width: 3,
            height: 2,
            format: crate::ARGB8888,
            alpha: Alpha::Premultiplied,
            planes: &[p],
        };
        assert_eq!(d.linear_range(30), Ok(5..30));
        assert_eq!(d.linear_range(29), Err(Error::OutOfBounds));
        d.height = 0;
        assert_eq!(d.linear_range(30), Err(Error::Invalid));
    }

    #[test]
    fn checked_extent_and_explicit_layout_dispatch() {
        let p = Plane {
            storage: 1,
            offset: 0,
            stride: 4,
            layout: Layout::Linear,
        };
        let check = |planes: &[Plane], alpha| {
            Descriptor {
                width: 1,
                height: 3,
                format: crate::XRGB8888,
                alpha,
                planes,
            }
            .linear_range(u64::MAX)
        };
        for bad in [
            Plane {
                stride: u64::MAX,
                ..p
            },
            Plane {
                offset: u64::MAX - 10,
                ..p
            },
            Plane {
                offset: u64::MAX,
                ..p
            },
        ] {
            assert_eq!(check(&[bad], Alpha::Opaque), Err(Error::OutOfBounds));
        }
        assert_eq!(
            check(&[Plane { stride: 3, ..p }], Alpha::Opaque),
            Err(Error::Invalid)
        );
        assert_eq!(check(&[p, p], Alpha::Opaque), Err(Error::Unsupported));
        assert_eq!(check(&[p], Alpha::Straight), Err(Error::Unsupported));
        let tiled = Plane {
            layout: Layout::Backend {
                namespace: 1,
                modifier: 0,
            },
            ..p
        };
        assert_eq!(check(&[tiled], Alpha::Opaque), Err(Error::Unsupported));
    }
}
