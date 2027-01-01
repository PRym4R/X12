#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod demo;
mod display;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod dma;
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
#[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
mod prime;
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
use x12_wire::presentation::{Event, Outcome, Submission, Timeline};
use x12_wire::{Frame, MAX};
const LIMIT: u32 = 1024;
struct Image {
    id: u32,
    w: u32,
    h: u32,
    pixels: Vec<u32>,
}

// Store inverse opacity in the high byte so existing 0x00RRGGBB images
// and drawing operations remain opaque without a second alpha plane.
fn upload32(
    image: Option<&mut Image>,
    data: &[u8],
    file: Option<std::fs::File>,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))] slot: Option<
        &mut Option<x12_wire::shm::Consumer>,
    >,
) -> Result<Vec<u32>, u32> {
    let (prefix, body) = data.split_at_checked(24).ok_or(2u32)?;
    let mut words = prefix
        .chunks_exact(4)
        .map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    let [id, x, y, w, h, format] = std::array::from_fn(|_| words.next().unwrap());
    let im = image.filter(|im| im.id == id).ok_or(4u32)?;
    if !matches!(format, x12_wire::XRGB8888 | x12_wire::ARGB8888)
        || x >= im.w
        || y >= im.h
        || w == 0
        || h == 0
        || w > im.w - x
        || h > im.h - y
    {
        return Err(2);
    }
    let len = w as usize * h as usize * 4;
    fn write(im: &mut Image, [x, y, w, h, format]: [u32; 5], mut src: impl Iterator<Item = u32>) {
        for row in y..y + h {
            let start = (row * im.w + x) as usize;
            for dst in &mut im.pixels[start..start + w as usize] {
                let p = src.next().unwrap();
                *dst = if format == x12_wire::XRGB8888 {
                    p & 0xffffff
                } else {
                    p ^ 0xff000000
                };
            }
        }
    }
    let rect = [x, y, w, h, format];
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(slot) = slot {
        if !body.is_empty() {
            return Err(2);
        }
        if let Some(fd) = file {
            *slot = Some(x12_wire::shm::Consumer::bind(&fd, len)?);
        }
        write(im, rect, slot.as_ref().ok_or(4u32)?.words(len)?);
        return Ok(vec![]);
    }
    if body.len() != len {
        return Err(2);
    }
    write(
        im,
        rect,
        body.chunks_exact(4)
            .map(|p| u32::from_le_bytes(p.try_into().unwrap())),
    );
    Ok(vec![])
}

