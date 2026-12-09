use std::ffi::{CStr, c_char, c_int, c_ulong, c_void};
use std::mem;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

#[allow(dead_code)]
#[repr(C)]
struct ScreenSaverInfo {
    window: c_ulong,
    state: c_int,
    kind: c_int,
    til_or_since: c_ulong,
    idle: c_ulong,
    event_mask: c_ulong,
}

type OpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type DefaultRootWindow = unsafe extern "C" fn(*mut c_void) -> c_ulong;
type AllocInfo = unsafe extern "C" fn() -> *mut ScreenSaverInfo;
type QueryInfo = unsafe extern "C" fn(*mut c_void, c_ulong, *mut ScreenSaverInfo) -> c_int;

struct Connection {
    display: *mut c_void,
    root: c_ulong,
    info: *mut ScreenSaverInfo,
    query: QueryInfo,
}

unsafe impl Send for Connection {}

static CONNECTION: LazyLock<Option<Mutex<Connection>>> = LazyLock::new(|| connect().map(Mutex::new));

unsafe fn library(name: &CStr) -> Option<*mut c_void> {
    let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) };
    (!handle.is_null()).then_some(handle)
}

unsafe fn symbol<T>(handle: *mut c_void, name: &CStr) -> Option<T> {
    debug_assert_eq!(mem::size_of::<T>(), mem::size_of::<*mut c_void>());
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
    (!ptr.is_null()).then(|| unsafe { mem::transmute_copy(&ptr) })
}

fn connect() -> Option<Connection> {
    unsafe {
        let x11 = library(c"libX11.so.6")?;
        let xss = library(c"libXss.so.1")?;
        let open: OpenDisplay = symbol(x11, c"XOpenDisplay")?;
        let root_window: DefaultRootWindow = symbol(x11, c"XDefaultRootWindow")?;
        let alloc: AllocInfo = symbol(xss, c"XScreenSaverAllocInfo")?;
        let query: QueryInfo = symbol(xss, c"XScreenSaverQueryInfo")?;
        let display = open(std::ptr::null());
        if display.is_null() {
            return None;
        }
        let info = alloc();
        if info.is_null() {
            return None;
        }
        Some(Connection { display, root: root_window(display), info, query })
    }
}

pub fn idle_time() -> Option<Duration> {
    let connection = CONNECTION.as_ref()?;
    let c = connection.lock().unwrap_or_else(|e| e.into_inner());
    let ok = unsafe { (c.query)(c.display, c.root, c.info) } != 0;
    ok.then(|| Duration::from_millis(unsafe { (*c.info).idle }))
}
