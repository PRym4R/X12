//! Linux x86-64 Unix socket ancillary data and shared RGB mappings.
use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::UnixStream,
    },
};

#[repr(C)]
struct Iovec {
    base: *mut u8,
    len: usize,
}
#[repr(C)]
struct Msg {
    name: *mut u8,
    namelen: u32,
    iov: *mut Iovec,
    count: usize,
    control: *mut Control,
    space: usize,
    flags: i32,
}
#[repr(C)]
#[derive(Default)]
struct Control {
    len: usize,
    level: i32,
    kind: i32,
    // CMSG_SPACE for three descriptors also fits a fourth. Own and
    // close that descriptor before rejecting an oversized message.
    rights: [i32; 4],
}
extern "C" {
    fn recvmsg(fd: i32, msg: *mut Msg, flags: i32) -> isize;
    fn sendmsg(fd: i32, msg: *const Msg, flags: i32) -> isize;
    fn memfd_create(name: *const u8, flags: u32) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn fstatfs(fd: i32, stat: *mut [i64; 15]) -> i32;
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut u8;
    fn munmap(addr: *mut u8, len: usize) -> i32;
}

/// A read-only view of exactly one immutable RGB payload.
pub struct Mapping {
    ptr: *mut u8,
    len: usize,
}

impl Mapping {
    pub fn new(file: &File, len: usize) -> Result<Self, u32> {
        if !immutable(file) {
            return Err(2);
        }
        Self::map(file, len, 1, 2)
    }

    fn map(file: &File, len: usize, prot: i32, flags: i32) -> Result<Self, u32> {
        if len == 0 || len > isize::MAX as usize {
            return Err(2);
        }
        let meta = file.metadata().map_err(|_| 2u32)?;
        if !meta.is_file() || meta.len() != len as u64 {
            return Err(2);
        }
        let fd = file.as_raw_fd();
        // Linux x86-64 statfs is 120 bytes, starting with f_type.
        // Only ordinary shmem: sparse hugetlb files may fault with SIGBUS.
        let mut stat = [0i64; 15];
        if unsafe { fstatfs(fd, &mut stat) } != 0 || stat[0] != 0x01021994 {
            return Err(2);
        }
        let ptr = unsafe { mmap(std::ptr::null_mut(), len, prot, flags, fd, 0) };
        if ptr as isize == -1 {
            return Err(if io::Error::last_os_error().raw_os_error() == Some(12) {
                3
            } else {
                2
            });
        }
        let view = Self { ptr, len };
        if ptr.is_null() {
            return Err(3);
        }
        Ok(view)
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: seals prevent writes and truncation. The mapping owns its
        // kernel reference independently of the fd and outlives this borrow.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: only this owner unmaps the original extent.
        unsafe { munmap(self.ptr, self.len) };
    }
}

const FIXED: i32 = 1 | 2 | 4 | 16; // SEAL, SHRINK, GROW, FUTURE_WRITE
pub struct Producer(Mapping);
pub struct Consumer(Mapping);

impl Producer {
    pub fn create(data: &[u8]) -> io::Result<(Self, File)> {
        let file = populated(data)?;
        // Establish the single writer before preventing new writable mappings.
        let map = Mapping::map(&file, data.len(), 3, 1).map_err(|_| io::ErrorKind::Other)?;
        if unsafe { fcntl(file.as_raw_fd(), 1033, FIXED) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((Self(map), file))
    }

    pub fn update(&mut self, data: &[u8]) -> bool {
        if data.len() != self.0.len {
            return false;
        }
        // SAFETY: private handle to our writable mapping, exact size.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.0.ptr, data.len()) };
        true
    }
}

impl Consumer {
    pub fn words(&self, len: usize) -> Result<impl Iterator<Item = u32> + '_, u32> {
        if len != self.0.len || len % 4 != 0 {
            return Err(2);
        }
        // mmap starts at a page boundary. Every load is aligned, in range
        // and used only for color data, even if the producer races us.
        Ok((0..len)
            .step_by(4)
            .map(move |i| unsafe { u32::from_le(self.0.ptr.add(i).cast::<u32>().read_volatile()) }))
    }

