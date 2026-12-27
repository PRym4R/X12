//! Linux x86-64 evdev. Closing the file drops EVIOCGRAB.
use std::{
    fs::File,
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

unsafe extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

type Event = (u16, u16, i32);
pub struct Device {
    file: File,
    keyboard: bool,
    pending: std::collections::VecDeque<((i64, i64), Event)>,
}

// Keep an O_PATH reference so the original inode cannot be recycled while
// switched away. This descriptor cannot read events or retain EVIOCGRAB.
pub struct Binding<'a> {
    path: &'a Path,
    node: File,
    keyboard: bool,
}

impl<'a> Binding<'a> {
    pub fn new(path: &'a Path, keyboard: bool) -> io::Result<Self> {
        let node = File::options()
            .read(true)
            .custom_flags(0x200000)
            .open(path)?;
        let meta = node.metadata()?;
        if !meta.file_type().is_char_device() || ((meta.rdev() >> 8) & 0xfff) != 13 {
            return Err(io::Error::other("Expected a Linux input device"));
        }
        Ok(Self {
            path,
            node,
            keyboard,
        })
    }

    pub fn acquire(&self) -> io::Result<Device> {
        let path = self.path;
        let keyboard = self.keyboard;
        // Resolve symlinks without opening a replacement device for I/O.
        let current = File::options()
            .read(true)
            .custom_flags(0x200000)
            .open(path)?;
        let expected = self.node.metadata()?;
        let actual = current.metadata()?;
        if (expected.dev(), expected.ino(), expected.rdev())
            != (actual.dev(), actual.ino(), actual.rdev())
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Input device changed during VT switch",
            ));
        }
        // Reopen the checked inode, applying the current credentials and ACL.
        let file = File::options()
            .read(true)
            .custom_flags(0x800 | 0x100)
            .open(format!("/proc/self/fd/{}", current.as_raw_fd()))?;
        configure(file, keyboard)
    }
}

// Rebinding changes the pinned identity. Only an explicit operator signal
// after device loss may do that. VT acquisition uses the existing binding.
pub fn retry<'a>(
    path: Option<&'a Path>,
    keyboard: bool,
    binding: &mut Option<Binding<'a>>,
    device: &mut Option<Device>,
) {
    let Some(path) = path else { return };
    if binding.is_some() || device.is_some() {
        return;
    }
    let name = if keyboard { "keyboard" } else { "mouse" };
    match Binding::new(path, keyboard).and_then(|b| Ok((b.acquire()?, b))) {
        Ok((d, b)) => {
            *binding = Some(b);
            *device = Some(d);
            eprintln!("Reconnected {name}");
        }
        Err(e) => eprintln!("Cannot reconnect {name}: {e}"),
    }
}

fn configure(file: File, keyboard: bool) -> io::Result<Device> {
    let fd = file.as_raw_fd();
    let mut axes = [0u8; 8];
    let mut keys = [0u8; 96];
    // EVIOCGBIT(EV_REL, 8) and EVIOCGBIT(EV_KEY, 96) encode the buffer sizes.
    unsafe {
        if ioctl(fd, 0x80084522, axes.as_mut_ptr()) < 0
            || ioctl(fd, 0x80604521, keys.as_mut_ptr()) < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    // Require REL_X, REL_Y and BTN_LEFT. Refuse mixed keyboard devices.
    if keyboard {
        let has = |key: usize| keys[key / 8] & (1 << (key % 8)) != 0;
        if ![1, 28, 29, 30, 56, 57].into_iter().all(has) || has(272) {
            return Err(io::Error::other(
                "Expected a keyboard without mouse buttons",
            ));
        }
    } else if axes[0] & 3 != 3 || keys[34] & 1 == 0 || keys[..32].iter().any(|&v| v != 0) {
        return Err(io::Error::other(
            "Expected a relative mouse without keyboard keys",
        ));
    }
    // EVIOCGRAB takes a nonzero scalar to request exclusive delivery.
    if unsafe { ioctl(fd, 0x40044590, 1usize) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // EVIOCSCLOCKID takes a pointer to a Linux clockid_t (CLOCK_MONOTONIC).
    let clock = 1i32;
    if unsafe { ioctl(fd, 0x400445a0, &clock) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Device {
        file,
        keyboard,
        pending: Default::default(),
    })
}

fn refill(device: &mut Device) -> io::Result<()> {
    if !device.pending.is_empty() {
        return Ok(());
    }
    let mut buf = [0; 24 * 64];
    let n = match device.file.read(&mut buf) {
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
        result => result?,
    };
    if n == 0 || n % 24 != 0 {
        return Err(io::Error::other("Invalid evdev read"));
    }
    for b in buf[..n].chunks_exact(24) {
        let kind = u16::from_le_bytes([b[16], b[17]]);
        let code = u16::from_le_bytes([b[18], b[19]]);
        let value = i32::from_le_bytes(b[20..24].try_into().unwrap());
        if (kind, code) == (0, 3) {
            return Err(io::Error::other("Lost evdev synchronization"));
        }
        let stamp = (
            i64::from_le_bytes(b[..8].try_into().unwrap()),
            i64::from_le_bytes(b[8..16].try_into().unwrap()),
        );
        device.pending.push_back((stamp, (kind, code, value)));
    }
    Ok(())
}

// Merge both streams before a click can change keyboard focus. Retain unread
// records across batches, including sync markers, until their turn arrives.
pub fn read(
    mut pointer: Option<&mut Device>,
    mut keys: Option<&mut Device>,
    events: &mut Vec<Event>,
) -> io::Result<Option<bool>> {
    for _ in 0..128 {
        for device in [pointer.as_deref_mut(), keys.as_deref_mut()]
            .into_iter()
            .flatten()
        {
            if let Err(err) = refill(device) {
                if err.raw_os_error() == Some(19) {
                    // ENODEV
                    return Ok(Some(device.keyboard));
                }
                return Err(err);
            }
        }
        let source = match (pointer.as_deref_mut(), keys.as_deref_mut()) {
            (Some(mouse), Some(k)) => match (mouse.pending.front(), k.pending.front()) {
                (None, None) => break,
                (None, _) => k,
                (Some(m), Some(key)) if key.0 <= m.0 => k,
                _ => &mut *mouse,
            },
            (Some(d), None) | (None, Some(d)) => d,
            (None, None) => break,
        };
        let Some((_, event)) = source.pending.pop_front() else {
            break;
        };
        match event {
            (2, 0 | 1 | 6 | 8, _) | (1, 272, _) if !source.keyboard => events.push(event),
            (1, 1..=255, 0..=2) if source.keyboard => events.push(event),
            _ => {}
        }
    }
    Ok(None)
}
