use crate::Shared;
use std::{
    io::{self, Read, Write},
    os::fd::OwnedFd,
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_millis(250);
struct Manager {
    child: Child,
    link: UnixStream,
    seq: u32,
    placement: bool,
    titles: bool,
    layouts: bool,
    automatic: bool,
    previous: Vec<u64>,
}
impl Drop for Manager {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Manager {
    fn start(path: &Path) -> io::Result<Self> {
        let (link, peer) = UnixStream::pair()?;
        link.set_write_timeout(Some(WAIT))?;
        let child = Command::new(path)
            .stdin(Stdio::from(OwnedFd::from(peer.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(peer)))
            .spawn()?;
        let mut wm = Self {
            child,
            link,
            seq: 0,
            placement: false,
            titles: false,
            layouts: false,
            automatic: false,
            previous: vec![],
        };
        let mut hello = [0; 4];
        wm.receive(&mut hello, Duration::from_secs(2))?;
        wm.titles = &hello == b"XWM3";
        wm.automatic = &hello == b"XWM5";
        wm.layouts = wm.automatic || &hello == b"XWM4";
        wm.placement = wm.layouts || wm.titles || &hello == b"XWM2";
        if !wm.placement && &hello != b"XWM1" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(wm)
    }
    fn receive(&mut self, mut buf: &mut [u8], timeout: Duration) -> io::Result<()> {
        let deadline = Instant::now() + timeout;
        while !buf.is_empty() {
            let left = deadline
                .checked_duration_since(Instant::now())
                .ok_or(io::ErrorKind::TimedOut)?;
            self.link.set_read_timeout(Some(left))?;
            let n = self.link.read(buf)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            buf = &mut buf[n..];
        }
        Ok(())
    }
    fn request(&mut self, fields: [u32; 11], op: u32) -> io::Result<()> {
        self.seq = self.seq.wrapping_add(1);
        let data: Vec<_> = self
            .placement
            .then_some(op)
            .into_iter()
            .chain(std::iter::once(self.seq))
            .chain(fields)
            .flat_map(u32::to_be_bytes)
            .collect();
        self.link.write_all(&data)
    }
    fn layout(&mut self, ids: &[u64], size: crate::display::Size) -> io::Result<Vec<[u32; 4]>> {
        let n = ids.len();
        self.request(
            [n as u32, 0, 0, 0, 0, 0, 0, 0, 0, size.width, size.height],
            if self.automatic { 6 } else { 5 },
        )?;
        if self.automatic {
            let data: Vec<_> = ids.iter().flat_map(|id| id.to_be_bytes()).collect();
            self.link.write_all(&data)?;
        }
        let mut bytes = vec![0; 4 + n * 16];
        self.receive(&mut bytes, WAIT)?;
        let mut words = bytes
            .chunks_exact(4)
            .map(|v| u32::from_be_bytes(v.try_into().unwrap()));
        if words.next() != Some(self.seq) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((0..n)
            .map(|_| std::array::from_fn(|_| words.next().unwrap()))
            .collect())
    }
    fn exchange(&mut self, fields: [u32; 11], op: u32) -> io::Result<[u32; 3]> {
        self.request(fields, op)?;
        let mut reply = [0; 16];
        self.receive(&mut reply, WAIT)?;
        let mut words = reply
            .chunks_exact(4)
            .map(|w| u32::from_be_bytes(w.try_into().unwrap()));
        let seq = words.next().unwrap();
        let action = std::array::from_fn(|_| words.next().unwrap());
        if seq != self.seq {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(action)
    }
}

use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct Controller(Arc<Mutex<Option<Manager>>>);
impl Controller {
    pub fn detach(&self, state: &Shared) {
        let mut current = self.0.lock().unwrap();
        *current = None;
        state.lock().unwrap().detach_policy();
    }
    pub fn switch(&self, path: Option<&Path>, state: &Shared) -> io::Result<()> {
        let next = path.map(Manager::start).transpose()?;
        let mut current = self.0.lock().unwrap();
        *current = next;
        let mut d = state.lock().unwrap();
        d.cancel_drag();
        d.wm.unmanaged = false;
        Ok(())
    }
    pub fn external(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
    pub fn arrange(&self, state: &Shared, automatic: bool) -> bool {
        let mut current = self.0.lock().unwrap();
        let Some(manager) = current
            .as_mut()
            .filter(|m| m.layouts && (!automatic || m.automatic))
        else {
            return false;
        };
        let Some(ids) = state.lock().unwrap().layout_targets() else {
            return false;
        };
        if (automatic && manager.previous == ids) || (ids.is_empty() && !manager.automatic) {
            return true;
        }
        let size = state.lock().unwrap().size;
        match manager.layout(&ids, size) {
            Ok(rects) => {
                let ok = state.lock().unwrap().apply_layout(&ids, &rects);
                if ok {
                    manager.previous = ids;
                }
                ok
            }
            Err(_) => {
                *current = None;
                false
            }
        }
    }
    pub fn press(&self, state: &Shared, x: u32, y: u32) {
        let mut current = self.0.lock().unwrap();
        let titles = current.as_ref().is_some_and(|m| m.titles);
        let (hit, op, geometry) = {
            let mut d = state.lock().unwrap();
            if d.wm.unmanaged {
                let hit = d.hit(x, y);
                let action = hit
                    .map(|h| [1, h.fields[2], h.fields[3]])
                    .unwrap_or_default();
                d.apply_press(x, y, hit, action);
                return;
            }
            let handled = if titles {
                d.shelf_press(x, y)
            } else {
                d.control_press(x, y)
            };
            if handled {
                return;
            }
            let hit = d.hit(x, y);
            let op = if titles {
                hit.map(|h| d.title_op(h)).unwrap_or(1)
            } else {
                1
            };
            (hit, op, d.wm.geometry)
        };
        let mut action = hit.map(|h| h.default_action(geometry)).unwrap_or_default();
        if let (Some(h), Some(manager)) = (hit.filter(|h| !h.clipped()), current.as_mut()) {
            let reply = manager.exchange(h.fields, op);
            let mut d = state.lock().unwrap();
            // A reply is scoped to the original generation and title permissions.
            if d.hit(x, y) != Some(h) || (titles && d.title_op(h) != op) {
                if reply.is_err() {
                    *current = None;
                }
                return;
            }
            match reply {
                Ok([code @ 8..=10, 0, 0]) if matches!((op, code), (3, 8 | 9) | (4, 8..=10)) => {
                    d.apply_control(h, code - 8);
                    return;
                }
                Ok(a) if h.valid(a) => action = a,
                _ => {
                    *current = None;
                    if titles && d.control_press(x, y) {
                        return;
                    }
                }
            }
            d.apply_press(x, y, hit, action);
            return;
        }
        state.lock().unwrap().apply_press(x, y, hit, action);
    }

    pub fn create(state: &Shared, owner: u32, [id, x, y, w, h]: [u32; 5]) -> Result<Vec<u32>, u32> {
        let controller = {
            let d = state.lock().unwrap();
            d.check_create(owner, id, x, y, w, h)?;
            d.controller.clone()
        };
        // Serialize policy changes, but never hold the display lock during IPC.
        let mut current = controller.0.lock().unwrap();
        let mut position = (x, y);
        if let Some(wm) = current.as_mut().filter(|wm| wm.placement) {
            let size = state.lock().unwrap().size;
            match wm.exchange([owner, id, x, y, w, h, 0, 0, 0, size.width, size.height], 2) {
                Ok([0, left, top]) if size.fits(left, top, w, h) => position = (left, top),
                _ => *current = None,
            }
        }
        state
            .lock()
            .unwrap()
            .execute(owner, 7, &[id, position.0, position.1, w, h], None)
    }
}
