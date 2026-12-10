use std::ffi::{CStr, CString, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::xauth;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerSpec {
    pub user: String,
    pub cmd: Vec<String>,
    pub env: Vec<(String, String)>,
    pub xauth_cookie: Option<String>,
    pub display: u32,
    pub source_profile: bool,
    pub log_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
    pub shell: String,
}

const PROTECTED: [&str; 10] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "PATH",
    "DISPLAY",
    "XAUTHORITY",
    "XDG_RUNTIME_DIR",
    "MAIL",
    mojave_core::unlock::SOCKET_ENV,
];

const DEFAULT_PATH: &str = "/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin";

const PROFILE_SCRIPT: &str = "[ -r \"$HOME/.profile\" ] && . \"$HOME/.profile\"; exec \"$@\"";

pub fn login_shell(shell: &str) -> bool {
    shell.is_empty() || fs::read_to_string("/etc/shells").is_ok_and(|s| s.lines().any(|l| l.trim() == shell))
}

pub fn session_env(pam_env: &[String], base: &[(String, String)], greeter_env: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, v: &str| {
        if k.is_empty() {
            return;
        }
        match out.iter_mut().find(|(key, _)| key == k) {
            Some(entry) => entry.1 = v.to_owned(),
            None => out.push((k.to_owned(), v.to_owned())),
        }
    };
    for (k, v) in pam_env.iter().filter_map(|e| e.split_once('=')) {
        put(k, v);
    }
    for (k, v) in base {
        put(k, v);
    }
    for (k, v) in greeter_env.iter().filter_map(|e| e.split_once('=')) {
        if !PROTECTED.contains(&k) {
            put(k, v);
        }
    }
    out
}

fn text(ptr: *const libc::c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

pub fn account(name: &str) -> io::Result<Account> {
    let cname = CString::new(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut result = std::ptr::null_mut();
    let rc = unsafe { libc::getpwnam_r(cname.as_ptr(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut result) };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    if result.is_null() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("no such user `{name}`")));
    }
    Ok(Account {
        name: name.to_owned(),
        uid: pwd.pw_uid,
        gid: pwd.pw_gid,
        home: PathBuf::from(text(pwd.pw_dir)),
        shell: text(pwd.pw_shell),
    })
}

#[cfg(target_os = "freebsd")]
mod login_cap {
    use std::os::raw::{c_int, c_uint};

    #[repr(C)]
    pub struct LoginCap {
        _private: [u8; 0],
    }

    pub const LOGIN_SETALL: c_uint = 0x07ff;

    #[link(name = "util")]
    unsafe extern "C" {
        pub fn login_getpwclass(pwd: *const libc::passwd) -> *mut LoginCap;
        pub fn login_close(lc: *mut LoginCap);
        pub fn setusercontext(lc: *mut LoginCap, pwd: *const libc::passwd, uid: libc::uid_t, flags: c_uint) -> c_int;
    }
}

