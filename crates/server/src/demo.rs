use super::{serve_with_input, InputPort, Session, Shared};
use std::{
    fs::{self, File},
    io::{self, Read},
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
    let Ok(mode) = dims.try_into() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    render(
        super::output::Output::Fb(File::options().write(true).open("/dev/fb0")?, mode),
        None,
        None,
        None,
        None,
    )
}

pub fn standalone(
    dir: &std::path::Path,
    vt: Option<u16>,
    mouse: Option<&std::path::Path>,
    keyboard: Option<&std::path::Path>,
) -> io::Result<()> {
    let fb = File::options().write(true).open("/dev/fb0")?;
    let mode = super::fbdev::query(&fb)?;
    render(
        super::output::Output::Fb(fb, mode),
        Some(dir),
        vt,
        mouse,
        keyboard,
    )
}

pub fn render(
    output: super::output::Output,
    dir: Option<&std::path::Path>,
    vt: Option<u16>,
    mouse_path: Option<&std::path::Path>,
    keyboard_path: Option<&std::path::Path>,
) -> io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(128);
    let mut console = vt
        .map(|n| super::vt::Console::enter(n, tx.clone()))
        .transpose()?;
    // Drop the scanout before restoring the text console on all exit paths.
    let mut fb = output;
    let [w, h, bpp, stride] = fb.activate()?;
    if !(640..=4096).contains(&w)
        || !(400..=2160).contains(&h)
        || !matches!(bpp, 24 | 32)
        || stride < w * (bpp / 8)
        || stride > 32768
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let shared = Shared::default();
    #[cfg(feature = "kms")]
    let (prime_tx, prime_rx) = mpsc::sync_channel::<super::prime::Request>(1);
    let bundled = dir.is_none();
    #[cfg(feature = "egl")]
    let mut compositor = if bundled {
        None
    } else {
        super::display::compositor::Renderer::configured()
    };
    let (lw, lh) = if bundled { (640, 400) } else { (w, h) };
    shared.lock().unwrap().size = super::display::Size {
        width: lw as u32,
        height: lh as u32,
    };
    shared.lock().unwrap().decorated = bundled;
    let mut decor = if bundled {
        super::display::decor::Renderer::start("/decor").ok()
    } else {
        None
    };
    let keys = match decor.as_mut().and_then(|r| r.configure(&shared).ok()) {
        Some(keys) => keys,
        None => {
            decor = None;
            if bundled {
                eprintln!("Decorator configuration unavailable");
            }
            [[0; 4]; 256]
        }
    };
    let mut pointer = mouse_path
        .map(|p| super::evdev::Binding::new(p, false))
        .transpose()?;
    let mut keys_device = keyboard_path
        .map(|p| super::evdev::Binding::new(p, true))
        .transpose()?;
    let mut mouse = pointer.as_ref().map(|d| d.acquire()).transpose()?;
    let mut keyboard = keys_device.as_ref().map(|d| d.acquire()).transpose()?;
    let start = Instant::now();

    let editor = bundled && std::env::var_os("x12editor").is_some();
    if let Some(path) = dir {
        shared
            .lock()
            .unwrap()
            .configure_output(super::display::Size {
                width: w as u32,
                height: h as u32,
            })?;
        #[cfg(feature = "kms")]
        if let super::output::Output::Kms(card) = &mut fb {
            shared.lock().unwrap().kms_feedback = true;
            if mouse_path.is_none()
                && keyboard_path.is_none()
                && std::env::var("X12_PRIME").as_deref() == Ok("virtio")
            {
                let capable = card.release_capable();
                let mut d = shared.lock().unwrap();
                d.prime_syncobj = capable;
                d.prime = Some(prime_tx);
            }
        }
        #[cfg(feature = "egl")]
        if compositor.as_ref().is_some_and(|c| c.imports_enabled())
            && std::env::var("X12_PRIME").as_deref() != Ok("virtio")
        {
            shared.lock().unwrap().egl_import = true;
        }
        shared.lock().unwrap().track_damage();
        if std::env::var("X12_SCALE_STDIN").as_deref() == Ok("1") {
            use std::io::{BufRead, IsTerminal};
            if std::io::stdin().is_terminal() {
                return Err(std::io::Error::other(
                    "X12_SCALE_STDIN requires redirected input",
                ));
            }
            let state = shared.clone();
            let repaint = tx.clone();
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    let Some(ratio) = line.strip_prefix("scale ") else {
                        continue;
                    };
                    if state.lock().unwrap().change_scale(ratio.trim()).is_none() {
                        eprintln!("Invalid scale");
                    } else if repaint.send((u16::MAX, 0, 0)).is_err() {
                        break;
                    }
                }
            });
        }
        super::local::graphical(path, shared.clone(), start, tx.clone(), Default::default())?;
    } else if !editor {
        let (signals, waits): (std::collections::VecDeque<_>, Vec<_>) =
            (0..2).map(|_| mpsc::channel()).unzip();
        super::local::graphical(
            std::path::Path::new("/x12"),
            shared.clone(),
            start,
            tx.clone(),
            signals,
        )?;
        for (id, wait) in [2, 3].into_iter().zip(waits) {
            let mut app = Command::new("/client")
                .arg(id.to_string())
                .arg("/x12/display.sock")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()?;
            thread::spawn(move || eprintln!("Client {id} exit: {:?}", app.wait()));
            wait.recv_timeout(std::time::Duration::from_secs(10))
                .map_err(|_| io::ErrorKind::TimedOut)?;
            eprintln!("Panel {id} synced over Unix socket");
        }
    } else {
        let id = 4;
        let session = Session {
            id,
            display: shared.clone(),
        };
        let mut app = Command::new("/edit")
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
    if bundled {
        shared.lock().unwrap().track_damage();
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
    }
    let (mut x, mut y) = ((lw / 2) as i32, (lh / 2) as i32);

    let mut bytes = vec![0; stride * h];
    let scale = (w / 8).min(h / 5);
    let (vw, vh) = if bundled {
        (scale * 8, scale * 5)
    } else {
        (w, h)
    };
    let mut scene = vec![0; stride * h];
    let manager = shared.lock().unwrap().controller.clone();
    let mut modifiers = 0u32;
    let mut full = true;
    let mut repaint = false;
    let mut previous = (x as usize, y as usize);
    let mut samples = [0; 2];
    let origin = (h - vh) / 2 * stride + (w - vw) / 2 * (bpp / 8);
    let columns: Vec<_> = (0..vw).map(|col| col * lw / vw).collect();
    eprintln!("X12 ready");
    #[cfg(feature = "kms")]
    let mut direct: Option<super::prime::Scanout> = None;
    #[cfg(feature = "kms")]
    let mut request: Option<super::prime::Request> = None;
    loop {
        let pos = (x as usize, y as usize);
        #[cfg(feature = "kms")]
        if direct.is_some() && repaint {
            full = true;
        }
        #[cfg(feature = "kms")]
        if request.as_ref().is_some_and(|r| r.buffer.is_none()) {
            full = true;
        }
        #[cfg(feature = "egl")]
        if repaint {
            super::display::compositor::serve_reads(&shared, &mut compositor);
        }
        #[cfg(feature = "egl")]
        if repaint && console.as_ref().is_some_and(|c| !c.active) {
            if let Some(job) = shared.lock().unwrap().egl_pending.take() {
                job.reject(3);
            }
        }
        if console.as_ref().is_none_or(|c| c.active) && (full || repaint || pos != previous) {
            let start = Instant::now();
            let mut bands = Vec::new();
            let mut flips = Vec::new();
            let mut composed = false;
            if bundled && (full || repaint) {
                if let Some(renderer) = decor.as_mut() {
                    if let Err(err) = renderer.refresh(&shared) {
                        eprintln!("Decorator offline: {err}");
                        decor = None;
                    }
                }
                if !full {
                    let mut display = shared.lock().unwrap();
                    if let Some(patches) = display.patches(false) {
                        flips = std::mem::take(&mut display.waiting);
                        drop(display);
                        for patch in patches {
                            update_scaled_patch(
                                &mut scene,
                                (origin, stride, bpp / 8),
                                &columns,
                                (lh, vh),
                                patch,
                                &mut bands,
                            );
                        }
                    } else {
                        full = true;
                    }
                }
            }
            if !bundled && (full || repaint) {
                let mut display = shared.lock().unwrap();
                #[cfg(feature = "egl")]
                let gpu = compositor.as_ref().and_then(|_| display.egl_scene(full));
                #[cfg(feature = "egl")]
                let use_gpu = gpu.is_some();
                #[cfg(not(feature = "egl"))]
                let use_gpu = false;
                #[cfg(feature = "egl")]
                let pending = display.egl_pending.take().and_then(|job| {
                    if use_gpu {
                        Some(job)
                    } else {
                        job.reject(4);
                        None
                    }
                });
                #[cfg(feature = "egl")]
                if !use_gpu {
                    if let Some(renderer) = &mut compositor {
                        renderer.clear_cache()?;
                    }
                }
                // Reset damage and capture completions with the same scene.
                let patches = if use_gpu { None } else { display.patches(full) };
                if use_gpu || patches.is_some() {
                    flips = std::mem::take(&mut display.waiting);
                }
                drop(display);
                #[cfg(feature = "egl")]
                let patches = gpu
                    .map(|s| s.draw_patches(&mut compositor, pending, &shared))
                    .transpose()?
                    .or(patches);
                if let Some(patches) = patches {
                    composed = true;
                    apply_patches(&mut scene, stride, bpp / 8, patches, &mut bands);
                } else {
                    full = true;
                }
            }
            if full && !composed {
                let mut display = shared.lock().unwrap();
                flips = std::mem::take(&mut display.waiting);
                if bundled {
                    display.take_damage(true);
                }
                if bundled || !render_packed(&display, &mut scene, stride, bpp / 8) {
                    let pixels = if bundled {
                        display.desktop()
                    } else {
                        display.compose(None, 0, 0, w as u32, h as u32, true)
                    };
                    drop(display);
                    for row in 0..vh {
                        let src = (row * lh / vh) * lw;
                        for (col, &sx) in columns.iter().enumerate() {
                            let p = pixels[src + sx].to_le_bytes();
                            let at = origin + row * stride + col * (bpp / 8);
                            scene[at..at + bpp / 8].copy_from_slice(&p[..bpp / 8]);
                        }
                    }
                }
            }
            // Restore only scanlines touched by the old or new sprite.
            if full {
                bands.push(0..scene.len());
            } else if pos != previous {
                bands.extend(damage(previous.1, pos.1, vh, h, stride, lh));
            }
            super::output::normalize(&mut bands);
            for band in &bands {
                bytes[band.clone()].copy_from_slice(&scene[band.clone()]);
            }
            if bundled || mouse.is_some() {
                cursor(
                    &mut bytes[origin..],
                    stride,
                    bpp / 8,
                    (vw, vh),
                    pos,
                    (lw, lh),
                );
            }
            let written = if bands.is_empty() && flips.is_empty() {
                0
            } else {
                fb.present(&bytes, bands)?
            };
            // KMS present returns only after the page-flip callback. New
            // requests arriving during the wait belong to the next snapshot.
            if !flips.is_empty() {
                let display = shared.lock().unwrap();
                for pending in flips {
                    pending.finish(&display, true);
                }
            }
            let count = &mut samples[full as usize];
            if *count < 8 {
                let us = start.elapsed().as_micros();
                eprintln!("render full={full} bytes={written} us={us}");
                *count += 1;
            }
            previous = pos;
            #[cfg(feature = "kms")]
            {
                if let Some(old) = direct.take() {
                    old.release(&shared, 2);
                }
            }
            full = false;
            repaint = false;
        }
        #[cfg(feature = "kms")]
        if let Some(job) = request.take() {
            let vt_active = console.as_ref().is_none_or(|c| c.active);
            super::prime::dispatch(
                job,
                &shared,
                &mut direct,
                vt_active,
                |file, pitch, release| match &mut fb {
                    super::output::Output::Kms(card) => card.prime(file, pitch, release),
                    _ => Ok(Err(1)),
                },
            )?;
        }
        let mut events = Vec::new();
        if mouse.is_some() || keyboard.is_some() {
            if let Some(lost_keys) =
                super::evdev::read(mouse.as_mut(), keyboard.as_mut(), &mut events)?
            {
                if lost_keys {
                    shared.lock().unwrap().wm.reset_keys();
                    keyboard = None;
                    keys_device = None;
                    modifiers = 0;
                    events.retain(|&(kind, code, _)| kind != 1 || code == 272);
                    eprintln!("Disconnected keyboard");
                } else {
                    mouse = None;
                    pointer = None;
                    shared.lock().unwrap().cancel_drag();
                    events.retain(|&(kind, code, _)| kind == 1 && code != 272);
                    eprintln!("Disconnected mouse");
                }
                full = true;
            }
            if events.is_empty() {
                if let Ok(event) = rx.recv_timeout(std::time::Duration::from_millis(8)) {
                    events.push(event);
                }
            }
        } else if let Ok(event) = rx.recv() {
            events.push(event);
        } else {
            break;
        }
        // Consume the entire device batch before acknowledging a VT release.
        for (kind, code, v) in events.into_iter().chain(rx.try_iter().take(127)) {
            #[cfg(feature = "kms")]
            if (kind, code) == (u16::MAX, x12_wire::PRIME_FLIP) {
                if let Ok(job) = prime_rx.try_recv() {
                    if request.is_some() {
                        let _ = job.done.send(Err(3));
                    } else {
                        request = Some(job);
                    }
                }
                continue;
            }
            if kind == super::vt::SIGNAL {
                if let Some(c) = console.as_mut() {
                    if code == super::vt::REBIND {
                        if c.active {
                            super::evdev::retry(mouse_path, false, &mut pointer, &mut mouse);
                            super::evdev::retry(
                                keyboard_path,
                                true,
                                &mut keys_device,
                                &mut keyboard,
                            );
                            full = true;
                        }
                        continue;
                    }
                    drop(keyboard.take());
                    shared.lock().unwrap().wm.reset_keys();
                    modifiers = 0;
                    if mouse.take().is_some() {
                        shared.lock().unwrap().cancel_drag();
                    }
                    if c.active {
                        fb.pause()?;
                        #[cfg(feature = "kms")]
                        if let Some(old) = direct.take() {
                            old.release(&shared, 3);
                        }
                    }
                    if !c.handle(code)? {
                        return Ok(());
                    }
                    if c.active && fb.resume()? != [w, h, bpp, stride] {
                        return Err(io::Error::other(
                            "Framebuffer mode changed during VT switch",
                        ));
                    }
                    #[cfg(feature = "kms")]
                    if c.active && shared.lock().unwrap().prime.is_some() {
                        if let super::output::Output::Kms(card) = &mut fb {
                            let capable = card.release_capable();
                            shared.lock().unwrap().prime_syncobj = capable;
                        }
                    }
                    if c.active {
                        keyboard = keys_device.as_ref().map(|d| d.acquire()).transpose()?;
                        mouse = pointer.as_ref().map(|d| d.acquire()).transpose()?;
                    }
                    full = true;
                }
                continue;
            }
            let mut display = shared.lock().unwrap();
            let [mut action, dx, dy, flags] = keys.get(code as usize).copied().unwrap_or_default();
            if kind == 1 {
                let flag = match code {
                    42 => 1,
                    54 => 2,
                    29 => 4,
                    97 => 8,
                    56 if keyboard.is_some() => 16,
                    100 if keyboard.is_some() => 32,
                    _ => 0,
                };
                if flag != 0 {
                    if v == 0 {
                        modifiers &= !flag
                    } else {
                        modifiers |= flag
                    }
                    let state = u32::from(v != 0)
                        | if modifiers & 3 != 0 { 2 } else { 0 }
                        | if modifiers & 12 != 0 { 4 } else { 0 }
                        | if v == 2 { 8 } else { 0 };
                    display.keyboard(code as u32, state, modifiers & 48 != 0);
                    continue;
                }
                if code < 256 && v == 0 {
                    let state = if modifiers & 3 != 0 { 2 } else { 0 }
                        | if modifiers & 12 != 0 { 4 } else { 0 };
                    display.keyboard(code as u32, state, modifiers & 48 != 0);
                    continue;
                }
                if keyboard.is_some() && modifiers & 12 != 0 && modifiers & 48 != 0 {
                    if v == 1 && code == 1 {
                        return Ok(());
                    }
                    if (59..=68).contains(&code) {
                        if v == 1 {
                            if let Some(c) = console.as_ref() {
                                c.switch(code - 58)?;
                            }
                        }
                        continue;
                    }
                }
                if code < 256 && flags & 1 == 0 && v != 0 {
                    let state = 1
                        | if modifiers & 3 != 0 { 2 } else { 0 }
                        | if modifiers & 12 != 0 { 4 } else { 0 }
                        | if v == 2 { 8 } else { 0 };
                    if display.keyboard(code as u32, state, modifiers & 48 != 0) {
                        continue;
                    }
                }
            }
            if v != 1 && !(v == 2 && flags & 2 != 0) {
                action = 0;
            }
            match (kind, code) {
                (u16::MAX, _) => repaint = true,
                (2, 6 | 8) => {
                    let (px, py) = display.logical_point(x as u32, y as u32);
                    let (dx, dy) = if code == 6 { (v, 0) } else { (0, v) };
                    display.wheel(px, py, dx, dy);
                }
                (2, 0 | 1) => {
                    let old = (x, y);
                    if code == 0 {
                        x = x.saturating_add(v).clamp(0, lw as i32 - 1)
                    } else {
                        y = y.saturating_add(v).clamp(0, lh as i32 - 1)
                    }
                    let (ox, oy) = display.logical_point(old.0 as u32, old.1 as u32);
                    let (lx, ly) = display.logical_point(x as u32, y as u32);
                    if display.move_focus(lx as i32 - ox as i32, ly as i32 - oy as i32, true) {
                        repaint = true;
                    }
                    display.pointer_motion(lx, ly);
                }
                (1, 272) if v == 1 => {
                    let (x, y) = display.logical_point(x as u32, y as u32);
                    drop(display);
                    manager.press(&shared, x, y);
                    full |= !bundled;
                    repaint = true;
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
                    repaint = true;
                }
                (1, _) => match action {
                    1 => {
                        display.cancel_drag();
                        repaint = true;
                    }
                    3 => display.resize_focus(dx, dy),
                    4 => {
                        if display.move_focus(dx, dy, false) {
                            repaint = true;
                        }
                    }
                    5 => repaint |= display.restore_recent(),
                    6 => display.key(code as u32),
                    _ => continue,
                },
                _ => continue,
            }
        }
    }
    Ok(())
}

