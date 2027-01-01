use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
};
pub type Bands = Vec<std::ops::Range<usize>>;

// Scene patches arrive in scanline order, but cursor repairs may be
// appended anywhere. Keep the existing allocation for the normalized list.
pub(super) fn normalize(bands: &mut Bands) {
    bands.retain(|r| !r.is_empty());
    if !bands.is_sorted_by_key(|r| r.start) {
        bands.sort_unstable_by_key(|r| r.start);
    }
    bands.dedup_by(|next, prev| {
        if next.start > prev.end {
            return false;
        }
        prev.end = prev.end.max(next.end);
        true
    });
}

// The next back buffer is two frames old. Merge the two normalized lists
// directly into the writes, without allocating or sorting a combined list.
#[cfg(any(feature = "kms", test))]
pub(super) fn repair<'a>(
    current: &'a [std::ops::Range<usize>],
    previous: &'a [std::ops::Range<usize>],
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let mut a = current.iter().peekable();
    let mut b = previous.iter().peekable();
    let mut ranges = std::iter::from_fn(move || match (a.peek(), b.peek()) {
        (Some(x), Some(y)) if x.start <= y.start => a.next(),
        (_, Some(_)) => b.next(),
        _ => a.next(),
    })
    .peekable();
    std::iter::from_fn(move || {
        let mut span = ranges.next()?.clone();
        while let Some(next) = ranges.next_if(|r| r.start <= span.end) {
            span.end = span.end.max(next.end);
        }
        Some(span)
    })
}

#[test]
fn repair_matches_union_for_every_pair_of_eight_byte_masks() {
    let bands = |mask: usize| {
        let mut v: Bands = (0..8)
            .rev()
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| i..i + 1)
            .collect();
        v.push(0..0);
        normalize(&mut v);
        v
    };
    let patterns: Vec<_> = (0..256).map(bands).collect();
    for (a, left) in patterns.iter().enumerate() {
        for (b, right) in patterns.iter().enumerate() {
            assert!(
                repair(left, right).eq(patterns[a | b].iter().cloned()),
                "{a} {b}"
            );
        }
    }
    let mut nested = vec![6..8, 0..7, 1..2, 2..4, 8..9, 12..15, 12..15];
    normalize(&mut nested);
    assert_eq!(nested, [0..9, 12..15]);
}

pub enum Output {
    Fb(File, [usize; 4]),
    #[cfg(feature = "kms")]
    Kms(kms::Card),
}

impl Output {
    pub fn activate(&mut self) -> io::Result<[usize; 4]> {
        match self {
            Self::Fb(_, mode) => Ok(*mode),
            #[cfg(feature = "kms")]
            Self::Kms(card) => card.start(),
        }
    }

    pub fn resume(&mut self) -> io::Result<[usize; 4]> {
        match self {
            Self::Fb(file, _) => super::fbdev::query(file),
            #[cfg(feature = "kms")]
            Self::Kms(card) => card.start(),
        }
    }

    pub fn pause(&mut self) -> io::Result<()> {
        match self {
            Self::Fb(..) => Ok(()),
            #[cfg(feature = "kms")]
            Self::Kms(card) => card.stop(),
        }
    }

    pub fn present(&mut self, bytes: &[u8], bands: Bands) -> io::Result<usize> {
        let mut written = 0;
        match self {
            Self::Fb(file, _) => {
                for band in bands {
                    if band.is_empty() {
                        continue;
                    }
                    file.seek(SeekFrom::Start(band.start as u64))?;
                    file.write_all(&bytes[band.clone()])?;
                    written += band.len();
                }
            }
            #[cfg(feature = "kms")]
            Self::Kms(card) => {
                for band in repair(&bands, &card.previous) {
                    card.write(band.start, &bytes[band.clone()])?;
                    written += band.len()
                        * if matches!(card.pair, Some(kms::Pair::Mirror(_))) {
                            2
                        } else {
                            1
                        };
                }
                card.flip()?;
                card.previous = bands;
            }
        }
        Ok(written)
    }
}

