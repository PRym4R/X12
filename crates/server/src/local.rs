use super::{Session, Shared};
use std::{
    collections::HashMap,
    fs::DirBuilder,
    io,
    os::unix::{fs::DirBuilderExt, net::UnixListener},
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const MAX_CLIENTS: usize = 8;
const OUTBOUND_FRAMES: usize = 64;
const APPROVAL_WAIT: Duration = Duration::from_secs(15);

// Linux x86-64 socket ABI. Keep platform constants out of the wire protocol.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn peer(stream: &std::os::unix::net::UnixStream) -> io::Result<(i32, u32, u32)> {
    use std::os::fd::AsRawFd;
    #[repr(C)]
    struct Credentials {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    unsafe extern "C" {
        fn getsockopt(
            fd: i32,
            level: i32,
            name: i32,
            value: *mut Credentials,
            len: *mut u32,
        ) -> i32;
    }
    let mut c = Credentials {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let size = std::mem::size_of::<Credentials>() as u32;
    let mut len = size;
    // SAFETY: SOL_SOCKET / SO_PEERCRED writes at most len bytes to the
    // live repr(C) ucred buffer. The borrowed socket stays open here.
    if unsafe { getsockopt(stream.as_raw_fd(), 1, 17, &mut c, &mut len) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if len != size || c.pid <= 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((c.pid, c.uid, c.gid))
}
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
fn peer(_: &std::os::unix::net::UnixStream) -> io::Result<(i32, u32, u32)> {
    Err(io::ErrorKind::Unsupported.into())
}

struct Pending {
    deadline: Instant,
    grant: mpsc::SyncSender<Arc<()>>,
    registered: mpsc::Receiver<()>,
}
type Requests = Arc<Mutex<Option<HashMap<u32, Pending>>>>;
enum Admission {
    Direct(Arc<()>),
    Await(
        mpsc::Receiver<Arc<()>>,
        Instant,
        Requests,
        mpsc::SyncSender<()>,
    ),
}

pub fn listen(
    dir: &Path,
    display: Shared,
    start: Instant,
    input: bool,
    approval: bool,
    managers: Vec<std::path::PathBuf>,
) -> io::Result<()> {
    let listener = bind(dir)?;
    accept(listener, display, start, input, approval, managers, None)
}

fn bind(dir: &Path) -> io::Result<UnixListener> {
    // Refuse existing directories and never unlink someone else's socket.
    DirBuilder::new().mode(0o700).create(dir)?;
    UnixListener::bind(dir.join("display.sock"))
}

struct Screen {
    repaint: mpsc::SyncSender<(u16, u16, i32)>,
    startup: std::collections::VecDeque<mpsc::Sender<()>>,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn graphical(
    dir: &Path,
    display: Shared,
    start: Instant,
    repaint: mpsc::SyncSender<(u16, u16, i32)>,
    startup: std::collections::VecDeque<mpsc::Sender<()>>,
) -> io::Result<()> {
    let listener = bind(dir)?;
    let screen = Screen { repaint, startup };
    thread::Builder::new().spawn(move || {
        // Only the file-backed compositor test can inject input over stdin.
        #[cfg(test)]
        let input = std::env::var_os("X12_TEST_EGL_DIRECTORY").is_some()
            && std::env::var_os("X12_TEST_EGL_INPUT").is_some();
        #[cfg(not(test))]
        let input = false;
        if let Err(err) = accept(listener, display, start, input, false, vec![], Some(screen)) {
            eprintln!("Display listener stopped: {err}");
        }
    })?;
    Ok(())
}

fn accept(
    listener: UnixListener,
    display: Shared,
    start: Instant,
    input: bool,
    approval: bool,
    managers: Vec<std::path::PathBuf>,
    mut screen: Option<Screen>,
) -> io::Result<()> {
    let (wake, changes) = std::sync::mpsc::sync_channel(1);
    let pending: Requests = Arc::new(Mutex::new(Some(HashMap::new())));
    let slots = Arc::new(());
    if input {
        let requests = pending.clone();
        let capacity = if approval { Some(slots.clone()) } else { None };
        let signal = wake.clone();
        let weak = Arc::downgrade(&display);
        let policy = display.lock().unwrap().controller.clone();
        thread::spawn(move || loop {
            let Some(state) = weak.upgrade() else { break };
            let now = Instant::now();
            state.lock().unwrap().expire_layout_wait(now);
            policy.arrange(&state, true);
            let deadline = state.lock().unwrap().layout_deadline();
            drop(state);
            if let Some(end) = deadline {
                if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) =
                    changes.recv_timeout(end.saturating_duration_since(Instant::now()))
                {
                    break;
                }
            } else if changes.recv().is_err() {
                break;
            }
        });
        let controller = display.lock().unwrap().controller.clone();
        let weak = Arc::downgrade(&display);
        thread::spawn(move || {
            use std::io::BufRead;

            for line in io::stdin().lock().lines().map_while(Result::ok) {
                let Some(state) = weak.upgrade() else { break };
                match line.split_whitespace().collect::<Vec<_>>().as_slice() {
                    [decision, raw] if approval && matches!(*decision, "allow" | "deny") => {
                        let request = raw
                            .parse::<u32>()
                            .ok()
                            .and_then(|id| requests.lock().unwrap().as_mut()?.remove(&id));
                        let Some(request) = request.filter(|r| Instant::now() < r.deadline) else {
                            eprintln!("Unknown request");
                            continue;
                        };
                        let slots = capacity.as_ref().unwrap();
                        if *decision == "deny" {
                            eprintln!("Denied");
                        } else if Arc::strong_count(slots) >= MAX_CLIENTS + 2 {
                            // Listener and operator each own one reference.
                            eprintln!("Display full");
                        } else if request.grant.try_send(slots.clone()).is_ok()
                            && request.registered.recv().is_ok()
                        {
                            eprintln!("Approved");
                        } else {
                            eprintln!("Unknown request");
                        }
                        continue;
                    }
                    ["kick", raw] => {
                        let closed = raw
                            .parse::<u32>()
                            .ok()
                            .is_some_and(|id| state.lock().unwrap().wm.shutdown(id));
                        eprintln!(
                            "{}",
                            if closed {
                                "Disconnect requested"
                            } else {
                                "Unknown session"
                            }
                        );
                        continue;
                    }
                    ["wm", "none"] => controller.detach(&state),
                    ["wm", n] => {
                        let path = match n.parse::<usize>() {
                            Ok(0) => None,
                            Ok(i) if i <= managers.len() => Some(managers[i - 1].as_path()),
                            _ => {
                                eprintln!("WM unavailable");
                                continue;
                            }
                        };
                        if controller.switch(path, &state).is_err() {
                            eprintln!("WM unavailable");
                            continue;
                        }
                    }
                    ["arrange"] => {
                        if !controller.arrange(&state, false) {
                            eprintln!("Layout unavailable");
                            continue;
                        }
                    }
                    ["status"] => {
                        eprintln!(
                            "WM {}",
                            if controller.external() {
                                "external"
                            } else if state.lock().unwrap().wm.unmanaged {
                                "none"
                            } else {
                                "builtin"
                            }
                        );
                        continue;
                    }
                    ["scale", ratio] => {
                        if state.lock().unwrap().change_scale(ratio).is_none() {
                            eprintln!("Invalid scale");
                            continue;
                        }
                    }
                    ["press", x, y] => {
                        if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
                            let (x, y) = state.lock().unwrap().logical_point(x, y);
                            controller.press(&state, x, y);
                        }
                    }
                    ["release"] => state.lock().unwrap().release(),
                    ["move", x, y] => {
                        if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
                            let mut d = state.lock().unwrap();
                            let (x, y) = d.logical_point(x, y);
                            d.pointer_motion(x, y);
                        }
                    }
                    ["wheel", x, y, dx, dy] => {
                        if let (Ok(x), Ok(y), Ok(dx), Ok(dy)) =
                            (x.parse(), y.parse(), dx.parse(), dy.parse())
                        {
                            let d = state.lock().unwrap();
                            let (x, y) = d.logical_point(x, y);
                            d.wheel(x, y, dx, dy);
                        }
                    }
                    ["grow"] => state.lock().unwrap().resize_focus(32, 20),
                    ["shrink"] => state.lock().unwrap().resize_focus(-32, -20),
                    ["key", code, flags] => {
                        if let (Ok(code), Ok(flags)) = (code.parse::<u32>(), flags.parse::<u32>()) {
                            if (1..256).contains(&code) && flags < 32 && flags & 9 != 8 {
                                state
                                    .lock()
                                    .unwrap()
                                    .keyboard(code, flags & 15, flags & 16 != 0);
                            }
                        }
                    }
                    ["space"] => state.lock().unwrap().key(57),
                    _ => continue,
                }
                let _ = signal.try_send(());
                drop(state);
                eprintln!("Input processed");
            }
            requests.lock().unwrap().take();
        });
    }
    eprintln!("Ready");
    let mut ids = (if screen.is_some() { 2 } else { 1 })..=u32::MAX;
    for connection in listener.incoming() {
        let stream = connection?;
        // The listener holds one reference and each admitted session holds one.
        if !approval && Arc::strong_count(&slots) > MAX_CLIENTS {
            continue;
        }
        let Some(id) = ids.next() else {
            return Err(io::Error::other("namespace exhaustion"));
        };
        let admission = if approval {
            let Ok((pid, uid, gid)) = peer(&stream) else {
                continue;
            };
            let (grant, rx) = mpsc::sync_channel(1);
            let (ready, registered) = mpsc::sync_channel(1);
            let deadline = Instant::now() + APPROVAL_WAIT;
            let mut guard = pending.lock().unwrap();
            let Some(queue) = guard.as_mut() else {
                continue;
            };
            if queue.len() >= MAX_CLIENTS {
                continue;
            }
            queue.insert(
                id,
                Pending {
                    deadline,
                    grant,
                    registered,
                },
            );
            drop(guard);
            eprintln!("Pending {id} pid={pid} uid={uid} gid={gid}");
            Admission::Await(rx, deadline, pending.clone(), ready)
        } else {
            Admission::Direct(slots.clone())
        };
        let wake = wake.clone();
        let display = display.clone();
        let repaint = screen.as_ref().map(|s| s.repaint.clone());
        let startup = screen.as_mut().and_then(|s| s.startup.pop_front());
        thread::Builder::new().spawn(move || {
            let (token, ready) = match admission {
                Admission::Direct(slot) => (slot, None),
                Admission::Await(rx, deadline, queue, ready) => {
                    let decision =
                        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
                    if let Some(q) = queue.lock().unwrap().as_mut() {
                        q.remove(&id);
                    }
                    let Ok(slot) = decision else { return };
                    (slot, Some(ready))
                }
            };
            // Keep one admission token until both halves exit, even on half-close.
            let slot = Arc::new(token);
            let session = Session { id, display };
            let run = || -> io::Result<()> {
                stream.set_write_timeout(Some(Duration::from_secs(5)))?;
                if !input && repaint.is_none() {
                    return super::serve_transport(
                        &stream,
                        &stream,
                        session,
                        start,
                        None,
                        Some(&stream),
                    );
                }
                let writer = stream.try_clone()?;
                let (outgoing, frames) = std::sync::mpsc::sync_channel(OUTBOUND_FRAMES);
                let shutdown = stream.try_clone()?;
                session
                    .display
                    .lock()
                    .unwrap()
                    .wm
                    .attach_socket(id, shutdown, outgoing.clone());
                if let Some(ready) = ready {
                    let _ = ready.send(());
                }
                let writer_slot = slot.clone();
                thread::Builder::new().spawn(move || {
                    let _slot = writer_slot;
                    if super::write_frames(&writer, frames, start, startup).is_err() {
                        let _ = writer.shutdown(std::net::Shutdown::Both);
                    }
                })?;
                super::serve_transport(
                    &stream,
                    io::sink(),
                    session,
                    start,
                    Some(super::InputPort {
                        outgoing,
                        repaint: repaint.clone(),
                        layout: input.then(|| wake.clone()),
                    }),
                    Some(&stream),
                )
            };
            let result = run();
            if let Some(tx) = repaint {
                let _ = tx.send((u16::MAX, 0, 0));
            }
            drop(slot);
            let _ = wake.try_send(());
            if let Err(err) = result {
                eprintln!("Session {id}: {err}");
            }
        })?;
    }
    Ok(())
}