// Standalone XRGB8888 on little-endian x86-64. Keep the conversion
// path for padded rows, unaligned storage and 24-bit framebuffers.
fn render_packed(
    display: &crate::display::Display,
    scene: &mut [u8],
    stride: usize,
    step: usize,
) -> bool {
    let size = display.native();
    if step != 4
        || stride != size.width as usize * 4
        || scene.len() != stride * size.height as usize
    {
        return false;
    }
    // SAFETY: every u32 bit pattern is valid. align_to_mut splits off
    // unaligned bytes and the scene is exclusively borrowed for the draw.
    let ([], pixels, []) = (unsafe { scene.align_to_mut::<u32>() }) else {
        return false;
    };
    display.compose_full_into(pixels);
    true
}

#[cfg(test)]
#[path = "render_bench.rs"]
mod render_bench;

fn apply_patches(
    scene: &mut [u8],
    stride: usize,
    step: usize,
    patches: Vec<(u32, u32, u32, Vec<u32>)>,
    bands: &mut super::output::Bands,
) {
    for (x, y, width, pixels) in patches {
        for (dy, row) in pixels.chunks_exact(width as usize).enumerate() {
            let offset = (y as usize + dy) * stride + x as usize * step;
            if let Some(range) = update_row(scene, offset, step, row) {
                bands.push(range);
            }
        }
    }
}

