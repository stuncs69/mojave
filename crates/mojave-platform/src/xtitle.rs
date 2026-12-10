use std::ffi::{c_char, c_int, c_void};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::{mem, ptr, slice};

const WM_NAME: u32 = 39;
const MAX_LONGS: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy)]
struct Cookie {
    sequence: u32,
}

#[repr(C)]
struct InternAtomReply {
    response_type: u8,
    pad: u8,
    sequence: u16,
    length: u32,
    atom: u32,
}

type Conn = *mut c_void;
type Error = *mut *mut c_void;

struct Lib {
    connect: unsafe extern "C" fn(*const c_char, *mut c_int) -> Conn,
    has_error: unsafe extern "C" fn(Conn) -> c_int,
    disconnect: unsafe extern "C" fn(Conn),
    intern_atom: unsafe extern "C" fn(Conn, u8, u16, *const c_char) -> Cookie,
    intern_atom_reply: unsafe extern "C" fn(Conn, Cookie, Error) -> *mut InternAtomReply,
    get_property: unsafe extern "C" fn(Conn, u8, u32, u32, u32, u32, u32) -> Cookie,
    get_property_reply: unsafe extern "C" fn(Conn, Cookie, Error) -> *mut c_void,
    get_property_value: unsafe extern "C" fn(*const c_void) -> *const c_void,
    get_property_value_length: unsafe extern "C" fn(*const c_void) -> c_int,
}

struct Connection {
    conn: Conn,
    net_wm_name: u32,
}

unsafe impl Send for Connection {}

static LIB: LazyLock<Option<Lib>> = LazyLock::new(|| unsafe { Lib::load() });
static CONNECTION: Mutex<Option<Connection>> = Mutex::new(None);

unsafe fn symbol<T>(handle: *mut c_void, name: &std::ffi::CStr) -> Option<T> {
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
    (!ptr.is_null()).then(|| unsafe { mem::transmute_copy(&ptr) })
}

impl Lib {
    unsafe fn load() -> Option<Lib> {
        let h = unsafe { libc::dlopen(c"libxcb.so.1".as_ptr(), libc::RTLD_NOW) };
        if h.is_null() {
            return None;
        }
        unsafe {
            Some(Lib {
                connect: symbol(h, c"xcb_connect")?,
                has_error: symbol(h, c"xcb_connection_has_error")?,
                disconnect: symbol(h, c"xcb_disconnect")?,
                intern_atom: symbol(h, c"xcb_intern_atom")?,
                intern_atom_reply: symbol(h, c"xcb_intern_atom_reply")?,
                get_property: symbol(h, c"xcb_get_property")?,
                get_property_reply: symbol(h, c"xcb_get_property_reply")?,
                get_property_value: symbol(h, c"xcb_get_property_value")?,
                get_property_value_length: symbol(h, c"xcb_get_property_value_length")?,
            })
        }
    }

    unsafe fn open(&self) -> Option<Connection> {
        let conn = unsafe { (self.connect)(ptr::null(), ptr::null_mut()) };
        if conn.is_null() {
            return None;
        }
        if unsafe { (self.has_error)(conn) } != 0 {
            unsafe { (self.disconnect)(conn) };
            return None;
        }
        let name = c"_NET_WM_NAME";
        let cookie = unsafe { (self.intern_atom)(conn, 0, name.count_bytes() as u16, name.as_ptr()) };
        let reply = unsafe { (self.intern_atom_reply)(conn, cookie, ptr::null_mut()) };
        let net_wm_name = if reply.is_null() {
            0
        } else {
            let atom = unsafe { (*reply).atom };
            unsafe { libc::free(reply.cast()) };
            atom
        };
        Some(Connection { conn, net_wm_name })
    }

    unsafe fn text(&self, conn: Conn, cookie: Cookie) -> Option<String> {
        let mut error = ptr::null_mut();
        let reply = unsafe { (self.get_property_reply)(conn, cookie, &mut error) };
        if !error.is_null() {
            unsafe { libc::free(error) };
        }
        if reply.is_null() {
            return None;
        }
        let len = unsafe { (self.get_property_value_length)(reply) }.max(0) as usize;
        let data = unsafe { (self.get_property_value)(reply) }.cast::<u8>();
        let bytes = if len == 0 || data.is_null() { &[][..] } else { unsafe { slice::from_raw_parts(data, len) } };
        let text = decode(bytes);
        unsafe { libc::free(reply) };
        Some(text)
    }
}

fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

pub fn titles(ids: &[u64]) -> Vec<Option<String>> {
    let none = || vec![None; ids.len()];
    let Some(lib) = LIB.as_ref() else { return none() };
    let mut guard = CONNECTION.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.as_ref().is_none_or(|c| unsafe { (lib.has_error)(c.conn) } != 0) {
        if let Some(old) = guard.take() {
            unsafe { (lib.disconnect)(old.conn) };
        }
        *guard = unsafe { lib.open() };
    }
    let Some(c) = guard.as_ref() else { return none() };
    let cookies: Vec<[Cookie; 2]> = ids
        .iter()
        .map(|&id| {
            [c.net_wm_name, WM_NAME]
                .map(|atom| unsafe { (lib.get_property)(c.conn, 0, id as u32, atom, 0, 0, MAX_LONGS) })
        })
        .collect();
    cookies
        .into_iter()
        .map(|pair| {
            let [modern, legacy] = pair.map(|cookie| unsafe { lib.text(c.conn, cookie) }.filter(|t| !t.is_empty()));
            modern.or(legacy)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf8_and_latin1() {
        assert_eq!(decode("Café — Firefox".as_bytes()), "Café — Firefox");
        assert_eq!(decode(b"Caf\xe9\0"), "Café");
        assert_eq!(decode(b""), "");
    }
}
