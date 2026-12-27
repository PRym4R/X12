//! Synchronous, opt-in VirtIO scanout. Only the display thread owns DRM.
use super::{InputPort, Session};
use std::{fs::File, io, os::fd::AsRawFd, sync::mpsc, time::Duration};

pub(crate) struct Request {
    pub owner: u32,
    pub window: u32,
    pub buffer: Option<(File, u32)>,
    pub done: mpsc::Sender<Result<(), u32>>,
}

fn check(file: &File, w: u32, h: u32, pitch: u32) -> Result<(), u32> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().map_err(|_| 2u32)?;
    if pitch % 4 != 0
        || pitch < w * 4
        || pitch > 32768
        || meta.len() < u64::from(pitch) * u64::from(h)
        || meta.mode() & 0o170000 != 0
    {
        return Err(2);
    }
    let fd = file.as_raw_fd();
    let name = std::fs::read_link(format!("/proc/self/fd/{fd}")).map_err(|_| 1u32)?;
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).map_err(|_| 1u32)?;
    if !name.as_os_str().as_encoded_bytes().starts_with(b"/dmabuf:")
        || !info.lines().any(|s| s == "exp_name:\tvirtio_gpu")
    {
        return Err(1);
    }
    Ok(())
}

pub fn submit(
    session: &Session,
    port: Option<&InputPort>,
    op: u16,
    data: &[u8],
    file: Option<File>,
) -> io::Result<Result<Vec<u32>, u32>> {
    let Some(wake) = port.and_then(|p| p.repaint.as_ref()) else {
        return Ok(Err(1));
    };
    let end = op == x12_wire::PRIME_END;
    if data.len() != if end { 4 } else { 28 } || file.is_some() == end {
        return Ok(Err(2));
    }
    let word = |i: usize| u32::from_be_bytes(data[i..i + 4].try_into().unwrap());
    let window = word(0);
    let (tx, size) = {
        let display = session.display.lock().unwrap();
        let Some(tx) = display.prime.clone() else {
            return Ok(Err(1));
        };
        if !display.prime_target(session.id, window) {
            return Ok(Err(4));
        }
        (tx, display.native())
    };
    let buffer = if let Some(file) = file {
        if (word(4), word(8)) != (size.width, size.height) {
            return Ok(Err(2));
        }
        if word(12) != x12_wire::XRGB8888 || word(20) != 0 || word(24) != 0 {
            return Ok(Err(1));
        }
        let pitch = word(16);
        if let Err(e) = check(&file, size.width, size.height, pitch) {
            return Ok(Err(e));
        }
        Some((file, pitch))
    } else {
        None
    };
    let (done, reply) = mpsc::channel();
    if tx
        .try_send(Request {
            owner: session.id,
            window,
            buffer,
            done,
        })
        .is_err()
    {
        return Ok(Err(3));
    }
    // Neither the display lock nor the writer is held across a flip.
    wake.send((u16::MAX, x12_wire::PRIME_FLIP, 1))
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    let result = reply
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    Ok(result.map(|_| Vec::new()))
}
