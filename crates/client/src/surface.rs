//! Integer-density backing images for the single-image client profile.
use super::Client;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub image: u32,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

impl Surface {
    fn layout(image: u32, width: u32, height: u32, scale: u32) -> Option<Self> {
        if image == 0 || width == 0 || height == 0 || !matches!(scale, 1 | 2) {
            return None;
        }
        Some(Self {
            image,
            width,
            height,
            scale,
            pixel_width: width.checked_mul(scale)?,
            pixel_height: height.checked_mul(scale)?,
        })
    }
}

impl Client {
    /// Prepare an image for the current logical size and output ratio.
    /// Reallocation discards the old image, but preserves the window snapshot.
    /// Redraw the entire image before presenting. Drain queued requests first.
    pub fn prepare_surface(
        &mut self,
        image: u32,
        width: u32,
        height: u32,
        num: u32,
        den: u32,
    ) -> Result<Surface, i32> {
        if self.failed {
            return Err(-1);
        }
        if self.batch.busy() {
            return Err(-2);
        }
        let setup = self
            .setup()
            .filter(|s| s.features & x12_wire::CAP_SCALE != 0)
            .ok_or(1)?;
        if den == 0 || num < den || u64::from(num) > 4 * u64::from(den) {
            return Err(2);
        }
        let base = Surface::layout(image, width, height, 1).ok_or(2)?;
        if self.image.is_some_and(|(id, _, _)| id != image) || width.max(height) > setup.image_side
        {
            return Err(3);
        }
        let target = Surface::layout(image, width, height, 2)
            .filter(|s| num > den && s.pixel_width.max(s.pixel_height) <= setup.image_side)
            .unwrap_or(base);
        if self.image == Some((image, target.pixel_width, target.pixel_height)) {
            return Ok(target);
        }
        if self.image.is_some() {
            self.destroy_image(image)?;
        }
        match self.create_image(image, target.pixel_width, target.pixel_height) {
            Ok(()) => Ok(target),
            Err(3) if target.scale == 2 => {
                self.create_image(image, width, height)?;
                Ok(base)
            }
            Err(code) => Err(code),
        }
    }

    /// Commit a prepared image using its logical extent and actual density.
    pub fn present_surface(&mut self, window: u32, s: Surface) -> Result<(), i32> {
        if Surface::layout(s.image, s.width, s.height, s.scale) != Some(s) {
            return Err(2);
        }
        if self.image != Some((s.image, s.pixel_width, s.pixel_height)) {
            return Err(4);
        }
        self.present_scaled(window, s.image, s.width, s.height, s.scale, 1)
    }
}

#[test]
fn reject_unrepresentable_layouts() {
    assert!(Surface::layout(1, u32::MAX, 2, 2).is_none());
    assert!(Surface::layout(1, 1, 0, 1).is_none());
    assert!(Surface::layout(1, 1, 1, 3).is_none());
}

#[test]
fn retry_only_a_resource_rejection_at_unity() {
    use std::io::{sink, Cursor};
    use x12_wire::{Frame, CAP_SCALE};
    for code in [2u32, 3] {
        let mut replies = Vec::new();
        for (seq, kind, minor, words) in [
            (1, 1, 0, vec![1, 0, 2, 65536, 2048, 1, 12, CAP_SCALE]),
            (2, 2, 2, vec![code]),
            (3, 1, 2, vec![]),
        ] {
            Frame {
                kind,
                major: 0,
                minor,
                seq,
                time: 0,
                data: words.into_iter().flat_map(u32::to_be_bytes).collect(),
            }
            .write(&mut replies)
            .unwrap();
        }
        let mut c = Client::open_v02(Cursor::new(replies), sink(), CAP_SCALE, 0).unwrap();
        let result = c.prepare_surface(7, 960, 640, 3, 2);
        if code == 3 {
            assert_eq!(result.unwrap().scale, 1);
            assert_eq!(c.image, Some((7, 960, 640)));
        } else {
            assert_eq!(result, Err(2));
            assert_eq!(c.image, None);
        }
    }
}
