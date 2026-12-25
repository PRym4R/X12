//! Optional Linux x86-64 VT_PROCESS ownership for the standalone server.
use std::{
    fs::File,
    io,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    sync::mpsc::SyncSender,
    thread,
};

pub const SIGNAL: u16 = u16::MAX - 1;
pub const REBIND: u16 = 35; // Linux x86-64, explicit operator retry
const GET_MODE: u64 = 0x5601;
const SET_MODE: u64 = 0x5602;
const GET_STATE: u64 = 0x5603;
const RELEASE: u64 = 0x5605;
const KD_GET: u64 = 0x4b3b;
const KD_SET: u64 = 0x4b3a;
const LEAVE: u16 = 10; // SIGUSR1
const ENTER: u16 = 12; // SIGUSR2
type SigSet = [u64; 16];

unsafe extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
    fn sigemptyset(set: *mut SigSet) -> i32;
    fn sigaddset(set: *mut SigSet, sig: i32) -> i32;
    fn pthread_sigmask(how: i32, set: *const SigSet, old: *mut SigSet) -> i32;
    fn sigwait(set: *const SigSet, sig: *mut i32) -> i32;
}

pub struct Console {
    tty: File,
    original: [u16; 4],
    pub active: bool,
}

fn control(tty: &File, request: u64, arg: usize) -> io::Result<()> {
    // Only used for scalar ioctl arguments.
    if unsafe { ioctl(tty.as_raw_fd(), request, arg) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl Console {
    pub fn enter(n: u16, tx: SyncSender<(u16, u16, i32)>) -> io::Result<Self> {
        if !(1..=63).contains(&n) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        use std::os::{
            fd::AsFd,
            unix::fs::{FileTypeExt, MetadataExt},
        };
        let inherited = File::from(io::stdin().as_fd().try_clone_to_owned()?);
        let meta = inherited.metadata()?;
        let tty = if meta.file_type().is_char_device() && meta.rdev() == (4 << 8) + u64::from(n) {
            inherited
        } else {
            File::options()
                .read(true)
                .write(true)
                .custom_flags(0x100)
                .open(format!("/dev/tty{n}"))? // O_NOCTTY
        };
        let fd = tty.as_raw_fd();
        let mut state = [0u16; 3];
        let mut original = [0u16; 4];
        let mut kd = 0i32;
        let mut set = [0; 16];
        // Linux vt_stat, vt_mode and KDGETMODE use 6, 8 and 4 bytes.
        // Block signals before creating any workers. This process exits
        // when the render loop returns, so the mask is process-lifetime.
        unsafe {
            if ioctl(fd, GET_STATE, state.as_mut_ptr()) < 0
                || ioctl(fd, GET_MODE, original.as_mut_ptr()) < 0
                || ioctl(fd, KD_GET, &mut kd) < 0
            {
                return Err(io::Error::last_os_error());
            }
            if state[0] != n || original[0] & 255 != 0 || kd != 0 {
                return Err(io::Error::other(
                    "Expected the active VT in automatic text mode",
                ));
            }
            sigemptyset(&mut set);
            for sig in [1, 2, 15, LEAVE as i32, ENTER as i32, REBIND as i32] {
                sigaddset(&mut set, sig);
            }
            let err = pthread_sigmask(0, &set, std::ptr::null_mut());
            if err != 0 {
                return Err(io::Error::from_raw_os_error(err));
            }
            let mode = [1u16, LEAVE, ENTER, 0];
            if ioctl(fd, SET_MODE, mode.as_ptr()) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let console = Self {
            tty,
            original,
            active: true,
        };
        if unsafe { ioctl(fd, GET_STATE, state.as_mut_ptr()) } < 0 || state[0] != n {
            return Err(io::Error::other("VT switched during acquisition"));
        }
        control(&console.tty, KD_SET, 1)?;
        thread::Builder::new().spawn(move || loop {
            let mut sig = 0;
            // sigwait writes one int and uses the copied signal set.
            let err = unsafe { sigwait(&set, &mut sig) };
            if err != 0 || tx.send((SIGNAL, sig as u16, 0)).is_err() {
                break;
            }
        })?;
        Ok(console)
    }

    pub fn switch(&self, number: u16) -> io::Result<()> {
        control(&self.tty, 0x5606, number as usize) // VT_ACTIVATE
    }

    pub fn handle(&mut self, signal: u16) -> io::Result<bool> {
        match signal {
            LEAVE => {
                control(&self.tty, RELEASE, 1)?;
                self.active = false;
            }
            ENTER => {
                control(&self.tty, RELEASE, 2)?;
                self.active = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        let text = control(&self.tty, KD_SET, 0);
        // Restore the exact eight-byte mode returned by VT_GETMODE.
        if unsafe { ioctl(self.tty.as_raw_fd(), SET_MODE, self.original.as_ptr()) } < 0
            || text.is_err()
        {
            eprintln!("Failed to restore VT mode");
        }
    }
}