    pub fn bind(file: &File, len: usize) -> Result<Self, u32> {
        let bits = unsafe { fcntl(file.as_raw_fd(), 1034) };
        if bits < 0 || bits & FIXED != FIXED {
            return Err(2);
        }
        Mapping::map(file, len, 1, 1).map(Self)
    }

    pub fn pixels(&self, len: usize) -> Result<impl Iterator<Item = u32> + '_, u32> {
        if len != self.0.len || len % 3 != 0 {
            return Err(2);
        }
        // Never borrow client-mutable storage as a Rust slice. Only colors
        // come from the mapping, never dimensions, offsets or control data.
        Ok((0..len).step_by(3).map(move |i| unsafe {
            let p = self.0.ptr.add(i);
            u32::from_be_bytes([
                0,
                p.read_volatile(),
                p.add(1).read_volatile(),
                p.add(2).read_volatile(),
            ])
        }))
    }
}

const SEALS: i32 = 2 | 4 | 8; // SHRINK, GROW, WRITE
pub fn seal(bytes: &[u8]) -> io::Result<File> {
    let file = populated(bytes)?;
    if unsafe { fcntl(file.as_raw_fd(), 1033, SEALS | 1) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

fn populated(bytes: &[u8]) -> io::Result<File> {
    // SAFETY: terminated name, CLOEXEC | ALLOW_SEALING; own the new fd.
    let fd = unsafe { memfd_create(b"x12-rgb\0".as_ptr(), 3) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(bytes)?;
    Ok(file)
}

pub fn immutable(file: &File) -> bool {
    // F_GET_SEALS takes no third argument. Check before inspecting length.
    let bits = unsafe { fcntl(file.as_raw_fd(), 1034) };
    bits >= 0 && bits & SEALS == SEALS
}

// One byte ties SCM_RIGHTS to exactly one frame, even with queued requests.
fn transfer(
    sock: &UnixStream,
    byte: &mut u8,
    control: &mut Control,
    send: bool,
) -> io::Result<Option<[Option<File>; 3]>> {
    let mut iov = Iovec { base: byte, len: 1 };
    loop {
        let mut msg = Msg {
            name: std::ptr::null_mut(),
            namelen: 0,
            iov: &mut iov,
            count: 1,
            control,
            space: if send {
                (control.len + 7) & !7
            } else {
                size_of::<Control>()
            },
            flags: 0,
        };
        // SAFETY: all buffers are live and sized for the synchronous syscall.
        let n = unsafe {
            if send {
                sendmsg(sock.as_raw_fd(), &msg, 0x4000)
            }
            // MSG_NOSIGNAL
            else {
                recvmsg(sock.as_raw_fd(), &mut msg, 0x40000000)
            } // MSG_CMSG_CLOEXEC
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        let mut received = [None, None, None];
        if !send {
            // Space for only one cmsghdr. Linux closes truncated excess rights.
            if msg.space >= 20 && control.level == 1 && control.kind == 1 {
                // SAFETY: each complete SCM_RIGHTS entry is a newly installed fd.
                let count = control.len.min(msg.space).saturating_sub(16) / 4;
                for (index, &fd) in control.rights[..count].iter().enumerate() {
                    let file = unsafe { File::from_raw_fd(fd) };
                    if let Some(slot) = received.get_mut(index) {
                        *slot = Some(file);
                    }
                }
            }
            if msg.flags & 8 != 0
                || (msg.space != 0
                    && (received[0].is_none() || !matches!(control.len, 20 | 24 | 28)))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        return Ok((n == 1).then_some(received));
    }
}

pub fn send(socket: &UnixStream, frame: &super::Frame, file: &File) -> io::Result<()> {
    send_with_fence(socket, frame, file, None)
}

pub fn send_with_fence(
    socket: &UnixStream,
    frame: &super::Frame,
    file: &File,
    fence: Option<&File>,
) -> io::Result<()> {
    send_with_fences(socket, frame, file, fence, None)
}

fn rights(file: &File, fence: Option<&File>, release: Option<&File>) -> io::Result<Control> {
    Ok(Control {
        len: match (fence, release) {
            (None, None) => 20,
            (Some(_), None) => 24,
            (Some(_), Some(_)) => 28,
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        },
        level: 1,
        kind: 1,
        rights: [
            file.as_raw_fd(),
            fence.map_or(0, AsRawFd::as_raw_fd),
            release.map_or(0, AsRawFd::as_raw_fd),
            0,
        ],
    })
}

pub fn send_with_fences(
    mut socket: &UnixStream,
    frame: &super::Frame,
    file: &File,
    fence: Option<&File>,
    release: Option<&File>,
) -> io::Result<()> {
    let mut bytes = Vec::new();
    frame.write(&mut bytes)?;
    let mut control = rights(file, fence, release)?;
    transfer(socket, &mut bytes[0], &mut control, true)?.ok_or(io::ErrorKind::WriteZero)?;
    socket.write_all(&bytes[1..])
}

pub fn receive(socket: &UnixStream) -> io::Result<Option<(super::Frame, Option<File>)>> {
    let Some((frame, file, fence)) = receive_with_fence(socket)? else {
        return Ok(None);
    };
    if fence.is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some((frame, file)))
}

pub fn receive_with_fence(
    socket: &UnixStream,
) -> io::Result<Option<(super::Frame, Option<File>, Option<File>)>> {
    let Some((frame, file, fence, extra)) = receive_with_fences(socket)? else {
        return Ok(None);
    };
    if extra.is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some((frame, file, fence)))
}

pub fn receive_with_fences(
    socket: &UnixStream,
) -> io::Result<Option<(super::Frame, Option<File>, Option<File>, Option<File>)>> {
    use std::io::Read;
    let mut byte = [0];
    let Some([file, fence, extra]) =
        transfer(socket, &mut byte[0], &mut Control::default(), false)?
    else {
        return Ok(None);
    };
    Ok(super::Frame::read(byte.as_slice().chain(socket))?.map(|frame| (frame, file, fence, extra)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_rights_stay_with_their_first_byte() {
        let (tx, rx) = UnixStream::pair().unwrap();
        let (dma, acquire, release) = (
            seal(&[1]).unwrap(),
            seal(&[2; 2]).unwrap(),
            seal(&[3; 3]).unwrap(),
        );
        for (mut byte, second, third) in [
            (3, Some(&acquire), Some(&release)),
            (2, Some(&acquire), None),
            (1, None, None),
        ] {
            transfer(
                &tx,
                &mut byte,
                &mut rights(&dma, second, third).unwrap(),
                true,
            )
            .unwrap()
            .unwrap();
        }
        for expected in [3, 2, 1] {
            let mut byte = 0;
            let received = transfer(&rx, &mut byte, &mut Control::default(), false)
                .unwrap()
                .unwrap();
            assert_eq!(byte, expected);
            let sizes: Vec<_> = received
                .into_iter()
                .flatten()
                .map(|fd| fd.metadata().unwrap().len())
                .collect();
            assert_eq!(sizes, (1..=u64::from(expected)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn fourth_descriptor_is_rejected_even_when_it_fits_padding() {
        let (tx, rx) = UnixStream::pair().unwrap();
        let file = File::open("/dev/null").unwrap();
        let mut control = Control {
            len: 32,
            level: 1,
            kind: 1,
            rights: [file.as_raw_fd(); 4],
        };
        transfer(&tx, &mut 1, &mut control, true).unwrap();
        assert_eq!(
            transfer(&rx, &mut 0, &mut Control::default(), false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }
}
