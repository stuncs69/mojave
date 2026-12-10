use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;

use mojave_core::greet::AuthMessageType;

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 6;
const PAM_NEW_AUTHTOK_REQD: c_int = 10;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_ESTABLISH_CRED: c_int = 0x1;
const PAM_DELETE_CRED: c_int = 0x2;
const PAM_REFRESH_CRED: c_int = 0x8;
const PAM_CHANGE_EXPIRED_AUTHTOK: c_int = 0x4;
const PAM_USER: c_int = 2;
const PAM_TTY: c_int = 3;

#[repr(C)]
struct PamHandle {
    _private: [u8; 0],
}

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type ConvFn = unsafe extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int;

#[repr(C)]
struct PamConv {
    conv: Option<ConvFn>,
    appdata_ptr: *mut c_void,
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(service: *const c_char, user: *const c_char, conv: *const PamConv, h: *mut *mut PamHandle) -> c_int;
    fn pam_end(h: *mut PamHandle, status: c_int) -> c_int;
    fn pam_authenticate(h: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(h: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_chauthtok(h: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_setcred(h: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_open_session(h: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_close_session(h: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_set_item(h: *mut PamHandle, item: c_int, value: *const c_void) -> c_int;
    fn pam_get_item(h: *const PamHandle, item: c_int, value: *mut *const c_void) -> c_int;
    fn pam_getenvlist(h: *mut PamHandle) -> *mut *mut c_char;
    fn pam_strerror(h: *mut PamHandle, code: c_int) -> *const c_char;
}

pub trait Conversation {
    fn ask(&mut self, kind: AuthMessageType, text: &str) -> Option<String>;
}

pub struct Pam {
    handle: *mut PamHandle,
    _conv: Box<Box<dyn Conversation>>,
    _pam_conv: Box<PamConv>,
    last: c_int,
}

unsafe fn wipe_c(s: *mut c_char) {
    if !s.is_null() {
        unsafe { ptr::write_bytes(s, 0, libc::strlen(s)) };
    }
}

unsafe fn free_responses(out: *mut PamResponse, n: usize) {
    for i in 0..n {
        let r = unsafe { &mut *out.add(i) };
        unsafe {
            wipe_c(r.resp);
            libc::free(r.resp.cast());
        }
    }
    unsafe { libc::free(out.cast()) };
}

unsafe extern "C" fn converse(
    n: c_int,
    msgs: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    data: *mut c_void,
) -> c_int {
    if n <= 0 || msgs.is_null() || resp.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    let n = n as usize;
    let conv = unsafe { &mut *data.cast::<Box<dyn Conversation>>() };
    let out = unsafe { libc::calloc(n, size_of::<PamResponse>()) }.cast::<PamResponse>();
    if out.is_null() {
        return PAM_BUF_ERR;
    }
    for i in 0..n {
        let msg = unsafe { &**msgs.add(i) };
        let text = if msg.msg.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(msg.msg) }.to_string_lossy().into_owned()
        };
        let kind = match msg.msg_style {
            PAM_PROMPT_ECHO_OFF => AuthMessageType::Secret,
            PAM_PROMPT_ECHO_ON => AuthMessageType::Visible,
            PAM_ERROR_MSG => AuthMessageType::Error,
            PAM_TEXT_INFO => AuthMessageType::Info,
            _ => {
                unsafe { free_responses(out, i) };
                return PAM_CONV_ERR;
            }
        };
        let answer = conv.ask(kind, &text);
        if !matches!(kind, AuthMessageType::Secret | AuthMessageType::Visible) {
            continue;
        }
        let Some(mut answer) = answer else {
            unsafe { free_responses(out, i) };
            return PAM_CONV_ERR;
        };
        let copy = CString::new(answer.as_bytes()).ok();
        unsafe { answer.as_bytes_mut() }.fill(0);
        let Some(copy) = copy else {
            unsafe { free_responses(out, i) };
            return PAM_CONV_ERR;
        };
        let dup = unsafe { libc::strdup(copy.as_ptr()) };
        copy.into_bytes_with_nul().fill(0);
        if dup.is_null() {
            unsafe { free_responses(out, i) };
            return PAM_BUF_ERR;
        }
        unsafe { (*out.add(i)).resp = dup };
    }
    unsafe { *resp = out };
    PAM_SUCCESS
}

impl Pam {
    pub fn start(service: &str, user: &str, conv: Box<dyn Conversation>) -> Result<Pam, String> {
        let service = CString::new(service).map_err(|e| e.to_string())?;
        let user = CString::new(user).map_err(|e| e.to_string())?;
        let mut conv = Box::new(conv);
        let pam_conv =
            Box::new(PamConv { conv: Some(converse), appdata_ptr: (&mut *conv as *mut Box<dyn Conversation>).cast() });
        let mut handle = ptr::null_mut();
        let rc = unsafe { pam_start(service.as_ptr(), user.as_ptr(), &*pam_conv, &mut handle) };
        if rc != PAM_SUCCESS {
            let msg = error_text(handle, rc);
            if !handle.is_null() {
                unsafe { pam_end(handle, rc) };
            }
            return Err(msg);
        }
        Ok(Pam { handle, _conv: conv, _pam_conv: pam_conv, last: PAM_SUCCESS })
    }

    fn check(&mut self, rc: c_int) -> Result<(), String> {
        self.last = rc;
        if rc == PAM_SUCCESS { Ok(()) } else { Err(error_text(self.handle, rc)) }
    }

    pub fn authenticate(&mut self) -> Result<(), String> {
        let rc = unsafe { pam_authenticate(self.handle, 0) };
        self.check(rc)
    }

    pub fn account(&mut self) -> Result<(), String> {
        let rc = unsafe { pam_acct_mgmt(self.handle, 0) };
        if rc == PAM_NEW_AUTHTOK_REQD {
            let rc = unsafe { pam_chauthtok(self.handle, PAM_CHANGE_EXPIRED_AUTHTOK) };
            return self.check(rc);
        }
        self.check(rc)
    }

    pub fn set_tty(&mut self, tty: &str) -> Result<(), String> {
        let tty = CString::new(tty).map_err(|e| e.to_string())?;
        let rc = unsafe { pam_set_item(self.handle, PAM_TTY, tty.as_ptr().cast()) };
        self.check(rc)
    }

    pub fn user(&mut self) -> Result<String, String> {
        let mut item = ptr::null();
        let rc = unsafe { pam_get_item(self.handle, PAM_USER, &mut item) };
        self.check(rc)?;
        if item.is_null() {
            return Err("PAM did not report a user".into());
        }
        let user = unsafe { CStr::from_ptr(item.cast()) };
        user.to_str().map(str::to_owned).map_err(|e| e.to_string())
    }

    pub fn open_session(&mut self) -> Result<Vec<String>, String> {
        let rc = unsafe { pam_setcred(self.handle, PAM_ESTABLISH_CRED) };
        self.check(rc)?;
        let rc = unsafe { pam_open_session(self.handle, 0) };
        if let Err(e) = self.check(rc) {
            unsafe { pam_setcred(self.handle, PAM_DELETE_CRED) };
            return Err(e);
        }
        let mut env = Vec::new();
        let list = unsafe { pam_getenvlist(self.handle) };
        if !list.is_null() {
            let mut i = 0;
            loop {
                let item = unsafe { *list.add(i) };
                if item.is_null() {
                    break;
                }
                env.push(unsafe { CStr::from_ptr(item) }.to_string_lossy().into_owned());
                unsafe { libc::free(item.cast()) };
                i += 1;
            }
            unsafe { libc::free(list.cast()) };
        }
        Ok(env)
    }

    pub fn refresh_credentials(&mut self) {
        unsafe { pam_setcred(self.handle, PAM_REFRESH_CRED) };
    }

    pub fn close_session(&mut self) {
        unsafe {
            pam_close_session(self.handle, 0);
            pam_setcred(self.handle, PAM_DELETE_CRED);
        }
    }
}

impl Drop for Pam {
    fn drop(&mut self) {
        unsafe { pam_end(self.handle, self.last) };
    }
}

fn error_text(handle: *mut PamHandle, rc: c_int) -> String {
    let text = unsafe { pam_strerror(handle, rc) };
    if text.is_null() {
        return format!("PAM error {rc}");
    }
    unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned()
}
