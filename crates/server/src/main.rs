#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod demo;
mod display;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod evdev;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod fbdev;
#[cfg(unix)]
mod local;
#[cfg(unix)]
mod manager;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod output;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod vt;
use std::sync::{Arc, Mutex};
type Shared = Arc<Mutex<display::Display>>;
struct Session {
    id: u32,
    display: Shared,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.display.lock().unwrap().disconnect(self.id);
    }
}
use std::{
    io::{self, Write},
    time::Instant,
};
use x12_wire::{Frame, MAX};
const LIMIT: u32 = 1024;
struct Image {
    id: u32,
    w: u32,
    h: u32,
    pixels: Vec<u32>,
}

fn upload_rgb(image: Option<&mut Image>, data: &[u8]) -> Result<Vec<u32>, u32> {
    if data.len() < x12_wire::RGB_PREFIX {
        return Err(2);
    }
    let (prefix, pixels) = data.split_at(x12_wire::RGB_PREFIX);
    let mut words = prefix
        .chunks_exact(4)
        .map(|v| u32::from_be_bytes(v.try_into().unwrap()));
    let [id, x, y, w, h] = std::array::from_fn(|_| words.next().unwrap());
    let im = image.filter(|im| im.id == id).ok_or(4u32)?;
    if x >= im.w || y >= im.h || w == 0 || h == 0 || w > im.w - x || h > im.h - y {
        return Err(2);
    }
    // Validate the entire body before writing.
    let row_bytes = w as usize * 3;
    if pixels.len() != row_bytes * h as usize {
        return Err(2);
    }
    for (row, src) in pixels.chunks_exact(row_bytes).enumerate() {
        let start = (y as usize + row) * im.w as usize + x as usize;
        for (dst, p) in im.pixels[start..start + w as usize]
            .iter_mut()
            .zip(src.chunks_exact(3))
        {
            *dst = u32::from_be_bytes([0, p[0], p[1], p[2]]);
        }
    }
    Ok(vec![])
}

fn execute(
    session: &Session,
    image: &mut Option<Image>,
    op: u16,
    data: &[u8],
) -> Result<Vec<u32>, u32> {
    if op == 12 {
        let im = image.as_mut().ok_or(4u32)?;
        let words = (im.w as usize).div_ceil(32);
        if data.len() != 12 + 4 * words * im.h as usize {
            return Err(2);
        }
        let word = |at| u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
        if word(0) != im.id {
            return Err(4);
        }
        let colors = [word(4), word(8)];
        if colors.iter().any(|&c| c > 0xffffff) {
            return Err(2);
        }
        for (row, line) in im.pixels.chunks_mut(im.w as usize).enumerate() {
            for (i, group) in line.chunks_mut(32).enumerate() {
                let bits = word(12 + 4 * (row * words + i));
                for (j, pixel) in group.iter_mut().enumerate() {
                    *pixel = colors[((bits >> (31 - j)) & 1) as usize];
                }
            }
        }
        return Ok(vec![]);
    }
    if data.len() % 4 != 0 || data.len() > 24 {
        return Err(2);
    }
    let args: Vec<_> = data
        .chunks_exact(4)
        .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
        .collect();
    match (op, args.as_slice()) {
        (1, []) => Ok(vec![]),
        (2, &[id, w, h]) => {
            if id == 0 || w == 0 || h == 0 {
                return Err(2);
            }
            let size = session.display.lock().unwrap().size;
            let limit = size.image_limit();
            if image.is_some()
                || w > limit
                || h > limit
                || w * h > (LIMIT * LIMIT).max(size.width * size.height)
            {
                return Err(3);
            }
            *image = Some(Image {
                id,
                w,
                h,
                pixels: vec![0; (w * h) as usize],
            });
            Ok(vec![])
        }
        (3, &[id, x, y, w, h, rgb]) => {
            let im = image.as_mut().filter(|i| i.id == id).ok_or(4u32)?;
            if rgb > 0xffffff
                || x >= im.w
                || y >= im.h
                || w == 0
                || h == 0
                || w > im.w - x
                || h > im.h - y
            {
                return Err(2);
            }
            for row in y..y + h {
                let start = (row * im.w + x) as usize;
                im.pixels[start..start + w as usize].fill(rgb);
            }
            Ok(vec![])
        }
        (4, &[id, x, y]) => {
            let im = image.as_ref().filter(|i| i.id == id).ok_or(4u32)?;
            if x >= im.w || y >= im.h {
                return Err(2);
            }
            Ok(vec![im.pixels[(y * im.w + x) as usize]])
        }
        (5, &[id]) => {
            if image.as_ref().map(|i| i.id) != Some(id) {
                return Err(4);
            }
            *image = None;
            Ok(vec![])
        }
        (1..=5, _) => Err(2),
        #[cfg(unix)]
        (7, &[id, x, y, w, h]) => {
            manager::Controller::create(&session.display, session.id, [id, x, y, w, h])
        }
        _ => session
            .display
            .lock()
            .unwrap()
            .execute(session.id, op, &args, image.as_ref()),
    }
}

