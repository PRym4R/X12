use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
};
pub type Bands = Vec<std::ops::Range<usize>>;

// The next back buffer is two frames old. Refresh the union of this
// frame's damage and the previous frame's damage from the latest scene.
pub(super) fn repair(
    current: &[std::ops::Range<usize>],
    previous: &[std::ops::Range<usize>],
) -> Bands {
    let mut ranges: Vec<_> = current
        .iter()
        .chain(previous)
        .filter(|r| !r.is_empty())
        .cloned()
        .collect();
    ranges.sort_unstable_by_key(|r| r.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(4);
    for r in ranges {
        if let Some(last) = merged.last_mut() {
            if r.start <= last.end {
                last.end = last.end.max(r.end);
                continue;
            }
        }
        merged.push(r);
    }
    merged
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
                    written += band.len();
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
        fn x12_kms_start(fd: i32, w: u32, h: u32, pitch: *mut u32) -> *mut c_void;
        fn x12_kms_stop(output: *mut c_void) -> i32;
        fn x12_kms_flip(output: *mut c_void) -> i32;
        fn x12_kms_prime_flip(output: *mut c_void, fd: i32, pitch: u32) -> i32;
        fn x12_kms_release_capable(output: *mut c_void) -> i32;
        fn x12_kms_prime_release(output: *mut c_void, fd: i32, pitch: u32, sync: i32) -> i32;
        fn x12_kms_copy(output: *mut c_void, offset: usize, bytes: *const u8, len: usize) -> i32;
    }
    pub struct Card {
        pub path: PathBuf,
        pub width: u32,
        pub height: u32,
        pub active: Option<(File, NonNull<c_void>)>,
        pub previous: super::Bands,
    }
    impl Card {
        pub fn start(&mut self) -> io::Result<[usize; 4]> {
            if self.active.is_some()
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
            let ptr =
                unsafe { x12_kms_start(file.as_raw_fd(), self.width, self.height, &mut pitch) };
            self.active = Some((
                file,
                NonNull::new(ptr).ok_or_else(io::Error::last_os_error)?,
            ));
            self.previous.clear();
            Ok([
                self.width as usize,
                self.height as usize,
                32,
                pitch as usize,
            ])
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
        pub fn release_capable(&mut self) -> bool {
            self.active
                .as_ref()
                .is_some_and(|(_, ptr)| unsafe { x12_kms_release_capable(ptr.as_ptr()) != 0 })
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