// Use the same nearest-neighbour samples as the full demo frame. Bands
// include the letterbox offset and refer to the entire framebuffer.
fn update_scaled_patch(
    scene: &mut [u8],
    (origin, stride, step): (usize, usize, usize),
    columns: &[usize],
    (logical_height, height): (usize, usize),
    (x, y, w, pixels): (u32, u32, u32, Vec<u32>),
    bands: &mut super::output::Bands,
) {
    let (x, y, w) = (x as usize, y as usize, w as usize);
    let left = columns.partition_point(|&sx| sx < x);
    let right = columns.partition_point(|&sx| sx < x + w);
    let edge = |sy: usize| (sy * height).div_ceil(logical_height);
    let mut row = Vec::with_capacity(right - left);
    for dy in edge(y)..edge(y + pixels.len() / w) {
        let src = (dy * logical_height / height - y) * w;
        row.clear();
        row.extend(
            columns[left..right]
                .iter()
                .map(|&sx| pixels[src + (sx - x)]),
        );
        if let Some(range) = update_row(scene, origin + dy * stride + left * step, step, &row) {
            bands.push(range);
        }
    }
}

// A damage rectangle may cover unchanged pixels on either side of a
// small edit. Keep at most one write per row, aligned to whole pixels.
fn update_row(
    scene: &mut [u8],
    offset: usize,
    step: usize,
    row: &[u32],
) -> Option<std::ops::Range<usize>> {
    let end = offset + row.len() * step;
    let mut first = end;
    let mut last = offset;
    for (i, (pixel, rgb)) in scene[offset..end]
        .chunks_exact_mut(step)
        .zip(row)
        .enumerate()
    {
        let value = rgb.to_le_bytes();
        if pixel != &value[..step] {
            pixel.copy_from_slice(&value[..step]);
            let at = offset + i * step;
            first = first.min(at);
            last = at + step;
        }
    }
    (first < last).then_some(first..last)
}