type Step = (&'static str, String);

fn step<T>(name: &'static str, r: io::Result<T>) -> Result<T, Step> {
    r.map_err(|e| (name, e.to_string()))
}

fn os_check(name: &'static str, rc: libc::c_int) -> Result<(), Step> {
    if rc == 0 { Ok(()) } else { Err((name, io::Error::last_os_error().to_string())) }
}

#[cfg(target_os = "freebsd")]
fn become_user(pw: *mut libc::passwd, _name: &CStr, uid: u32, _gid: u32) -> Result<(), Step> {
    use login_cap::*;
    let lc = unsafe { login_getpwclass(pw) };
    let rc = unsafe { setusercontext(lc, pw, uid, LOGIN_SETALL) };
    if !lc.is_null() {
        unsafe { login_close(lc) };
    }
    os_check("setusercontext", rc)
}

#[cfg(not(target_os = "freebsd"))]
fn become_user(_pw: *mut libc::passwd, name: &CStr, uid: u32, gid: u32) -> Result<(), Step> {
    os_check("initgroups", unsafe { libc::initgroups(name.as_ptr(), gid as _) })?;
    os_check("setgid", unsafe { libc::setgid(gid) })?;
    os_check("setuid", unsafe { libc::setuid(uid) })
}

fn redirect(file: &File, fd: libc::c_int) -> Result<(), Step> {
    if unsafe { libc::dup2(file.as_raw_fd(), fd) } < 0 {
        return Err(("dup2", io::Error::last_os_error().to_string()));
    }
    Ok(())
}

fn open_log(home: &Path, rel: &str) -> io::Result<File> {
    let path = home.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    OpenOptions::new().append(true).create(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(path)
}

fn worker() -> Result<std::convert::Infallible, Step> {
    let mut input = String::new();
    step("reading spec", io::stdin().read_to_string(&mut input))?;
    let spec: WorkerSpec = step("parsing spec", serde_json::from_str(&input).map_err(io::Error::other))?;
    if spec.cmd.is_empty() {
        return Err(("parsing spec", "empty command".into()));
    }

    if unsafe { libc::setsid() } < 0 {
        return Err(("setsid", io::Error::last_os_error().to_string()));
    }

    let name = step("user name", CString::new(spec.user.clone()).map_err(io::Error::other))?;
    let pw = unsafe { libc::getpwnam(name.as_ptr()) };
    if pw.is_null() {
        return Err(("getpwnam", format!("no such user `{}`", spec.user)));
    }
    let (uid, gid, home) = unsafe { ((*pw).pw_uid, (*pw).pw_gid, PathBuf::from(text((*pw).pw_dir))) };
    become_user(pw, &name, uid, gid)?;
    if unsafe { libc::getuid() } != uid || unsafe { libc::geteuid() } != uid {
        return Err(("dropping privileges", format!("still running as uid {}", unsafe { libc::geteuid() })));
    }

    let path = std::env::var_os("PATH").filter(|p| !p.is_empty()).unwrap_or_else(|| OsString::from(DEFAULT_PATH));
    let keys: Vec<OsString> = std::env::vars_os().map(|(k, _)| k).collect();
    unsafe {
        for k in keys {
            std::env::remove_var(k);
        }
        std::env::set_var("PATH", path);
        for (k, v) in &spec.env {
            std::env::set_var(k, v);
        }
    }

    if std::env::set_current_dir(&home).is_err() {
        step("chdir", std::env::set_current_dir("/"))?;
    }

    if let Some(hex) = &spec.xauth_cookie {
        let cookie = xauth::from_hex(hex).ok_or(("xauth", "malformed cookie".to_owned()))?;
        let file = home.join(".Xauthority");
        step(
            "writing .Xauthority",
            xauth::write_file(&file, &xauth::entries(&xauth::hostname(), spec.display, &cookie), None),
        )?;
        unsafe { std::env::set_var("XAUTHORITY", &file) };
    }

    let null = step("opening /dev/null", OpenOptions::new().read(true).write(true).open("/dev/null"))?;
    redirect(&null, 0)?;
    let log = spec.log_file.as_deref().and_then(|rel| open_log(&home, rel).ok());
    let out = log.as_ref().unwrap_or(&null);
    redirect(out, 1)?;
    redirect(out, 2)?;

    let err = if spec.source_profile {
        Command::new("/bin/sh").arg("-c").arg(PROFILE_SCRIPT).arg("mojave-session").args(&spec.cmd).exec()
    } else {
        Command::new(&spec.cmd[0]).args(&spec.cmd[1..]).exec()
    };
    Err(("exec", err.to_string()))
}

pub fn run_worker() -> ! {
    let Err((name, e)) = worker();
    eprintln!("mojave-login worker: {name}: {e}");
    std::process::exit(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(k: &str, v: &str) -> (String, String) {
        (k.into(), v.into())
    }

    #[test]
    fn greeter_cannot_override_protected_keys() {
        let pam = vec!["LANG=C".to_owned(), "HOME=/pam".to_owned(), "BROKEN".to_owned()];
        let base = vec![pair("HOME", "/home/tim"), pair("DISPLAY", ":0")];
        let greeter =
            vec!["HOME=/tmp".to_owned(), "XDG_SESSION_DESKTOP=mojave".to_owned(), "LANG=de_DE.UTF-8".to_owned()];
        assert_eq!(
            session_env(&pam, &base, &greeter),
            [
                pair("LANG", "de_DE.UTF-8"),
                pair("HOME", "/home/tim"),
                pair("DISPLAY", ":0"),
                pair("XDG_SESSION_DESKTOP", "mojave"),
            ]
        );
    }
}
