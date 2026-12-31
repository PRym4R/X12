use super::{io, Client, Event, Surface};
use std::{
    ffi::{c_char, CStr},
    ptr,
};

#[no_mangle]
pub unsafe extern "C" fn x12_set_clipboard(c: *mut Client, text: *const c_char) -> i32 {
    if c.is_null() || text.is_null() {
        return -1;
    }
    match CStr::from_ptr(text).to_str() {
        Ok(s) => (*c).set_clipboard(s).err().unwrap_or(0),
        Err(_) => 2,
    }
}

#[no_mangle]
pub unsafe extern "C" fn x12_get_clipboard(
    c: *mut Client,
    out: *mut c_char,
    capacity: usize,
) -> i32 {
    if c.is_null() || out.is_null() || capacity == 0 {
        return -1;
    }
    *out = 0;
    match (*c).clipboard() {
        Ok(s) if s.len() < capacity => {
            ptr::copy_nonoverlapping(s.as_ptr(), out.cast(), s.len());
            *out.add(s.len()) = 0;
            0
        }
        Ok(_) => 3,
        Err(code) => code,
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_import_dma_system(
    c: *mut Client,
    image: u32,
    format: u32,
    fd: i32,
    offset: u64,
    stride: u64,
    modifier: u64,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    (*c).import_dma_system(image, format, &file, offset, stride, modifier)
        .err()
        .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
unsafe fn duplicate_fd(fd: i32) -> Result<std::fs::File, ()> {
    use std::os::fd::FromRawFd;
    extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    let copy = fcntl(fd, 1030, 0); // F_DUPFD_CLOEXEC
    if copy < 0 {
        return Err(());
    }
    Ok(std::fs::File::from_raw_fd(copy))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_flip(
    c: *mut Client,
    window: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    (*c).prime_flip(window, &file, width, height, pitch)
        .err()
        .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_tracked(
    c: *mut Client,
    window: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
    cookie: u32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    (*c).prime_tracked(window, &file, width, height, pitch, cookie)
        .err()
        .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_async(
    c: *mut Client,
    window: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
    cookie: u32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    (*c).prime_async(window, &file, width, height, pitch, cookie)
        .err()
        .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_present_auto(
    c: *mut Client,
    window: u32,
    image: u32,
    fd: i32,
    pitch: u32,
    cookie: u32,
    direct: *mut u32,
) -> i32 {
    if c.is_null() || direct.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    match (*c).present_auto(window, image, &file, pitch, cookie) {
        Ok(value) => {
            *direct = u32::from(value);
            0
        }
        Err(code) => code,
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_acquire(
    c: *mut Client,
    window: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
    cookie: u32,
    acquire_fd: i32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    let Ok(fence) = duplicate_fd(acquire_fd) else {
        return 2;
    };
    (*c).prime_acquire(window, &file, width, height, pitch, cookie, &fence)
        .err()
        .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_syncobj(
    c: *mut Client,
    window: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
    cookie: u32,
    release_fd: i32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    let Ok(release) = duplicate_fd(release_fd) else {
        return 2;
    };
    (*c).prime_syncobj(window, &file, width, height, pitch, cookie, &release)
        .err()
        .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_fenced(
    c: *mut Client,
    window: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
    cookie: u32,
    acquire_fd: i32,
    release_fd: i32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    let Ok(acquire) = duplicate_fd(acquire_fd) else {
        return 2;
    };
    let Ok(release) = duplicate_fd(release_fd) else {
        return 2;
    };
    (*c).prime_fenced(
        window, &file, width, height, pitch, cookie, &acquire, &release,
    )
    .err()
    .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_end(c: *mut Client, window: u32) -> i32 {
    if c.is_null() {
        return -1;
    }
    (*c).prime_end(window).err().unwrap_or(0)
}

fn handle(result: Result<Client, i32>) -> *mut Client {
    result.map_or(ptr::null_mut(), |c| Box::into_raw(Box::new(c)))
}

#[no_mangle]
pub unsafe extern "C" fn x12_prepare_surface(
    c: *mut Client,
    image: u32,
    width: u32,
    height: u32,
    num: u32,
    den: u32,
    out: *mut Surface,
) -> i32 {
    if c.is_null() || out.is_null() {
        return -1;
    }
    match (*c).prepare_surface(image, width, height, num, den) {
        Ok(s) => {
            out.write(s);
            0
        }
        Err(code) => code,
    }
}

#[no_mangle]
pub unsafe extern "C" fn x12_present_surface(
    c: *mut Client,
    window: u32,
    s: *const Surface,
) -> i32 {
    if c.is_null() || s.is_null() {
        return -1;
    }
    (*c).present_surface(window, *s).err().unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn x12_stdio() -> *mut Client {
    handle(Client::open(io::stdin(), io::stdout()))
}

#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn x12_connect(path: *const c_char) -> *mut Client {
    connect_path(path, None)
}
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn x12_connect_v02(
    path: *const c_char,
    required: u32,
    optional: u32,
    enabled: *mut u32,
) -> *mut Client {
    if enabled.is_null() {
        return ptr::null_mut();
    }
    let c = connect_path(path, Some((required, optional)));
    if let Some(client) = c.as_ref() {
        enabled.write(client.capabilities().unwrap());
    }
    c
}
#[cfg(unix)]
unsafe fn connect_path(path: *const c_char, offer: Option<(u32, u32)>) -> *mut Client {
    use std::{
        ffi::OsStr,
        os::unix::{ffi::OsStrExt, net::UnixStream},
    };
    if path.is_null() {
        return ptr::null_mut();
    }
    let path = OsStr::from_bytes(CStr::from_ptr(path).to_bytes());
    let Ok(s) = UnixStream::connect(path) else {
        return ptr::null_mut();
    };
    handle(Client::open_unix(s, offer))
}

#[no_mangle]
pub unsafe extern "C" fn x12_close(c: *mut Client) {
    if !c.is_null() {
        drop(Box::from_raw(c))
    }
}

macro_rules! operation {
 ($name:ident,$symbol:ident,$op:literal $(,$arg:ident)*)=>{
 impl Client{
 pub fn $name(&mut self,$($arg:u32),*)->Result<(),i32>{
 self.call($op,&[$($arg),*],0).map(|_|())
 }
 }
 #[no_mangle]
 pub unsafe extern "C" fn $symbol(c:*mut Client,$($arg:u32),*)->i32{
 match c.as_mut(){Some(c)=>c.$name($($arg),*).err().unwrap_or(0),None=>-1}
 }
 }
}
operation!(sync, x12_sync, 1);
operation!(create_image, x12_create_image, 2, id, w, h);
operation!(fill, x12_fill, 3, id, x, y, w, h, rgb);
operation!(destroy_image, x12_destroy_image, 5, id);
impl Client {
    pub fn create_window_at(&mut self, id: u32, x: i32, y: i32, w: u32, h: u32) -> Result<(), i32> {
        if self.capabilities().is_none() {
            return Err(1);
        }
        self.call(7, &[id, x as u32, y as u32, w, h], 0).map(|_| ())
    }
}
#[no_mangle]
pub unsafe extern "C" fn x12_create_window_at(
    c: *mut Client,
    id: u32,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> i32 {
    match c.as_mut() {
        Some(c) => c.create_window_at(id, x, y, w, h).err().unwrap_or(0),
        None => -1,
    }
}
operation!(create_window, x12_create_window, 7, id, x, y, w, h);
operation!(present, x12_present, 8, window, image);
operation!(destroy_window, x12_destroy_window, 9, id);

#[no_mangle]
pub unsafe extern "C" fn x12_get_display(c: *mut Client, out: *mut [u32; 4]) -> i32 {
    if c.is_null() || out.is_null() {
        return -1;
    }
    match (*c).display_info() {
        Ok(info) => {
            out.write(info);
            0
        }
        Err(code) => code,
    }
}

#[no_mangle]
pub unsafe extern "C" fn x12_read_pixel(
    c: *mut Client,
    id: u32,
    x: u32,
    y: u32,
    out: *mut u32,
) -> i32 {
    if c.is_null() || out.is_null() {
        return -1;
    }
    match (*c).read_pixel(id, x, y) {
        Ok(v) => {
            out.write(v);
            0
        }
        Err(e) => e,
    }
}
#[no_mangle]
pub unsafe extern "C" fn x12_event_text(c: *const Client, length: *mut usize) -> *const u8 {
    if c.is_null() || length.is_null() {
        return ptr::null();
    }
    let text = (*c).event_text();
    length.write(text.len());
    text.as_ptr()
}

#[no_mangle]
pub unsafe extern "C" fn x12_next_event(c: *mut Client, out: *mut Event) -> i32 {
    if c.is_null() || out.is_null() {
        return -1;
    }
    match (*c).next_event() {
        Ok(v) => {
            out.write(v);
            0
        }
        Err(e) => e,
    }
}
operation!(subscribe, x12_subscribe, 11, window, mask);
operation!(select_input, x12_select_input, 11, window, mask, title_rows);

#[no_mangle]
pub unsafe extern "C" fn x12_upload_rgb(
    c: *mut Client,
    id: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    pixels: *const u8,
    len: usize,
) -> i32 {
    let Some(client) = c.as_mut() else { return -1 };
    if pixels.is_null() {
        return -1;
    }
    if len > isize::MAX as usize
        || (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(3))
            != Some(len)
    {
        return 2;
    }
    client
        .upload_rgb(id, x, y, w, h, std::slice::from_raw_parts(pixels, len))
        .err()
        .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn x12_upload32(
    c: *mut Client,
    id: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    format: u32,
    stride: usize,
    pixels: *const u8,
    len: usize,
) -> i32 {
    let Some(client) = c.as_mut() else { return -1 };
    if pixels.is_null() {
        return -1;
    }
    if len > isize::MAX as usize {
        return 2;
    }
    client
        .upload32_raw(id, x, y, w, h, format, stride, pixels, len)
        .err()
        .unwrap_or(0)
}

macro_rules! batch_op {
    ($name:ident,$symbol:ident $(,$arg:ident)*)=>{
        #[no_mangle]
        pub unsafe extern "C" fn $symbol(c:*mut Client,$($arg:u32),*)->i32{
            match c.as_mut(){Some(c)=>c.$name($($arg),*).err().unwrap_or(0),None=>-1}
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn x12_present_damage(
    c: *mut Client,
    window: u32,
    image: u32,
    w: u32,
    h: u32,
    num: u32,
    den: u32,
    rects: *const super::DamageRect,
    count: usize,
    cookie: *const u32,
) -> i32 {
    let Some(client) = c.as_mut() else { return -1 };
    if count == 0 || count > x12_wire::MAX_RECTS {
        return 2;
    }
    if rects.is_null() {
        return -1;
    }
    client
        .present_damage(
            window,
            image,
            cookie.as_ref().copied(),
            [w, h],
            [num, den],
            std::slice::from_raw_parts(rects, count),
        )
        .err()
        .unwrap_or(0)
}
batch_op!(queue_fill, x12_queue_fill, image, x, y, w, h, rgb);
batch_op!(queue_present, x12_queue_present, window, image);
batch_op!(
    present_scaled,
    x12_present_scaled,
    window,
    image,
    w,
    h,
    num,
    den
);
batch_op!(
    queue_present_scaled,
    x12_queue_present_scaled,
    window,
    image,
    cookie,
    w,
    h,
    num,
    den
);
#[no_mangle]
pub unsafe extern "C" fn x12_set_queue_depth(c: *mut Client, requested: u32, out: *mut u32) -> i32 {
    if c.is_null() || out.is_null() {
        return -1;
    }
    match (*c).set_queue_depth(requested) {
        Ok(depth) => {
            out.write(depth);
            0
        }
        Err(e) => e,
    }
}
#[no_mangle]
pub unsafe extern "C" fn x12_get_output(c: *mut Client, out: *mut [u32; 4]) -> i32 {
    if c.is_null() || out.is_null() {
        return -1;
    }
    match (*c).output_info() {
        Ok(v) => {
            out.write(v);
            0
        }
        Err(e) => e,
    }
}
#[no_mangle]
pub unsafe extern "C" fn x12_read_output_pixel(
    c: *mut Client,
    x: u32,
    y: u32,
    out: *mut u32,
) -> i32 {
    if c.is_null() || out.is_null() {
        return -1;
    }
    match (*c).read_output_pixel(x, y) {
        Ok(v) => {
            out.write(v);
            0
        }
        Err(e) => e,
    }
}
batch_op!(
    queue_present_async,
    x12_queue_present_async,
    window,
    image,
    cookie
);
batch_op!(queue_sync, x12_queue_sync);
batch_op!(flush_batch, x12_flush_batch);
batch_op!(next_reply, x12_next_reply);
#[cfg(unix)]
batch_op!(try_flush_batch, x12_try_flush_batch);
#[cfg(unix)]
batch_op!(try_next_reply, x12_try_next_reply);

#[no_mangle]
pub unsafe extern "C" fn x12_queue_rgb(
    c: *mut Client,
    id: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    pixels: *const u8,
    len: usize,
    replies: *mut usize,
) -> i32 {
    let Some(c) = c.as_mut() else { return -1 };
    if pixels.is_null() || replies.is_null() {
        return -1;
    }
    if len > isize::MAX as usize
        || (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(3))
            != Some(len)
    {
        return 2;
    }
    match c.queue_rgb(id, x, y, w, h, std::slice::from_raw_parts(pixels, len)) {
        Ok(n) => {
            replies.write(n);
            0
        }
        Err(code) => code,
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_register(
    c: *mut Client,
    id: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    (*c).prime_register(id, &file, width, height, pitch)
        .err()
        .unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_present(
    c: *mut Client,
    window: u32,
    id: u32,
    cookie: u32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    (*c).prime_present(window, id, cookie).err().unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_prime_forget(c: *mut Client, id: u32) -> i32 {
    if c.is_null() {
        return -1;
    }
    (*c).prime_forget(id).err().unwrap_or(0)
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[no_mangle]
pub unsafe extern "C" fn x12_egl_present(
    c: *mut Client,
    window: u32,
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
) -> i32 {
    if c.is_null() {
        return -1;
    }
    let Ok(file) = duplicate_fd(fd) else { return 2 };
    (*c).egl_present(window, &file, width, height, pitch)
        .err()
        .unwrap_or(0)
}