#[test]
fn packed_refresh_replaces_old_pixels_and_tracks_scale() {
    use crate::{
        display::{Display, Size},
        Image,
    };
    let mut d = Display::default();
    d.size = Size {
        width: 96,
        height: 64,
    };
    d.output = Some((d.size, 1, 1));
    let mut storage = vec![0u8; 96 * 64 * 4 + 4];
    let offset = storage.as_ptr().align_offset(4);
    assert!(!render_packed(
        &d,
        &mut storage[offset + 1..offset + 1 + 96 * 64 * 4],
        96 * 4,
        4
    ));
    let scene = &mut storage[offset..offset + 96 * 64 * 4];
    assert!(!render_packed(&d, scene, 96 * 4 + 4, 4));
    assert!(!render_packed(&d, scene, 96 * 3, 3));
    let mut check = |d: &Display| {
        scene.fill(0xa5);
        assert!(render_packed(d, scene, 96 * 4, 4));
        let expected = d.compose(None, 0, 0, 96, 64, true);
        for (pixel, value) in scene.chunks_exact(4).zip(expected) {
            assert_eq!(pixel, value.to_le_bytes());
        }
    };
    check(&d);
    let mut bg = Image {
        id: 1,
        w: 96,
        h: 64,
        pixels: (0..96 * 64).map(|i| i * 701).collect(),
    };
    d.insert_window(1, 1, 0, 0, 96, 64).unwrap();
    d.execute(1, 8, &[1, 1], Some(&bg)).unwrap();
    check(&d);
    let top = Image {
        id: 1,
        w: 40,
        h: 30,
        pixels: vec![0x80446688; 40 * 30],
    };
    d.insert_window(2, 1, -4, 10, 40, 30).unwrap();
    d.execute(2, 8, &[1, 1], Some(&top)).unwrap();
    check(&d);
    bg.pixels[96 * 64 - 1] |= 0x80000000;
    d.execute(1, 8, &[1, 1], Some(&bg)).unwrap();
    check(&d);
    d.change_scale("3/2").unwrap();
    check(&d);
    d.disconnect(1);
    check(&d);
}