fn main() -> io::Result<()> {
    let start = Instant::now();
    let display = Shared::default();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
    if args.first().is_some_and(|a| a == "--kms") {
        if !(args.len() == 6
            || (args.len() == 8 && args[6] == "--mouse")
            || (args.len() == 10 && args[6] == "--mouse" && args[8] == "--keyboard"))
            || args[4] != "--vt"
        {
            return Err(io::Error::other(
                "usage: x12-server --kms NEW_DIRECTORY CARD WIDTHxHEIGHT --vt N [--mouse DEVICE [--keyboard DEVICE]]",
            ));
        }
        let invalid = |_| io::ErrorKind::InvalidInput;
        let mode = args[3].to_string_lossy();
        let (w, h) = mode.split_once('x').ok_or(io::ErrorKind::InvalidInput)?;
        let card = output::kms::Card {
            path: args[2].clone().into(),
            width: w.parse().map_err(invalid)?,
            height: h.parse().map_err(invalid)?,
            active: None,
            previous: Vec::new(),
        };
        return demo::render(
            output::Output::Kms(card),
            Some(std::path::Path::new(&args[1])),
            Some(args[5].to_string_lossy().parse().map_err(invalid)?),
            args.get(7).map(std::path::Path::new),
            args.get(9).map(std::path::Path::new),
        );
    }
    #[cfg(not(all(feature = "kms", target_os = "linux", target_arch = "x86_64")))]
    if args.first().is_some_and(|a| a == "--kms") {
        return Err(io::Error::other(
            "KMS requires a Linux x86-64 build with --features kms",
        ));
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if args.len() == 2 && args[0] == "--fbdev" {
        return demo::standalone(std::path::Path::new(&args[1]), None, None, None);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if (args.len() == 4
        || (args.len() == 6 && args[4] == "--mouse")
        || (args.len() == 8 && args[4] == "--mouse" && args[6] == "--keyboard"))
        && args[0] == "--fbdev"
        && args[2] == "--vt"
    {
        let number = args[3]
            .to_string_lossy()
            .parse::<u16>()
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        return demo::standalone(
            std::path::Path::new(&args[1]),
            Some(number),
            args.get(5).map(std::path::Path::new),
            args.get(7).map(std::path::Path::new),
        );
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if args.len() == 2 && args[0] == "--qemu-demo" {
        return demo::run(&args[1].to_string_lossy());
    }
    #[cfg(unix)]
    if args.len() >= 2
        && args[0] == "--listen"
        && (args.len() == 2
            || args[2] == "--input-stdin"
            || (cfg!(all(target_os = "linux", target_arch = "x86_64"))
                && args[2] == "--approve-stdin"))
    {
        return local::listen(
            std::path::Path::new(&args[1]),
            display,
            start,
            args.len() >= 3,
            args.get(2).is_some_and(|arg| arg == "--approve-stdin"),
            args.iter().skip(3).map(std::path::PathBuf::from).collect(),
        );
    }
    if !args.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: x12-server [--listen NEW_DIRECTORY [--input-stdin|--approve-stdin [WM_PATH ...]] | --fbdev NEW_DIRECTORY [--vt N [--mouse DEVICE [--keyboard DEVICE]]] (Linux x86-64)]",
        ));
    }
    serve(
        io::stdin().lock(),
        io::stdout().lock(),
        Session { id: 1, display },
        start,
    )
}

fn serve(
    input: impl io::Read,
    output: impl Write,
    session: Session,
    start: Instant,
) -> io::Result<()> {
    serve_with_input(input, output, session, start, None)
}

struct InputPort {
    layout: Option<mpsc::SyncSender<()>>,
    outgoing: std::sync::mpsc::SyncSender<Frame>,
    repaint: Option<std::sync::mpsc::SyncSender<(u16, u16, i32)>>,
}