#[cfg(feature = "kms")]
pub mod kms {
    use std::{
        ffi::c_void,
        fs::File,
        io,
        os::{fd::AsRawFd, unix::fs::MetadataExt},
        path::PathBuf,
        ptr::NonNull,
    };
    unsafe extern "C" {
        fn x12_kms_start(
            fd: i32,
            w: u32,
            h: u32,
            pitch: *mut u32,
            connector: *mut u32,
        ) -> *mut c_void;
        fn x12_kms_cursor(output: *mut c_void, sprite: *const u32, x: i32, y: i32) -> i32;
        fn x12_kms_attach(output: *mut c_void, connector: u32, pitch: u32, extended: i32) -> i32;
        fn x12_kms_poll_output(output: *mut c_void) -> i32;
        fn x12_kms_resize(output: *mut c_void, w: u32, h: u32, pitch: *mut u32) -> i32;
        fn x12_kms_stop(output: *mut c_void) -> i32;
        fn x12_kms_flip(output: *mut c_void) -> i32;
        #[cfg(feature = "egl")]
        fn x12_egl_queue_wait(fd: i32) -> i32;
        #[cfg(feature = "egl")]
        fn x12_kms_present_pages(
            output: *mut c_void,
            fd: i32,
            right: i32,
            pitch: u32,
            wait: Option<unsafe extern "C" fn(i32) -> i32>,
        ) -> i32;
        #[cfg(feature = "egl")]
        fn x12_kms_prime_wait(
            output: *mut c_void,
            fd: i32,
            pitch: u32,
            wait: unsafe extern "C" fn(i32) -> i32,
        ) -> i32;
        fn x12_kms_prime_flip(output: *mut c_void, fd: i32, pitch: u32) -> i32;
        fn x12_kms_release_capable(output: *mut c_void) -> i32;
        fn x12_kms_prime_release(output: *mut c_void, fd: i32, pitch: u32, sync: i32) -> i32;
        fn x12_kms_copy(output: *mut c_void, offset: usize, bytes: *const u8, len: usize) -> i32;
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Pair {
        Mirror(u32),
        Right(u32),
    }

    pub struct Card {
        // Zero selects the sole connected port on first activation.
        pub connector: u32,
        pub pair: Option<Pair>,
        pub path: PathBuf,
        pub width: u32,
        pub height: u32,
        pub active: Option<(File, NonNull<c_void>)>,
        pub previous: super::Bands,
    }
    impl Card {
        pub fn start(&mut self) -> io::Result<[usize; 4]> {
            let extended = matches!(self.pair, Some(Pair::Right(_)));
            if self.active.is_some()
                || (extended && self.width > 2048)
                || !(640..=4096).contains(&self.width)
                || !(400..=2160).contains(&self.height)
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let file = File::options().read(true).write(true).open(&self.path)?;
            if (file.metadata()?.rdev() >> 8) & 0xfff != 226 {
                return Err(io::Error::other("Expected a DRM card"));
            }
            let mut pitch = 0;
            // Keep the descriptor alive until the matching stop call.
            let ptr = unsafe {
                x12_kms_start(
                    file.as_raw_fd(),
                    self.width,
                    self.height,
                    &mut pitch,
                    &mut self.connector,
                )
            };
            self.active = Some((
                file,
                NonNull::new(ptr).ok_or_else(io::Error::last_os_error)?,
            ));
            if let Some(Pair::Mirror(id) | Pair::Right(id)) = self.pair {
                // Both controllers share one DRM master. Stop restores the first
                // output too if the second cannot be initialized.
                let error = unsafe { x12_kms_attach(ptr, id, pitch, extended.into()) };
                if error != 0 {
                    self.stop()?;
                    return Err(io::Error::from_raw_os_error(error));
                }
            }
            self.previous.clear();
            if extended {
                // One tightly packed desktop. KMS handles physical row padding.
                return Ok([
                    self.width as usize * 2,
                    self.height as usize,
                    32,
                    self.width as usize * 8,
                ]);
            }
            Ok([
                self.width as usize,
                self.height as usize,
                32,
                pitch as usize,
            ])
        }
        pub fn connected(&mut self) -> io::Result<bool> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            // Called between submissions by the sole display thread.
            match unsafe { x12_kms_poll_output(ptr.as_ptr()) } {
                0 => Ok(true),
                1 => Ok(false),
                2 => {
                    self.previous.clear();
                    Ok(true)
                }
                status => Err(io::Error::from_raw_os_error(-status)),
            }
        }
        pub fn resize(&mut self, width: u32, height: u32) -> io::Result<Option<usize>> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            let mut pitch = 0;
            // The display thread exclusively owns the active output.
            let status = unsafe { x12_kms_resize(ptr.as_ptr(), width, height, &mut pitch) };
            if status < 0 {
                return Err(io::Error::from_raw_os_error(-status));
            }
            if status > 0 {
                eprintln!(
                    "KMS mode rejected {width}x{height}: {}",
                    io::Error::from_raw_os_error(status)
                );
                return Ok(None);
            }
            self.width = width;
            self.height = height;
            self.previous.clear();
            Ok(Some(pitch as usize))
        }