#[test]
fn scaled_patches_match_letterboxed_frame() {
    for (width, height) in [(8, 5), (16, 10), (40, 25), (48, 30)] {
        let columns: Vec<_> = (0..width).map(|col| col * 16 / width).collect();
        for step in [3, 4] {
            let stride = width * step + 11;
            let origin = stride + step;
            let mut scene = vec![0x55; stride * (height + 2)];
            let mut output = scene.clone();
            let mut expected = scene.clone();
            for (x, y, w, h) in [(0, 0, 1, 1), (3, 1, 8, 7), (15, 9, 1, 1), (7, 4, 9, 6)] {
                let pixels: Vec<u32> = (0..w * h).map(|i| 0x123400 + i).collect();
                let mut bands = Vec::new();
                update_scaled_patch(
                    &mut scene,
                    (origin, stride, step),
                    &columns,
                    (10, height),
                    (x, y, w, pixels.clone()),
                    &mut bands,
                );
                for band in bands {
                    output[band.clone()].copy_from_slice(&scene[band]);
                }
                for dy in 0..height {
                    for dx in 0..width {
                        let (sx, sy) = ((dx * 16 / width) as u32, (dy * 10 / height) as u32);
                        if (x..x + w).contains(&sx) && (y..y + h).contains(&sy) {
                            let at = origin + dy * stride + dx * step;
                            let p = pixels[((sy - y) * w + sx - x) as usize];
                            expected[at..at + step].copy_from_slice(&p.to_le_bytes()[..step]);
                        }
                    }
                }
                assert_eq!(output, expected);
                assert_eq!(scene, expected);
            }
        }
    }
}

