#[cfg(unix)]
fn main() -> Result<(), String> {
    use std::{env, os::unix::net::UnixStream, time::Duration};

    let mut args = env::args_os().skip(1);
    let usage = "Usage: x12-info PATH_TO_DISPLAY_SOCKET";
    let path = args.next().ok_or(usage)?;
    if args.next().is_some() {
        return Err(usage.into());
    }
    let stream =
        UnixStream::connect(&path).map_err(|e| format!("Cannot connect to {path:?}: {e}"))?;
    let timeout = Some(Duration::from_secs(10));
    stream
        .set_read_timeout(timeout)
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(timeout)
        .map_err(|e| e.to_string())?;
    let features = [
        (1, "Bitmap"),
        (2, "Input subscriptions"),
        (x12_wire::CAP_EVENT_EXTENSIONS, "Event extensions"),
        (x12_wire::CAP_RGB_RECT, "RGB rectangles"),
        (x12_wire::CAP_SHM_RGB, "Shared RGB"),
        (x12_wire::CAP_REUSE_RGB, "Reusable RGB"),
        (x12_wire::CAP_HEADLESS_PRESENT, "Headless PresentAsync"),
        (x12_wire::CAP_KMS_PRESENT, "KMS PresentAsync"),
        (x12_wire::CAP_PIXELS32, "32-bit pixels"),
        (x12_wire::CAP_SCALE, "Surface scaling"),
        (x12_wire::CAP_LIVE_SCALE, "Output scale events"),
        (x12_wire::CAP_TEXT, "UTF-8 text input"),
        (x12_wire::CAP_INPUT_STATE, "Input transitions"),
        (x12_wire::CAP_CLIPBOARD, "UTF-8 clipboard"),
        (x12_wire::CAP_EGL_PRESENT, "EGL linear ARGB8888 composition"),
        (x12_wire::CAP_DMA_SYSTEM, "System DMA-BUF snapshot"),
        (
            x12_wire::CAP_PRIME_ASYNC,
            "VirtIO asynchronous direct scanout",
        ),
        (
            x12_wire::CAP_PRIME_RETAINED,
            "VirtIO retained scanout buffers",
        ),
        (x12_wire::CAP_PRIME, "VirtIO direct scanout"),
        (x12_wire::CAP_PRIME_RELEASE, "VirtIO scanout release events"),
        (
            x12_wire::CAP_PRIME_FENCED,
            "VirtIO combined acquire and release fences",
        ),
        (x12_wire::CAP_PRIME_SYNCOBJ, "VirtIO DRM release fences"),
        (
            x12_wire::CAP_PRIME_ACQUIRE,
            "VirtIO sync_file acquire fences",
        ),
        (x12_wire::CAP_DAMAGE, "Buffer damage"),
        (x12_wire::CAP_QUEUE_DEPTH, "KMS queue depth"),
    ];
    let optional = features.iter().fold(0, |bits, (bit, _)| bits | bit);
    let mut client = x12::Client::open_unix(stream, Some((0, optional)))
        .map_err(|code| format!("Draft 0.2 setup failed ({code})"))?;
    let s = client.setup().ok_or("Missing negotiated profile")?;
    let [w, h, windows, pixels] = client
        .display_info()
        .map_err(|code| format!("GetDisplay failed ({code})"))?;
    client
        .sync()
        .map_err(|code| format!("Sync failed ({code})"))?;
    println!("Protocol: {}.{}", s.version.0, s.version.1);
    println!("Session: {}", s.namespace);
    println!("Display: {w}x{h}");
    if s.features & x12_wire::CAP_SCALE != 0 {
        let [pw, ph, n, d] = client
            .output_info()
            .map_err(|code| format!("GetOutput failed ({code})"))?;
        println!("Physical output: {pw}x{ph}");
        println!("Preferred scale: {n}/{d}");
    }
    println!("Maximum windows: {windows}");
    println!("Maximum readback: {pixels} pixels");
    println!("Maximum frame: {} bytes", s.frame_bytes);
    println!("Maximum image side: {} pixels", s.image_side);
    println!("Images per session: {}", s.image_count);
    println!("Maximum event payload: {} bytes", s.event_bytes);
    for (bit, name) in features {
        println!(
            "{name}: {}",
            if s.features & bit != 0 { "yes" } else { "no" }
        );
    }
    println!("Sync: OK");
    Ok(())
}

#[cfg(not(unix))]
fn main() -> Result<(), &'static str> {
    Err("x12-info requires Unix sockets")
}