        pub fn stop(&mut self) -> io::Result<()> {
            if let Some((_file, ptr)) = self.active.take() {
                // take() guarantees exactly one free, before the fd closes.
                let error = unsafe { x12_kms_stop(ptr.as_ptr()) };
                if error != 0 {
                    return Err(io::Error::from_raw_os_error(error));
                }
            }
            Ok(())
        }
        pub fn cursor(&mut self, sprite: Option<&[u32; 256]>, x: i32, y: i32) -> io::Result<bool> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            let pixels = sprite.map_or(std::ptr::null(), |s| s.as_ptr());
            // The display thread owns the active card. KMS copies the sprite synchronously.
            let status = unsafe { x12_kms_cursor(ptr.as_ptr(), pixels, x, y) };
            if status < 0 {
                return Err(io::Error::from_raw_os_error(-status));
            }
            if status > 0 {
                eprintln!(
                    "KMS cursor unavailable: {}",
                    io::Error::from_raw_os_error(status)
                );
            }
            Ok(status == 0)
        }
        pub fn release_capable(&mut self) -> bool {
            self.active
                .as_ref()
                .is_some_and(|(_, ptr)| unsafe { x12_kms_release_capable(ptr.as_ptr()) != 0 })
        }
        #[cfg(feature = "egl")]
        pub fn present_pages(
            &mut self,
            left: &File,
            pitch: u32,
            right: Option<&File>,
            release: bool,
        ) -> io::Result<bool> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            // Both DMA-BUF descriptors are borrowed through both flip completions.
            let error = unsafe {
                x12_kms_present_pages(
                    ptr.as_ptr(),
                    left.as_raw_fd(),
                    right.map_or(-1, AsRawFd::as_raw_fd),
                    pitch,
                    if release {
                        Some(x12_egl_queue_wait)
                    } else {
                        None
                    },
                )
            };
            Ok(Self::prime_result(error)?.is_ok())
        }
        #[cfg(feature = "egl")]
        pub fn prime_wait(&mut self, file: &File, pitch: u32) -> io::Result<bool> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            // KMS calls the EGL callback synchronously with a borrowed sync_file.
            let error = unsafe {
                x12_kms_prime_wait(ptr.as_ptr(), file.as_raw_fd(), pitch, x12_egl_queue_wait)
            };
            Ok(Self::prime_result(error)?.is_ok())
        }
        pub fn prime(
            &mut self,
            file: &File,
            pitch: u32,
            release: Option<&File>,
        ) -> io::Result<Result<(), u32>> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            let error = unsafe {
                match release {
                    Some(sync) => x12_kms_prime_release(
                        ptr.as_ptr(),
                        file.as_raw_fd(),
                        pitch,
                        sync.as_raw_fd(),
                    ),
                    None => x12_kms_prime_flip(ptr.as_ptr(), file.as_raw_fd(), pitch),
                }
            };
            Self::prime_result(error)
        }
        fn prime_result(error: i32) -> io::Result<Result<(), u32>> {
            match error {
                0 => Ok(Ok(())),
                9 => Ok(Err(2)),
                // ENODEV, EINVAL, ENOSYS and EOPNOTSUPP before submission.
                19 | 22 | 38 | 95 => Ok(Err(1)),
                _ => Err(io::Error::from_raw_os_error(error)),
            }
        }
        pub fn flip(&mut self) -> io::Result<()> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            // The exclusive card borrow lasts through the synchronous callback.
            let error = unsafe { x12_kms_flip(ptr.as_ptr()) };
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
            Ok(())
        }
        pub fn write(&self, offset: usize, bytes: &[u8]) -> io::Result<()> {
            let (_, ptr) = self.active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            // C bounds-checks the mapping and copies the slice synchronously.
            let error = unsafe { x12_kms_copy(ptr.as_ptr(), offset, bytes.as_ptr(), bytes.len()) };
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
            Ok(())
        }
    }
    impl Drop for Card {
        fn drop(&mut self) {
            if let Err(e) = self.stop() {
                eprintln!("KMS restoration failed: {e}");
            }
        }
    }
}