#[test]
fn sparse_row_damage_is_pixel_aligned() {
    for step in [3, 4] {
        let mut scene = vec![0u8; 1920 * step + 16];
        let mut row = vec![0u32; 1920];
        row[800] = 0x123456;
        let start = 8 + 800 * step;
        assert_eq!(
            update_row(&mut scene, 8, step, &row),
            Some(start..start + step)
        );
        assert_eq!(&scene[start..start + step], &[0x56, 0x34, 0x12, 0][..step]);
        assert_eq!(update_row(&mut scene, 8, step, &row), None);
        row[0] = 1;
        row[1919] = 2;
        assert_eq!(
            update_row(&mut scene, 8, step, &row),
            Some(8..8 + 1920 * step)
        );
        assert_eq!(&scene[..8], &[0; 8]);
        assert_eq!(&scene[8 + 1920 * step..], &[0; 8]);
    }
}

// Anchor in output pixels. The sprite shape must never depend on the
// fractional scaling phase of the logical desktop under the pointer.
fn cursor(
    buf: &mut [u8],
    stride: usize,
    step: usize,
    (w, h): (usize, usize),
    (x, y): (usize, usize),
    (lw, lh): (usize, usize),
) {
    let left = (x * w).div_ceil(lw);
    let top = (y * h).div_ceil(lh);
    let height = (16 * h).div_ceil(lh);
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
            cursor(&mut buf, stride, step, (1024, 640), (x, 0), (640, 400));
            let p = 12 * stride + left * step;
            assert_eq!(&buf[p..p + 3], &[0x28, 0x18, 0x10]);
            assert_eq!(&buf[p + step..p + step + 3], &[255; 3]);
            assert_eq!(buf[p - step], 0);
        }
        cursor(&mut buf, stride, step, (1024, 640), (639, 399), (640, 400));
    }
}

