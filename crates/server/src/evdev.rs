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
    touchpad: Option<Touchpad>,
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
    // Require BTN_LEFT and refuse mixed keyboard devices.
    if keyboard {
        let has = |key: usize| keys[key / 8] & (1 << (key % 8)) != 0;
        if ![1, 28, 29, 30, 56, 57].into_iter().all(has) || has(272) {
            return Err(io::Error::other(
                "Expected a keyboard without mouse buttons",
            ));
        }
    } else if keys[34] & 1 == 0 || keys[..32].iter().any(|&v| v != 0) {
        return Err(io::Error::other("Expected a pointer without keyboard keys"));
    }
    let touchpad = if !keyboard && axes[0] & 3 != 3 {
        Some(Touchpad::open(fd, &keys)?)
    } else {
        None
    };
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
        touchpad,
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
        if let Some(pad) = &mut source.touchpad {
            pad.event(event, events);
            continue;
        }
        match event {
            (2, 0 | 1 | 6 | 8, _) | (1, 272, _) if !source.keyboard => events.push(event),
            (1, 1..=255, 0..=2) if source.keyboard => events.push(event),
            _ => {}
        }
    }
    Ok(None)
}

/// Linux touchpads report an absolute primary contact and tool count.
/// Convert only complete single-finger reports to relative pointer motion.
#[derive(Default)]
struct Touchpad {
    pos: [i32; 2],
    resolution: [i32; 2],
    previous: Option<[i32; 2]>,
    remainder: [i64; 2],
    touching: bool,
    finger: bool,
}

impl Touchpad {
    fn open(fd: i32, keys: &[u8]) -> io::Result<Self> {
        let mut properties = [0u8; 8];
        let mut axes = [0u8; 8];
        // EVIOCGPROP, EVIOCGBIT(EV_ABS). Exclude direct touchscreens.
        if unsafe { ioctl(fd, 0x80084509, properties.as_mut_ptr()) } < 0
            || unsafe { ioctl(fd, 0x80084523, axes.as_mut_ptr()) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        let has = |key: usize| keys[key / 8] & (1 << (key % 8)) != 0;
        if properties[0] & 3 != 1 || axes[0] & 3 != 3 || !has(325) || !has(330) {
            return Err(io::Error::other(
                "Expected a relative mouse or indirect finger touchpad",
            ));
        }
        let mut pad = Self::default();
        for axis in 0..2 {
            let mut info = [0i32; 6];
            // EVIOCGABS seeds axes that may stay unchanged on first contact.
            if unsafe { ioctl(fd, 0x80184540 + axis as u64, info.as_mut_ptr()) } < 0 {
                return Err(io::Error::last_os_error());
            }
            if info[2] <= info[1] || info[5] <= 0 {
                return Err(io::Error::other("Touchpad needs calibrated X and Y axes"));
            }
            pad.pos[axis] = info[0];
            pad.resolution[axis] = info[5];
        }
        eprintln!("X12 touchpad enabled resolution={:?}", pad.resolution);
        Ok(pad)
    }

    fn event(&mut self, event: Event, events: &mut Vec<Event>) {
        match event {
            (3, axis @ 0..=1, value) => self.pos[axis as usize] = value,
            (1, 325 | 330, value) => {
                if event.1 == 325 {
                    self.finger = value != 0;
                } else {
                    self.touching = value != 0;
                }
                if !self.touching || !self.finger {
                    self.previous = None;
                    self.remainder = [0; 2];
                }
            }
            (1, 272, 0 | 1) => events.push(event),
            (0, 0, _) if self.touching && self.finger => {
                let Some(old) = self.previous.replace(self.pos) else {
                    return;
                };
                for (axis, start) in old.into_iter().enumerate() {
                    // 18 screen pixels/mm. Preserve fractional motion across reports.
                    let distance =
                        (i64::from(self.pos[axis]) - i64::from(start)) * 18 + self.remainder[axis];
                    let scale = i64::from(self.resolution[axis]);
                    self.remainder[axis] = distance % scale;
                    let delta = (distance / scale).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                    if delta != 0 {
                        events.push((2, axis as u16, delta));
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod touchpad_tests {
    use super::*;
    #[test]
    fn reports_reanchor_and_ignore_multiple_fingers() {
        let mut pad = Touchpad {
            resolution: [31, 31],
            ..Default::default()
        };
        let mut events = Vec::new();
        for event in [
            (1, 325, 1),
            (1, 330, 1),
            (3, 0, 900),
            (3, 1, 300),
            (0, 0, 0),
            (3, 0, 931),
            (3, 1, 269),
        ] {
            pad.event(event, &mut events);
        }
        assert!(events.is_empty());
        pad.event((0, 0, 0), &mut events);
        assert_eq!(events, [(2, 0, 18), (2, 1, -18)]);
        events.clear();
        for key in [330, 325] {
            for event in [
                (1, key, 0),
                (3, 0, 10),
                (0, 0, 0),
                (1, key, 1),
                (3, 0, 800),
                (0, 0, 0),
            ] {
                pad.event(event, &mut events);
            }
            assert!(events.is_empty());
        }
        for event in [
            (3, 0, 801),
            (0, 0, 0),
            (3, 0, 802),
            (0, 0, 0),
            (1, 272, 1),
            (1, 272, 0),
        ] {
            pad.event(event, &mut events);
        }
        assert_eq!(events, [(2, 0, 1), (1, 272, 1), (1, 272, 0)]);
    }
}
