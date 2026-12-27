//! Linux x86-64 CPU snapshot of a system-heap DMA-BUF. No GPU mappings.
use super::Image;
use std::{fs::File, io, os::fd::AsRawFd};
use x12_wire::layout::{Alpha, Descriptor, Layout, Plane};

extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut u8;
    fn munmap(addr: *mut u8, len: usize) -> i32;
}

pub fn capability() -> u32 {
    if std::env::var("X12_DMABUF").as_deref() == Ok("system")
        && std::path::Path::new("/proc/self/fdinfo").is_dir()
    {
        x12_wire::CAP_DMA_SYSTEM
    } else {
        0
    }
}

struct View(*mut u8, usize);

impl Drop for View {
    fn drop(&mut self) {
        unsafe { munmap(self.0, self.1) };
    }
}

fn sync(file: &File, flags: u64) -> Result<(), u32> {
    // DMA_BUF_IOCTL_SYNC on Linux x86-64. Retry EINTR and EAGAIN only.
    for _ in 0..8 {
        if unsafe { ioctl(file.as_raw_fd(), 0x40086200, &flags) } == 0 {
            return Ok(());
        }
        if !matches!(
            io::Error::last_os_error().kind(),
            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
        ) {
            break;
        }
    }
    Err(1)
}

pub fn import(image: Option<&mut Image>, data: &[u8], file: Option<File>) -> Result<Vec<u32>, u32> {
    let file = file.ok_or(2u32)?;
    if data.len() != 44 {
        return Err(2);
    }
    let mut words = data
        .chunks_exact(4)
        .map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    let [id, width, height, format, count, oh, ol, sh, sl, mh, ml] =
        std::array::from_fn(|_| words.next().unwrap());
    let im = image.filter(|im| im.id == id).ok_or(4u32)?;
    if (width, height) != (im.w, im.h) {
        return Err(2);
    }
    let alpha = match format {
        x12_wire::XRGB8888 => Alpha::Opaque,
        x12_wire::ARGB8888 => Alpha::Straight,
        _ => return Err(1),
    };
    if count != 1 || mh != 0 || ml != 0 {
        return Err(1);
    }
    let offset = (u64::from(oh) << 32) | u64::from(ol);
    let stride = (u64::from(sh) << 32) | u64::from(sl);
    if (offset | stride) & 3 != 0 {
        return Err(2);
    }
    let plane = Plane {
        storage: 1,
        offset,
        stride,
        layout: Layout::Linear,
    };
    let desc = Descriptor {
        width,
        height,
        format,
        alpha,
        planes: &[plane],
    };
    let fd = file.as_raw_fd();
    // Pin the received File throughout validation and access. Reject ordinary
    // files and other exporters before attempting any ioctl or mapping.
    let path = std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| 1u32)?;
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata().map_err(|_| 2u32)?;
    if metadata.mode() & 0o170000 != 0
        || !path.as_os_str().as_encoded_bytes().starts_with(b"/dmabuf:")
    {
        return Err(2);
    }
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).map_err(|_| 1u32)?;
    if !info.lines().any(|line| line == "exp_name:\tsystem") {
        return Err(1);
    }
    let size = metadata.len();
    let end = desc.linear_range(size).map_err(|_| 2u32)?.end;
    if end > 64 * 1024 * 1024 {
        return Err(3);
    }
    let mut snapshot = Vec::new();
    snapshot
        .try_reserve_exact(im.pixels.len())
        .map_err(|_| 3u32)?;
    let len = end as usize;
    let ptr = unsafe { mmap(std::ptr::null_mut(), len, 1, 1, fd, 0) };
    if ptr as isize == -1 {
        return Err(1);
    }
    let view = View(ptr, len);
    if ptr.is_null() {
        return Err(3);
    }
    sync(&file, 1)?; // START | READ
    for y in 0..height {
        let row = (offset + u64::from(y) * stride) as usize;
        for x in 0..width as usize {
            // The verified last row bounds every aligned load. Never borrow
            // externally writable pixels as a Rust slice or read row padding.
            let p = unsafe { view.0.add(row + x * 4).cast::<u32>().read_volatile() };
            snapshot.push(if alpha == Alpha::Opaque {
                p & 0xffffff
            } else {
                p ^ 0xff000000
            });
        }
    }
    sync(&file, 5)?; // END | READ
    im.pixels = snapshot;
    Ok(Vec::new())
}