fn upload_rgb(
    image: Option<&mut Image>,
    data: &[u8],
    file: Option<std::fs::File>,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))] slot: Option<
        &mut Option<x12_wire::shm::Consumer>,
    >,
) -> Result<Vec<u32>, u32> {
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
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    if let Some(slot) = slot {
        if !pixels.is_empty() {
            return Err(2);
        }
        let len = row_bytes * h as usize;
        if let Some(fd) = file {
            *slot = Some(x12_wire::shm::Consumer::bind(&fd, len)?);
        }
        let mut colors = slot.as_ref().ok_or(4u32)?.pixels(len)?;
        for row in y..y + h {
            let start = row as usize * im.w as usize + x as usize;
            for dst in &mut im.pixels[start..start + w as usize] {
                *dst = colors.next().unwrap();
            }
        }
        return Ok(vec![]);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let mapping;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let pixels = if let Some(file) = file {
        if !pixels.is_empty() {
            return Err(2);
        }
        mapping = x12_wire::shm::Mapping::new(&file, row_bytes * h as usize)?;
        mapping.bytes()
    } else {
        pixels
    };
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
    let max = if op == x12_wire::PRESENT_DAMAGE {
        24 + 16 * x12_wire::MAX_RECTS
    } else {
        24
    };
    if data.len() % 4 != 0
        || data.len() > max
        || (op == x12_wire::PRESENT_DAMAGE && data.len() < 40)
    {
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
            let size = session.display.lock().unwrap().native();
            let limit = size.image_limit();
            let area = u64::from(w) * u64::from(h);
            if image.is_some() || w > limit || h > limit || area > size.image_pixels() {
                return Err(3);
            }
            let len = usize::try_from(area).map_err(|_| 3u32)?;
            let mut pixels = Vec::new();
            pixels.try_reserve_exact(len).map_err(|_| 3u32)?;
            pixels.resize(len, 0);
            *image = Some(Image { id, w, h, pixels });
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
            Ok(vec![im.pixels[(y * im.w + x) as usize] & 0xffffff])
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

#[cfg(feature = "egl")]
fn egl_check(args: &[std::ffi::OsString]) -> io::Result<()> {
    use std::ffi::{c_char, CString};
    extern "C" {
        fn x12_egl_check(node: *const c_char) -> i32;
    }
    let usage =
        || io::Error::other("usage: x12-server --egl-check --software | /dev/dri/renderD128");
    let [arg] = args else { return Err(usage()) };
    let node = if arg == "--software" {
        None
    } else {
        let path = arg.to_str().ok_or_else(usage)?;
        let index = path.strip_prefix("/dev/dri/renderD").ok_or_else(usage)?;
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
            return Err(usage());
        }
        Some(CString::new(path)?)
    };
    // Single-shot process before any worker threads. The C call borrows
    // the NUL-terminated path only for this check. NULL selects software.
    let ptr = node.as_ref().map_or(std::ptr::null(), |s| s.as_ptr());
    if unsafe { x12_egl_check(ptr) } != 0 {
        return Err(io::Error::other("EGL check failed"));
    }
    Ok(())
}

#[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
fn kms_options(
    args: &[std::ffi::OsString],
) -> io::Result<(u32, Option<output::kms::Pair>, &[std::ffi::OsString])> {
    use output::kms::Pair;
    let parse = |value: &std::ffi::OsStr| {
        value
            .to_str()
            .and_then(|s| s.parse::<std::num::NonZeroU32>().ok())
            .map(|id| id.get())
            .ok_or_else(|| io::Error::other("Expected a positive DRM connector ID"))
    };
    let (connector, input) = match args {
        [flag, value, rest @ ..] if flag == "--connector" => (parse(value)?, rest),
        _ => (0, args),
    };
    let (pair, input) = match input {
        [flag, value, rest @ ..] if (flag == "--mirror" || flag == "--right") && connector != 0 => {
            let id = parse(value)?;
            if id == connector {
                return Err(io::Error::other(
                    "Dual output requires two distinct connectors",
                ));
            }
            (
                Some(if flag == "--right" {
                    Pair::Right(id)
                } else {
                    Pair::Mirror(id)
                }),
                rest,
            )
        }
        _ => (None, input),
    };
    match input {
        [] => (),
        [mouse, _] if mouse == "--mouse" => (),
        [mouse, _, keyboard, _] if mouse == "--mouse" && keyboard == "--keyboard" => (),
        _ => {
            return Err(io::Error::other(
                "Expected [--connector ID [--mirror ID | --right ID]] [--mouse DEVICE [--keyboard DEVICE]]",
            ))
        }
    }
    Ok((connector, pair, input))
}

#[cfg(all(test, feature = "kms", target_os = "linux", target_arch = "x86_64"))]
#[test]
fn kms_connector_options() {
    use output::kms::Pair;
    let parse = |s: &str| {
        let args: Vec<_> = s.split_whitespace().map(std::ffi::OsString::from).collect();
        kms_options(&args).map(|(id, mirror, input)| (id, mirror, input.to_vec()))
    };
    assert_eq!(parse("").unwrap(), (0, None, vec![]));
    assert_eq!(parse("--connector 115").unwrap(), (115, None, vec![]));
    let inputs = parse("--mouse m --keyboard k").unwrap();
    assert_eq!(
        parse("--connector 4 --mouse m --keyboard k").unwrap(),
        (4, None, inputs.2.clone())
    );
    assert_eq!(
        parse("--connector 4 --mirror 6 --mouse m --keyboard k").unwrap(),
        (4, Some(Pair::Mirror(6)), inputs.2)
    );
    assert_eq!(
        parse("--connector 4 --right 6 --mouse m").unwrap(),
        (4, Some(Pair::Right(6)), vec!["--mouse".into(), "m".into()])
    );
    for bad in [
        "--right 6",
        "--connector 4 --right 4",
        "--connector 4 --right 5 --mirror 6",
        "--mirror 6",
        "--connector 6 --mirror 6",
        "--connector 1 --mirror 0",
        "--connector 4 --mirror",
        "--connector 1 --mirror 2 --mirror 3",
        "--connector",
        "--connector 0",
        "--connector -1",
        "--connector 4294967296",
        "--connector 2 --connector 3",
        "--connector 1 --keyboard k",
    ] {
        assert!(parse(bad).is_err());
    }
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--egl-check") {
        #[cfg(feature = "egl")]
        return egl_check(&args[1..]);
        #[cfg(not(feature = "egl"))]
        return Err(io::Error::other("EGL check requires --features egl"));
    }
    let start = Instant::now();
    let display = Shared::default();
    display
        .lock()
        .unwrap()
        .configure_output(display::Size::default())?;
    #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
    if args.first().is_some_and(|a| a == "--kms") {
        if args.len() < 6 || args[4] != "--vt" {
            return Err(io::Error::other(
                "usage: x12-server --kms NEW_DIRECTORY CARD WIDTHxHEIGHT --vt N [--connector ID [--mirror ID | --right ID]] [--mouse DEVICE [--keyboard DEVICE]]",
            ));
        }
        let (connector, pair, input) = kms_options(&args[6..])?;
        if pair.is_some()
            && (matches!(std::env::var("X12_PRIME").as_deref(), Ok("i915" | "virtio"))
                || matches!(
                    std::env::var("X12_KMS_CURSOR").as_deref(),
                    Ok("1" | "check")
                ))
        {
            return Err(io::Error::other("Dual output does not support client direct scanout or hardware cursors. Unset X12_PRIME and X12_KMS_CURSOR"));
        }
        if pair.is_some()
            && std::env::var("X12_EGL_SCANOUT").as_deref() == Ok("1")
            && (!cfg!(feature = "egl")
                || !input.is_empty()
                || !std::env::var("X12_EGL_COMPOSE")
                    .is_ok_and(|s| s.starts_with("/dev/dri/renderD")))
        {
            return Err(io::Error::other(
                "Dual GPU output requires an EGL build, X12_EGL_COMPOSE render node and no mouse",
            ));
        }
        let invalid = |_| io::ErrorKind::InvalidInput;
        let mode = args[3].to_string_lossy();
        let (w, h) = mode.split_once('x').ok_or(io::ErrorKind::InvalidInput)?;
        let card = output::kms::Card {
            connector,
            pair,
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
            input.get(1).map(std::path::Path::new),
            input.get(3).map(std::path::Path::new),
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
    input: impl io::Read,
    output: impl Write,
    session: Session,
    start: Instant,
    port: Option<InputPort>,
) -> io::Result<()> {
    serve_transport(
        input,
        output,
        session,
        start,
        port,
        #[cfg(unix)]
        None,
    )
}

fn serve_transport(
    mut input: impl io::Read,
    output: impl Write,
    session: Session,
    start: Instant,
    port: Option<InputPort>,
    #[cfg(unix)] socket: Option<&std::os::unix::net::UnixStream>,
) -> io::Result<()> {
    let mut output = io::BufWriter::new(output);
    let (native, scalable, kms) = {
        let d = session.display.lock().unwrap();
        (d.native(), !d.decorated, port.is_some() && d.kms_feedback)
    };
    let mut image = None;
    let timeline = Arc::new(Mutex::new(Timeline::new(
        session.id,
        1,
        if kms { 2 } else { 1 },
        // Image allocation is still checked against the current output
        // on every create. A KMS session may grow after negotiation.
        if kms {
            4096 * 2160 * 4
        } else {
            native.image_pixels() * 4
        },
    )));
    let mut last = 0;
    let mut negotiated = None;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let mut slot = None;
    #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
    let mut retained = prime::Retained::default();
    let shm = 0;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    let shm = if socket.is_some() {
        let mut local = x12_wire::CAP_SHM_RGB | x12_wire::CAP_REUSE_RGB;
        local |= dma::capability();
        #[cfg(feature = "egl")]
        if session.display.lock().unwrap().egl_import {
            local |= x12_wire::CAP_EGL_PRESENT;
        }
        #[cfg(feature = "kms")]
        if kms && session.display.lock().unwrap().prime.is_some() {
            local |= x12_wire::CAP_PRIME;
            if !session.display.lock().unwrap().prime_i915 {
                local |= x12_wire::CAP_PRIME_RELEASE
                    | x12_wire::CAP_PRIME_ACQUIRE
                    | x12_wire::CAP_PRIME_ASYNC
                    | x12_wire::CAP_PRIME_RETAINED;
            }
            if session.display.lock().unwrap().prime_syncobj {
                local |= x12_wire::CAP_PRIME_SYNCOBJ | x12_wire::CAP_PRIME_FENCED;
            }
        }
        local
    } else {
        shm
    };
    loop {
        let mut read_stream = || {
            Frame::read(&mut input)
                .map(|f| f.map(|frame| (frame, None, None::<std::fs::File>, None::<std::fs::File>)))
        };

        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        let next = if let Some(sock) = socket.filter(|_| negotiated.unwrap_or(0) & shm != 0) {
            x12_wire::shm::receive_with_fences(sock)?
        } else {
            read_stream()?
        };
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        let next = (read_stream)()?;
        let Some((mut f, file, fence, extra)) = next else {
            break;
        };
        if extra.is_some() && f.minor != x12_wire::PRIME_FENCED
            || fence.is_some()
                && !matches!(
                    f.minor,
                    x12_wire::PRIME_ACQUIRE | x12_wire::PRIME_SYNCOBJ | x12_wire::PRIME_FENCED
                )
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if file.is_some()
            && (f.major != 0
                || !matches!(
                    f.minor,
                    x12_wire::SHM_RGB
                        | x12_wire::BIND_RGB
                        | x12_wire::BIND32
                        | x12_wire::IMPORT_DMA
                        | x12_wire::EGL_PRESENT
                        | x12_wire::PRIME_REGISTER
                        | x12_wire::PRIME_FLIP
                        | x12_wire::PRIME_ASYNC
                        | x12_wire::PRIME_TRACKED
                        | x12_wire::PRIME_ACQUIRE
                        | x12_wire::PRIME_SYNCOBJ
                        | x12_wire::PRIME_FENCED
                ))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if f.kind != 0 || f.time != 0 || f.seq <= last {
            return Err(io::ErrorKind::InvalidData.into());
        }
        #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
        if f.major == 0
            && negotiated
                .is_some_and(|bits| bits & (x12_wire::CAP_EGL_PRESENT | x12_wire::CAP_PRIME) != 0)
        {
            display::compositor::ensure_cpu(&session, port.as_ref(), f.minor, &f.data)?;
        }
        let mut feedback = None;
        let mut abort_session = false;
        let mut byte_reply = None;
        let result = if last == 0 {
            if (f.major, f.minor) != (0, 0) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if f.data.is_empty() {
                Ok(vec![session.id, MAX as u32, native.image_limit(), 1])
            } else if f.data.len() != 16 {
                Err(2)
            } else {
                let mut fields = f
                    .data
                    .chunks_exact(4)
                    .map(|b| u32::from_be_bytes(b.try_into().unwrap()));
                let [major, minor, required, optional] =
                    std::array::from_fn(|_| fields.next().unwrap());
                let supported =
                    shm | if kms {
                        x12_wire::CAP_KMS_PRESENT | x12_wire::CAP_QUEUE_DEPTH
                    } else {
                        0
                    } | x12_wire::CAP_RGB_RECT
                        | x12_wire::CAP_PIXELS32
                        | if scalable { x12_wire::CAP_DAMAGE } else { 0 }
                        | if scalable { x12_wire::CAP_SCALE } else { 0 }
                        | if scalable && port.is_some() {
                            x12_wire::CAP_LIVE_SCALE
                        } else {
                            0
                        }
                        | if port.is_some() {
                            3 | x12_wire::CAP_EVENT_EXTENSIONS
                                | x12_wire::CAP_TEXT
                                | x12_wire::CAP_INPUT_STATE
                                | x12_wire::CAP_CLIPBOARD
                        } else {
                            1 | x12_wire::CAP_HEADLESS_PRESENT
                        };
                if (major, minor) != (0, 2) {
                    Err(5)
                } else if required & !supported != 0 {
                    Err(6)
                } else {
                    let enabled = (required | optional) & supported;
                    negotiated = Some(enabled);
                    let event_limit =
                        if enabled & (x12_wire::CAP_EVENT_EXTENSIONS | x12_wire::CAP_TEXT) != 0 {
                            x12_wire::EVENT_LIMIT as u32
                        } else {
                            12
                        };
                    Ok(vec![
                        session.id,
                        0,
                        2,
                        MAX as u32,
                        native.image_limit(),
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
                #[cfg(all(feature = "egl", target_os = "linux", target_arch = "x86_64"))]
                (Some(bits), x12_wire::EGL_PRESENT) if bits & x12_wire::CAP_EGL_PRESENT != 0 => {
                    display::compositor::submit(&session, port.as_ref(), &f.data, file)?
                }
                (_, x12_wire::EGL_PRESENT) => Err(1),
                #[cfg(all(feature = "kms", target_os = "linux", target_arch = "x86_64"))]
                (Some(bits), op)
                    if x12_wire::prime_caps(op)
                        .is_some_and(|required| bits & required == required) =>
                {
                    match op {
                        x12_wire::PRIME_REGISTER | x12_wire::PRIME_FORGET => {
                            retained.update(&session, &f, file)
                        }
                        x12_wire::PRIME_PRESENT => match retained.resolve(&f) {
                            Ok((tracked, buffer)) => prime::submit(
                                &session,
                                port.as_ref(),
                                &tracked,
                                Some(buffer),
                                None,
                                None,
                            )?,
                            Err(code) => Err(code),
                        },
                        _ => prime::submit(&session, port.as_ref(), &f, file, fence, extra)?,
                    }
                }
                (_, op) if x12_wire::prime_caps(op).is_some() => Err(1),
                #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                (Some(bits), x12_wire::IMPORT_DMA)
                    if bits & x12_wire::CAP_DMA_SYSTEM != 0
                        && bits & x12_wire::CAP_PIXELS32 != 0 =>
                {
                    dma::import(image.as_mut(), &f.data, file)
                }
                (_, x12_wire::IMPORT_DMA) => Err(1),
                (bits, x12_wire::SET_CLIPBOARD | x12_wire::GET_CLIPBOARD) => {
                    let required = 2 | x12_wire::CAP_CLIPBOARD;
                    if bits.unwrap_or_default() & required != required {
                        Err(1)
                    } else {
                        session
                            .display
                            .lock()
                            .unwrap()
                            .clipboard(session.id, f.minor == x12_wire::SET_CLIPBOARD, &f.data)
                            .map(|data| {
                                byte_reply = Some(data);
                                Vec::new()
                            })
                    }
                }
                (bits, x12_wire::SET_QUEUE_DEPTH) => {
                    let required = x12_wire::CAP_KMS_PRESENT | x12_wire::CAP_QUEUE_DEPTH;
                    if bits.unwrap_or_default() & required != required {
                        Err(1)
                    } else if let Ok(bytes) = f.data.as_slice().try_into() {
                        let depth = u32::from_be_bytes(bytes).min(4);
                        if depth == 0 {
                            Err(2)
                        } else if timeline.lock().unwrap().set_depth(depth as usize) {
                            Ok(vec![depth])
                        } else {
                            Err(3)
                        }
                    } else {
                        Err(2)
                    }
                }
                (bits, 21..=26) if bits.unwrap_or_default() & x12_wire::CAP_SCALE == 0 => Err(1),
                (bits, 25..=26) if bits.unwrap_or_default() & x12_wire::CAP_DAMAGE == 0 => Err(1),
                (Some(bits), x12_wire::UPLOAD32) if bits & x12_wire::CAP_PIXELS32 != 0 => upload32(
                    image.as_mut(),
                    &f.data,
                    None,
                    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                    None,
                ),
                #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                (Some(bits), x12_wire::BIND32 | x12_wire::REUSE32)
                    if bits & x12_wire::CAP_PIXELS32 != 0
                        && bits & x12_wire::CAP_REUSE_RGB != 0 =>
                {
                    if f.minor == x12_wire::BIND32 && file.is_none() {
                        Err(1)
                    } else {
                        upload32(image.as_mut(), &f.data, file, Some(&mut slot))
                    }
                }
                (_, x12_wire::UPLOAD32 | x12_wire::BIND32 | x12_wire::REUSE32) => Err(1),
                (
                    Some(bits),
                    x12_wire::PRESENT_ASYNC
                    | x12_wire::PRESENT_SCALED_ASYNC
                    | x12_wire::PRESENT_DAMAGE_ASYNC,
                ) if bits & x12_wire::CAP_PRESENT != 0 => {
                    (|| {
                        let scaled = f.minor == x12_wire::PRESENT_SCALED_ASYNC;
                        let damage = f.minor == x12_wire::PRESENT_DAMAGE_ASYNC;
                        if damage {
                            if !(44..=28 + 16 * x12_wire::MAX_RECTS).contains(&f.data.len())
                                || (f.data.len() - 28) % 16 != 0
                            {
                                return Err(2u32);
                            }
                        } else if f.data.len() != if scaled { 28 } else { 12 } {
                            return Err(2u32);
                        }
                        let mut words = f
                            .data
                            .chunks_exact(4)
                            .map(|v| u32::from_be_bytes(v.try_into().unwrap()));
                        let [surface, buffer, _cookie] =
                            std::array::from_fn(|_| words.next().unwrap());
                        let mut args = vec![surface, buffer];
                        args.extend(words);
                        let present = if damage {
                            x12_wire::PRESENT_DAMAGE
                        } else if scaled {
                            x12_wire::PRESENT_SCALED
                        } else {
                            8
                        };
                        let key = Submission {
                            session: session.id,
                            surface,
                            buffer,
                            serial: f.seq,
                        };
                        timeline
                            .lock()
                            .unwrap()
                            .validate(key)
                            .map_err(|e| match e {
                                x12_wire::presentation::Error::Unknown => 4u32,
                                x12_wire::presentation::Error::Invalid => 2,
                                _ => 3,
                            })?;
                        if kms {
                            let mut display = session.display.lock().unwrap();
                            display.execute(session.id, present, &args, image.as_ref())?;
                            {
                                let mut state = timeline.lock().unwrap();
                                if state
                                    .submit(key)
                                    .and_then(|_| state.notify(Event::BufferRelease(key)))
                                    .is_err()
                                {
                                    abort_session = true;
                                    return Err(3);
                                }
                            }
                            // Publish acceptance and release before the compositor
                            // can take this snapshot. Never block under the lock.
                            let ack = Frame {
                                kind: 1,
                                major: 0,
                                minor: f.minor,
                                seq: f.seq,
                                time: 0,
                                data: vec![],
                            };
                            if port.as_ref().unwrap().outgoing.try_send(ack).is_err()
                                || !display.wm.feedback(session.id, 1, f.data[..12].to_vec())
                            {
                                #[cfg(unix)]
                                display.wm.shutdown(session.id);
                                abort_session = true;
                                return Err(3);
                            }
                            display.waiting.push(display::Flip {
                                key,
                                timeline: timeline.clone(),
                                data: f.data[..12].to_vec(),
                            });
                            return Ok(vec![]);
                        }
                        let reply = session.display.lock().unwrap().execute(
                            session.id,
                            present,
                            &args,
                            image.as_ref(),
                        )?;
                        // No other thread can change this session's timeline.
                        timeline.lock().unwrap().submit(key).map_err(|_| {
                            abort_session = true;
                            3u32
                        })?;
                        feedback = Some((key, f.data[..12].to_vec()));
                        Ok(reply)
                    })()
                }
                (
                    _,
                    x12_wire::PRESENT_ASYNC
                    | x12_wire::PRESENT_SCALED_ASYNC
                    | x12_wire::PRESENT_DAMAGE_ASYNC,
                ) => Err(1),
                (Some(_), 7) if f.data.len() == 20 => {
                    let mut words = f
                        .data
                        .chunks_exact(4)
                        .map(|v| u32::from_be_bytes(v.try_into().unwrap()));
                    let [id, x, y, w, h] = std::array::from_fn(|_| words.next().unwrap());
                    let size = session.display.lock().unwrap().size;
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
                    upload_rgb(
                        image.as_mut(),
                        &f.data,
                        None,
                        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                        None,
                    )
                }
                #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                (Some(bits), x12_wire::BIND_RGB | x12_wire::REUSE_RGB)
                    if bits & x12_wire::CAP_REUSE_RGB != 0 =>
                {
                    if f.minor == x12_wire::BIND_RGB && file.is_none() {
                        Err(1)
                    } else {
                        upload_rgb(image.as_mut(), &f.data, file, Some(&mut slot))
                    }
                }
                (Some(bits), x12_wire::SHM_RGB) if bits & x12_wire::CAP_SHM_RGB != 0 => {
                    if file.is_none() {
                        Err(1)
                    } else {
                        upload_rgb(
                            image.as_mut(),
                            &f.data,
                            file,
                            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
                            None,
                        )
                    }
                }
                (_, x12_wire::RGB_RECT) => Err(1),
                (Some(bits), 12) if bits & 1 == 0 => Err(1),
                (Some(bits), 11) if bits & 2 == 0 => Err(1),
                (None, 11)
                    if f.data.len() == 12
                        && u32::from_be_bytes(f.data[4..8].try_into().unwrap()) > 63 =>
                {
                    Err(2)
                }
                (Some(bits), 11) => {
                    let allowed =
                        31 | if bits & x12_wire::CAP_INPUT_STATE != 0 {
                            x12_wire::MASK_STATE
                        } else {
                            0
                        } | if bits & x12_wire::CAP_TEXT != 0 {
                            x12_wire::MASK_TEXT
                        } else {
                            0
                        };
                    if f.data.len() != 8
                        || u32::from_be_bytes(f.data[4..].try_into().unwrap()) & !allowed != 0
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
        if abort_session {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if result.is_ok() && negotiated.unwrap_or(0) & x12_wire::CAP_PRESENT != 0 {
            let mut timeline = timeline.lock().unwrap();
            match f.minor {
                2 => {
                    let im = image.as_ref().unwrap();
                    timeline
                        .register(im.id, u64::from(im.w) * u64::from(im.h) * 4)
                        .map_err(|_| io::ErrorKind::InvalidData)?;
                }
                5 => timeline
                    .destroy(u32::from_be_bytes(f.data[..4].try_into().unwrap()))
                    .map_err(|_| io::ErrorKind::InvalidData)?,
                _ => (),
            }
        }
        let rejected = last == 0 && result.is_err();
        let kms_ack = kms
            && result.is_ok()
            && matches!(
                f.minor,
                x12_wire::PRESENT_ASYNC
                    | x12_wire::PRESENT_SCALED_ASYNC
                    | x12_wire::PRESENT_DAMAGE_ASYNC
            );
        let changed = kms_ack
            || (result.is_ok()
                && f.major == 0
                && matches!(
                    f.minor,
                    8 | 9 | 11 | x12_wire::PRESENT_SCALED | x12_wire::PRESENT_DAMAGE
                ));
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
        f.data =
            byte_reply.unwrap_or_else(|| words.into_iter().flat_map(u32::to_be_bytes).collect());
        f.time = start.elapsed().as_nanos() as u64;
        if let Some(port) = &port {
            // The display worker queued the acceptance before attempting scanout.
            let prime_ack = f.kind == 1 && f.major == 0 && f.minor == x12_wire::PRIME_ASYNC;
            if !kms_ack && !prime_ack {
                let watch = f.major == 0
                    && f.minor == 0
                    && f.kind == 1
                    && negotiated.unwrap_or_default() & x12_wire::CAP_LIVE_SCALE != 0;
                if watch {
                    // Serialize subscription with the first reply. No event
                    // may precede Setup or slip between Setup and registration.
                    let mut display = session.display.lock().unwrap();
                    port.outgoing
                        .try_send(f)
                        .map_err(|_| io::ErrorKind::BrokenPipe)?;
                    display.wm.scale_watchers.insert(session.id);
                } else {
                    port.outgoing
                        .send(f)
                        .map_err(|_| io::ErrorKind::BrokenPipe)?;
                }
            }
            if changed {
                if let Some(tx) = &port.layout {
                    let _ = tx.try_send(());
                }
            }
        } else {
            f.write(&mut output)?;
            if let Some((key, data)) = feedback {
                // The virtual display now owns an independent snapshot.
                f.kind = 3;
                f.major = 2;
                f.data = data;
                for (minor, event) in [
                    (1, Event::BufferRelease(key)),
                    (2, Event::FrameDone(key, Outcome::Headless)),
                ] {
                    timeline
                        .lock()
                        .unwrap()
                        .notify(event)
                        .map_err(|_| io::ErrorKind::InvalidData)?;
                    f.minor = minor;
                    f.time = start.elapsed().as_nanos() as u64;
                    f.write(&mut output)?;
                }
            }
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
