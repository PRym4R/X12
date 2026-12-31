use crate::Shared;
use std::{
    io::{self, Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

pub(crate) struct Renderer {
    child: Child,
    link: UnixStream,
}
impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Renderer {
    pub fn start(path: &str) -> io::Result<Self> {
        let (link, peer) = UnixStream::pair()?;
        let timeout = Some(Duration::from_millis(250));
        link.set_read_timeout(timeout)?;
        link.set_write_timeout(timeout)?;
        let child = Command::new(path)
            .stdin(Stdio::from(OwnedFd::from(peer.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(peer)))
            .spawn()?;
        Ok(Self { link, child })
    }
    fn words(&mut self, msg: [u32; 4], n: usize) -> io::Result<Vec<u32>> {
        self.link.write_all(
            &msg.into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )?;
        let mut bytes = vec![0; n * 4];
        self.link.read_exact(&mut bytes)?;
        Ok(bytes
            .chunks_exact(4)
            .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
            .collect())
    }
    pub fn configure(&mut self, shared: &Shared) -> io::Result<[[i32; 4]; 256]> {
        let data = self.words([3, 0, 0, 0], 1024 + 26 + 5)?;
        let slots = data[1024..1050]
            .chunks_exact(2)
            .map(|r| (r[0], r[1]))
            .collect::<Vec<_>>();
        let size = shared.lock().unwrap().size;
        if slots.iter().any(|&(x, y)| !size.fits(x, y, 48, 30)) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let [w, h, grip, title_flags, body_flags]: [u32; 5] = data[1050..].try_into().unwrap();
        if !size.fits(0, 0, w, h)
            || grip > size.height
            || !matches!(title_flags, 0..=3 | 5 | 7)
            || body_flags > 3
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut d = shared.lock().unwrap();
        d.slots = slots;
        d.wm.geometry = super::wm::Geometry {
            minimum: (w, h),
            grip,
            title_flags,
            body_flags,
        };
        Ok(std::array::from_fn(|i| {
            std::array::from_fn(|j| data[i * 4 + j] as i32)
        }))
    }
    fn overlay(&mut self, shared: &Shared) -> io::Result<()> {
        let key = {
            let d = shared.lock().unwrap();
            let Some(k) = d.overlay_key() else {
                return Ok(());
            };
            if d.overlay.as_ref().is_some_and(|(old, _)| *old == k) {
                return Ok(());
            }
            k
        };
        let [left, top, width, height, title, flags] = key;
        let data = self.words([4, width, height, title | (flags << 16)], 80)?;
        let mut rects = vec![];
        for r in data.chunks_exact(5) {
            let [x, y, w, h, c]: [u32; 5] = r.try_into().unwrap();
            if w == 0 || h == 0 {
                continue;
            }
            if x >= width || y >= height || w > width - x || h > height - y {
                return Err(io::ErrorKind::InvalidData.into());
            }
            rects.push([left + x, top + y, w, h, c & 0xffffff]);
        }
        shared.lock().unwrap().overlay = Some((key, rects));
        Ok(())
    }
    pub fn refresh(&mut self, shared: &Shared) -> io::Result<()> {
        self.overlay(shared)?;
        let jobs: Vec<_> = shared
            .lock()
            .unwrap()
            .stack
            .iter()
            .filter_map(|w| {
                let frame = w.frame.as_ref()?;
                if !w.chrome.hidden && !w.controls() {
                    return None;
                }
                let key = w.sprite_key();
                if w.chrome.sprite.as_ref().is_some_and(|(k, _)| *k == key) {
                    return None;
                }
                Some((w.generation, key, w.chrome.hidden.then(|| frame.clone())))
            })
            .collect();
        // Never hold the display lock across helper I/O.
        for (generation, key, frame) in jobs {
            let mut request: Vec<_> = key.into_iter().flat_map(u32::to_le_bytes).collect();
            if let Some(src) = &frame {
                request.extend(src.cpu().iter().flat_map(|p| p.to_le_bytes()));
            }
            self.link.write_all(&request)?;
            let count = if frame.is_some() {
                48 * 30
            } else {
                key[1] * key[2]
            };
            let mut bytes = vec![0; count as usize * 4];
            self.link.read_exact(&mut bytes)?;
            let pixels = bytes
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .collect();
            let mut display = shared.lock().unwrap();
            let d = &mut *display;
            if let Some(w) = d
                .stack
                .iter_mut()
                .find(|w| w.generation == generation && w.sprite_key() == key)
            {
                if let Some(src) = frame {
                    if !w.frame.as_ref().is_some_and(|f| Arc::ptr_eq(f, &src)) {
                        continue;
                    }
                }
                // The window may have appeared after the previous helper
                // request, so its first frame may lack the controls.
                if let Some(damage) = &mut d.damage {
                    damage.expose(w);
                }
                w.chrome.sprite = Some((key, pixels));
            }
        }
        Ok(())
    }
}

#[test]
fn stopped_helper_times_out_without_locking_display() {
    use std::time::Instant;
    let mut renderer = Renderer::start("/bin/cat").unwrap();
    assert!(Command::new("kill")
        .arg("-STOP")
        .arg(renderer.child.id().to_string())
        .status()
        .unwrap()
        .success());
    let display = Shared::default();
    let im = crate::Image {
        id: 1,
        w: 100,
        h: 80,
        pixels: vec![11; 8000],
    };
    {
        let mut d = display.lock().unwrap();
        d.execute(1, 7, &[1, 0, 0, 100, 80], None).unwrap();
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        d.execute(1, 11, &[1, 39, 20], None).unwrap();
    }
    let peer = display.clone();
    let start = Instant::now();
    let worker = std::thread::spawn(move || renderer.refresh(&peer));
    std::thread::sleep(Duration::from_millis(50));
    {
        let mut d = display
            .try_lock()
            .expect("helper IPC held the display lock");
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        assert_eq!(d.snapshot(Some(1), 0, 0, 1, 1), [11]);
    }
    let error = worker.join().unwrap().unwrap_err();
    assert!(matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn external_buttons_and_thumbnails() {
    let path = std::env::temp_dir().join(format!("x12-decor-{}", std::process::id()));
    assert!(Command::new("gcc")
        .args(["-Wall", "-Werror", "../../examples/decor.c", "-o"])
        .arg(&path)
        .status()
        .unwrap()
        .success());
    let mut renderer = Renderer::start(path.to_str().unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();
    let shared = Shared::default();
    let keys = renderer.configure(&shared).unwrap();
    assert_eq!(keys[61], [3, -32, -20, 1]);
    assert_eq!(keys[105], [4, -10, 0, 2]);
    let im = crate::Image {
        id: 1,
        w: 100,
        h: 80,
        pixels: vec![77; 8000],
    };
    {
        let mut d = shared.lock().unwrap();
        d.decorated = true;
        d.execute(1, 7, &[1, 0, 0, 100, 80], None).unwrap();
        d.execute(1, 8, &[1, 1], Some(&im)).unwrap();
        d.execute(1, 11, &[1, 39, 20], None).unwrap();
    }
    shared.lock().unwrap().wm.focus = Some((1, 1));
    renderer.refresh(&shared).unwrap();
    let update = |d: &mut super::Display, screen: &mut [u32]| {
        for (x, y, w, pixels) in d.patches(false).unwrap() {
            for (dy, row) in pixels.chunks_exact(w as usize).enumerate() {
                let start = (y as usize + dy) * 640 + x as usize;
                screen[start..start + row.len()].copy_from_slice(row);
            }
        }
        assert_eq!(screen, d.desktop());
    };
    let mut screen = {
        let mut d = shared.lock().unwrap();
        d.track_damage();
        assert!(d.patches(true).is_none());
        let screen = d.desktop();
        assert_eq!(screen[0], 0xffa537);
        d.wm.corner = Some((20, 10));
        screen
    };
    renderer.refresh(&shared).unwrap();
    {
        let mut d = shared.lock().unwrap();
        update(&mut d, &mut screen);
        assert_eq!(screen[89 * 640 + 119], 0xffa537);
        assert_eq!(d.snapshot(None, 12, 10, 1, 1), [0x172437]);
        assert_eq!(d.snapshot(Some(1), 12, 10, 1, 1), [77]);
        assert!(d.control_press(28, 10));
    }
    renderer.refresh(&shared).unwrap();
    {
        let mut d = shared.lock().unwrap();
        update(&mut d, &mut screen);
        assert_eq!(screen[380 * 640 + 12], 77);
        assert!(d.control_press(12, 380));
    }
    renderer.refresh(&shared).unwrap();
    let mut d = shared.lock().unwrap();
    update(&mut d, &mut screen);
    assert_eq!(screen[380 * 640 + 12], 0);
    assert_eq!(d.snapshot(Some(1), 12, 10, 1, 1), [77]);
}
