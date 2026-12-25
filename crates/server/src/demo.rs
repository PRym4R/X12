use super::{serve_with_input, InputPort, Session, Shared};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    sync::mpsc,
    thread,
};
use std::{
    process::{Command, Stdio},
    time::Instant,
};

pub fn run(mode: &str) -> io::Result<()> {
    if std::process::id() != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let dims: Vec<usize> = mode.split(',').filter_map(|s| s.parse().ok()).collect();
    let &[w, h, bpp, stride] = dims.as_slice() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    if !(640..=4096).contains(&w)
        || !(400..=2160).contains(&h)
        || !matches!(bpp, 24 | 32)
        || stride < w * (bpp / 8)
        || stride > 32768
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut fb = File::options().write(true).open("/dev/fb0")?;
    let shared = Shared::default();
    shared.lock().unwrap().decorated = true;
    let mut decor = super::display::decor::Renderer::start("/decor").ok();
    let keys = match decor.as_mut().and_then(|r| r.configure(&shared).ok()) {
        Some(keys) => keys,
        None => {
            decor = None;
            eprintln!("Decorator configuration unavailable");
            [[0; 4]; 256]
        }
    };
    let (tx, rx) = mpsc::sync_channel(128);
    let start = Instant::now();

    let editor = std::env::var_os("x12editor").is_some();
    let ids: &[u32] = if editor { &[4] } else { &[2, 3] };
    for &id in ids {
        let session = Session {
            id,
            display: shared.clone(),
        };
        let mut app = Command::new(if editor { "/edit" } else { "/client" })
            .arg(id.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let reader = app.stdout.take().unwrap();
        let writer = app.stdin.take().unwrap();
        let (outgoing, frames) = mpsc::sync_channel(64);
        shared.lock().unwrap().wm.attach(id, outgoing.clone());
        let (ready, wait) = mpsc::channel();
        let port = InputPort {
            layout: None,
            outgoing,
            repaint: Some(tx.clone()),
        };
        let cleanup = tx.clone();
        thread::spawn(move || {
            if let Err(err) = super::write_frames(writer, frames, start, Some(ready)) {
                eprintln!("Writer {id}: {err}");
            }
        });
        thread::spawn(move || {
            if let Err(err) = serve_with_input(reader, io::sink(), session, start, Some(port)) {
                eprintln!("Session {id}: {err}");
            }
            let _ = cleanup.send((u16::MAX, id as u16, 0));
            eprintln!("Client {id} exit: {:?}", app.wait());
        });
        // A startup Sync establishes deterministic initial stacking.
        wait.recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|_| io::ErrorKind::TimedOut)?;
    }

    if editor {
        let mut d = shared.lock().unwrap();
        d.apply_initial_focus(4, 1);
    }
    for entry in fs::read_dir("/dev/input")? {
        let path = entry?.path();
        if !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("event")
        {
            continue;
        }
        let mut device = File::open(path)?;
        let tx = tx.clone();
        thread::spawn(move || {
            let mut b = [0u8; 24];
            while device.read_exact(&mut b).is_ok() {
                let kind = u16::from_le_bytes([b[16], b[17]]);
                let code = u16::from_le_bytes([b[18], b[19]]);
                let v = i32::from_le_bytes(b[20..24].try_into().unwrap());
                if tx.send((kind, code, v)).is_err() {
                    break;
                }
            }
        });
    }

    let (mut x, mut y) = (320i32, 200i32);

    let mut bytes = vec![0; stride * h];
    let scale = (w / 8).min(h / 5);
    let (vw, vh) = (scale * 8, scale * 5);
    let mut scene = vec![0; stride * h];
    let manager = shared.lock().unwrap().controller.clone();
    let mut modifiers = 0u32;
    let mut full = true;
    let mut previous = (320usize, 200usize);
    let mut samples = [0; 2];
    let origin = (h - vh) / 2 * stride + (w - vw) / 2 * (bpp / 8);
    let columns: Vec<_> = (0..vw).map(|col| col * 640 / vw).collect();
    eprintln!("X12 ready");
    loop {
        let pos = (x as usize, y as usize);
        if full || pos != previous {
            let start = Instant::now();
            if full {
                if let Some(renderer) = decor.as_mut() {
                    if let Err(err) = renderer.refresh(&shared) {
                        eprintln!("Decorator offline: {err}");
                        decor = None;
                    }
                }
                let pixels = shared.lock().unwrap().desktop();
                for row in 0..vh {
                    let src = (row * 400 / vh) * 640;
                    for (col, &sx) in columns.iter().enumerate() {
                        let p = pixels[src + sx].to_le_bytes();
                        let at = origin + row * stride + col * (bpp / 8);
                        scene[at..at + bpp / 8].copy_from_slice(&p[..bpp / 8]);
                    }
                }
            }
            // Restore only scanlines touched by the old or new sprite.
            let bands = if full {
                [0..scene.len(), 0..0]
            } else {
                damage(previous.1, pos.1, vh, h, stride)
            };
            for band in &bands {
                bytes[band.clone()].copy_from_slice(&scene[band.clone()]);
            }
            cursor(&mut bytes[origin..], stride, bpp / 8, (vw, vh), pos);
            let mut written = 0;
            for band in bands {
                if band.is_empty() {
                    continue;
                }
                fb.seek(SeekFrom::Start(band.start as u64))?;
                fb.write_all(&bytes[band.clone()])?;
                written += band.len();
            }
            let count = &mut samples[full as usize];
            if *count < 8 {
                let us = start.elapsed().as_micros();
                eprintln!("render full={full} bytes={written} us={us}");
                *count += 1;
            }
            previous = pos;
            full = false;
        }
        let Ok(first) = rx.recv() else { break };
        for (kind, code, v) in std::iter::once(first).chain(rx.try_iter().take(127)) {
            let mut display = shared.lock().unwrap();
            let [mut action, dx, dy, flags] = keys.get(code as usize).copied().unwrap_or_default();
            if kind == 1 {
                let flag = match code {
                    42 => 1,
                    54 => 2,
                    29 => 4,
                    97 => 8,
                    _ => 0,
                };
                if flag != 0 {
                    if v == 0 {
                        modifiers &= !flag
                    } else {
                        modifiers |= flag
                    }
                    continue;
                }
                if code < 256 && flags & 1 == 0 && v != 0 {
                    let state = 1
                        | if modifiers & 3 != 0 { 2 } else { 0 }
                        | if modifiers & 12 != 0 { 4 } else { 0 }
                        | if v == 2 { 8 } else { 0 };
                    if display.keyboard(code as u32, state) {
                        continue;
                    }
                }
            }
            if v != 1 && !(v == 2 && flags & 2 != 0) {
                action = 0;
            }
            match (kind, code) {
                (u16::MAX, _) => full = true,
                (2, 0 | 1) => {
                    let old = (x, y);
                    if code == 0 {
                        x = (x + v).clamp(0, 639)
                    } else {
                        y = (y + v).clamp(0, 399)
                    }
                    full |= display.move_focus(x - old.0, y - old.1, true);
                    display.pointer_motion(x as u32, y as u32);
                }
                (1, 272) if v == 1 => {
                    drop(display);
                    manager.press(&shared, x as u32, y as u32);
                    full = true;
                }
                (1, _) if action == 2 => {
                    drop(display);
                    let path = if manager.external() {
                        None
                    } else {
                        Some(std::path::Path::new("/dockwm"))
                    };
                    full = true;
                    if let Err(e) = manager.switch(path, &shared) {
                        eprintln!("WM error: {e}");
                    }
                    eprintln!(
                        "WM {}",
                        if manager.external() {
                            "dock"
                        } else {
                            "builtin"
                        }
                    );
                }
                (1, 272) => {
                    display.release();
                    full = true;
                }
                (1, _) => match action {
                    1 => {
                        display.cancel_drag();
                        full = true;
                    }
                    3 => display.resize_focus(dx, dy),
                    4 => full |= display.move_focus(dx, dy, false),
                    5 => full |= display.restore_recent(),
                    6 => display.key(code as u32),
                    _ => continue,
                },
                _ => continue,
            }
        }
    }
    Ok(())
}