// Two disjoint writes for a large jump, one for adjacent cursor positions.
fn damage(
    old: usize,
    new: usize,
    vh: usize,
    h: usize,
    stride: usize,
    lh: usize,
) -> [std::ops::Range<usize>; 2] {
    let band = |y: usize| {
        let top = (y * vh).div_ceil(lh);
        let end = vh.min(top + (16 * vh).div_ceil(lh));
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
        cursor(&mut scene[origin..], stride, step, (w, vh), old, (640, 400));
        let mut pages = [scene.clone(), vec![0; scene.len()]];
        let mut back = 1;
        let mut previous = vec![0..scene.len()];
        for pos in [
            (1, 0),
            (3, 3),
            (4, 2),
            (639, 399),
            (0, 399),
            (320, 200),
            (0, 0),
        ] {
            let mut bands = damage(old.1, pos.1, vh, h, stride, 400).to_vec();
            super::output::normalize(&mut bands);
            for band in &bands {
                scene[band.clone()].fill(0x77);
            }
            cursor(&mut scene[origin..], stride, step, (w, vh), pos, (640, 400));
            expected.fill(0x77);
            cursor(
                &mut expected[origin..],
                stride,
                step,
                (w, vh),
                pos,
                (640, 400),
            );
            assert!(scene == expected);
            for band in super::output::repair(&bands, &previous) {
                pages[back][band.clone()].copy_from_slice(&scene[band]);
            }
            assert!(pages[back] == expected);
            previous = bands;
            back = 1 - back;
            old = pos;
        }
    }
}