fn serve_with_input(
    mut input: impl io::Read,
    output: impl Write,
    session: Session,
    start: Instant,
    port: Option<InputPort>,
) -> io::Result<()> {
    let mut output = io::BufWriter::new(output);
    let size = session.display.lock().unwrap().size;
    let mut image = None;
    let mut last = 0;
    let mut negotiated = None;
    while let Some(mut f) = Frame::read(&mut input)? {
        if f.kind != 0 || f.time != 0 || f.seq <= last {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let result = if last == 0 {
            if (f.major, f.minor) != (0, 0) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if f.data.is_empty() {
                Ok(vec![session.id, MAX as u32, size.image_limit(), 1])
            } else if f.data.len() != 16 {
                Err(2)
            } else {
                let mut fields = f
                    .data
                    .chunks_exact(4)
                    .map(|b| u32::from_be_bytes(b.try_into().unwrap()));
                let [major, minor, required, optional] =
                    std::array::from_fn(|_| fields.next().unwrap());
                let supported = x12_wire::CAP_RGB_RECT
                    | if port.is_some() {
                        3 | x12_wire::CAP_EVENT_EXTENSIONS
                    } else {
                        1
                    };
                if (major, minor) != (0, 2) {
                    Err(5)
                } else if required & !supported != 0 {
                    Err(6)
                } else {
                    let enabled = (required | optional) & supported;
                    negotiated = Some(enabled);
                    let event_limit = if enabled & x12_wire::CAP_EVENT_EXTENSIONS != 0 {
                        x12_wire::EVENT_LIMIT as u32
                    } else {
                        12
                    };
                    Ok(vec![
                        session.id,
                        0,
                        2,
                        MAX as u32,
                        size.image_limit(),
                        1,
                        event_limit,
                        enabled,
                    ])
                }
            }
        } else if f.major != 0 {
            Err(1)
        } else {
            match (negotiated, f.minor) {
                (Some(_), 7) if f.data.len() == 20 => {
                    let mut words = f
                        .data
                        .chunks_exact(4)
                        .map(|v| u32::from_be_bytes(v.try_into().unwrap()));
                    let [id, x, y, w, h] = std::array::from_fn(|_| words.next().unwrap());
                    if size.fits(x, y, w, h) {
                        execute(&session, &mut image, 7, &f.data)
                    } else {
                        // The private legacy placement channel only supports contained rectangles.
                        session
                            .display
                            .lock()
                            .unwrap()
                            .insert_window(session.id, id, x as i32, y as i32, w, h)
                            .map(|_| vec![])
                    }
                }
                (Some(bits), x12_wire::RGB_RECT) if bits & x12_wire::CAP_RGB_RECT != 0 => {
                    upload_rgb(image.as_mut(), &f.data)
                }
                (_, x12_wire::RGB_RECT) => Err(1),
                (Some(bits), 12) if bits & 1 == 0 => Err(1),
                (Some(bits), 11) if bits & 2 == 0 => Err(1),
                (Some(_), 11) => {
                    if f.data.len() != 8 || u32::from_be_bytes(f.data[4..].try_into().unwrap()) > 31
                    {
                        Err(2)
                    } else {
                        f.data.extend_from_slice(&0u32.to_be_bytes());
                        execute(&session, &mut image, 11, &f.data)
                    }
                }
                _ => execute(&session, &mut image, f.minor, &f.data),
            }
        };
        let rejected = last == 0 && result.is_err();
        let changed = result.is_ok() && f.major == 0 && matches!(f.minor, 8 | 9 | 11);
        if changed {
            if let Some(tx) = port.as_ref().and_then(|p| p.repaint.as_ref()) {
                let _ = tx.send((u16::MAX, 0, 0));
            }
        }
        last = f.seq;
        let words = match result {
            Ok(v) => {
                f.kind = 1;
                v
            }
            Err(code) => {
                f.kind = 2;
                vec![code]
            }
        };
        f.data = words.into_iter().flat_map(u32::to_be_bytes).collect();
        f.time = start.elapsed().as_nanos() as u64;
        if let Some(port) = &port {
            port.outgoing
                .send(f)
                .map_err(|_| io::ErrorKind::BrokenPipe)?;
            if changed {
                if let Some(tx) = &port.layout {
                    let _ = tx.try_send(());
                }
            }
        } else {
            f.write(&mut output)?;
            output.flush()?;
        }
        if rejected {
            break;
        }
    }
    Ok(())
}

use std::sync::mpsc;
// Exactly one writer serializes replies and events for each stream.
fn write_frames(
    mut output: impl Write,
    frames: mpsc::Receiver<Frame>,
    start: Instant,
    ready: Option<mpsc::Sender<()>>,
) -> io::Result<()> {
    let mut last = 0;
    for mut f in frames {
        if f.kind == 3 {
            f.seq = last;
        } else {
            last = f.seq;
        }
        f.time = start.elapsed().as_nanos() as u64;
        f.write(&mut output)?;
        output.flush()?;
        if (f.kind, f.major, f.minor) == (1, 0, 1) {
            if let Some(tx) = &ready {
                let _ = tx.send(());
            }
        }
    }
    Ok(())
}