// Anchor in output pixels. The sprite shape must never depend on the
// fractional scaling phase of the logical desktop under the pointer.
fn cursor(
    buf: &mut [u8],
    stride: usize,
    step: usize,
    (w, h): (usize, usize),
    (x, y): (usize, usize),
) {
    let left = (x * w).div_ceil(640);
    let top = (y * h).div_ceil(400);
    let height = (16 * h).div_ceil(400);
    for j in 0..height.min(h - top) {
        let right = j / 2;
        for i in 0..(right + 1).min(w - left) {
            let color: u32 = if i == 0 || i == right || j + 1 == height {
                0x101828
            } else {
                0xffffff
            };
            let offset = (top + j) * stride + (left + i) * step;
            buf[offset..offset + step].copy_from_slice(&color.to_le_bytes()[..step]);
        }
    }
}

#[test]
fn cursor_has_stable_outline() {
    for step in [3, 4] {
        let stride = 1024 * step + 8;
        let mut buf = vec![0; stride * 640];
        for x in 100usize..110 {
            let left = (x * 1024).div_ceil(640);
            buf.fill(0);
            cursor(&mut buf, stride, step, (1024, 640), (x, 0));
            let p = 12 * stride + left * step;
            assert_eq!(&buf[p..p + 3], &[0x28, 0x18, 0x10]);
            assert_eq!(&buf[p + step..p + step + 3], &[255; 3]);
            assert_eq!(buf[p - step], 0);
        }
        cursor(&mut buf, stride, step, (1024, 640), (639, 399));
    }
}

// Two disjoint writes for a large jump, one for adjacent cursor positions.
fn damage(
    old: usize,
    new: usize,
    vh: usize,
    h: usize,
    stride: usize,
) -> [std::ops::Range<usize>; 2] {
    let band = |y: usize| {
        let top = (y * vh).div_ceil(400);
        let end = vh.min(top + (16 * vh).div_ceil(400));
        let margin = (h - vh) / 2;
        (margin + top) * stride..(margin + end) * stride
    };
    let a = band(old.min(new));
    let b = band(old.max(new));
    if b.start <= a.end {
        [a.start..b.end, 0..0]
    } else {
        [a, b]
    }
}

#[test]
fn incremental_matches_full_render() {
    for (w, h, step) in [(800, 600, 3), (1024, 768, 3), (1280, 1024, 4)] {
        let stride = w * step + 8;
        let vh = w * 5 / 8;
        let origin = (h - vh) / 2 * stride;
        let mut scene = vec![0x77; h * stride];
        let mut expected = scene.clone();
        let mut old = (0, 0);
        cursor(&mut scene[origin..], stride, step, (w, vh), old);
        for pos in [
            (1, 0),
            (3, 3),
            (4, 2),
            (639, 399),
            (0, 399),
            (320, 200),
            (0, 0),
        ] {
            let bands = damage(old.1, pos.1, vh, h, stride);
            for band in bands {
                scene[band].fill(0x77);
            }
            cursor(&mut scene[origin..], stride, step, (w, vh), pos);
            expected.fill(0x77);
            cursor(&mut expected[origin..], stride, step, (w, vh), pos);
            assert!(scene == expected);
            old = pos;
        }
    }
}
