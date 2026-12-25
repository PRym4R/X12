//! Linux x86-64 fbdev ABI. Query the open device without changing its mode.
use std::{fs::File, io, os::fd::AsRawFd};

const FBIOGET_VSCREENINFO: u64 = 0x4600;
const FBIOGET_FSCREENINFO: u64 = 0x4602;

unsafe extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

pub fn query(file: &File) -> io::Result<[usize; 4]> {
    // linux/fb.h: fb_var_screeninfo and fb_fix_screeninfo, respectively.
    let mut var = [0u32; 40];
    let mut fix = [0u64; 10];
    // SAFETY: the two read-only queries write 160 and 80 bytes respectively.
    // Both aligned buffers and the borrowed file live throughout the calls.
    unsafe {
        if ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO, var.as_mut_ptr()) < 0
            || ioctl(file.as_raw_fd(), FBIOGET_FSCREENINFO, fix.as_mut_ptr()) < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    mode(var, fix)
}

fn mode(var: [u32; 40], fix: [u64; 10]) -> io::Result<[usize; 4]> {
    // Fixed info packs smem_len/type, type_aux/visual and line_length/padding.
    let size = fix[3] as u32;
    let stride = fix[6] as u32;
    let [w, h, _, _, x, y, bits, gray, ..] = var;
    if fix[3] >> 32 != 0 || fix[4] >> 32 != 2 // packed pixels, true color
        || x != 0 || y != 0 || gray != 0 || var[20] != 0
        || var[8..17] != [16, 8, 0, 8, 8, 0, 0, 8, 0]
        || var[18] != 0 || !matches!(bits, 24 | 32)
        || u64::from(stride) * u64::from(h) > u64::from(size)
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "fbdev requires packed BGR24 or BGRX32 with zero offsets and sufficient memory",
        ));
    }
    Ok([w as usize, h as usize, bits as usize, stride as usize])
}

#[test]
fn checks_layout_before_writing() {
    let mut var = [0; 40];
    var[..8].copy_from_slice(&[640, 400, 640, 400, 0, 0, 32, 0]);
    var[8..17].copy_from_slice(&[16, 8, 0, 8, 8, 0, 0, 8, 0]);
    let mut fix = [0; 10];
    fix[3] = 2688 * 400;
    fix[4] = 2 << 32;
    fix[6] = 2688;
    assert_eq!(mode(var, fix).unwrap(), [640, 400, 32, 2688]);
    for i in [4, 5, 7, 8, 18, 20] {
        let mut bad = var;
        bad[i] += 1;
        assert!(mode(bad, fix).is_err());
    }
    fix[3] -= 1;
    assert!(mode(var, fix).is_err());
}
