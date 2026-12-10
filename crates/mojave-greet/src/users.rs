use std::ffi::CStr;
use std::os::raw::c_char;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub full_name: Option<String>,
}

impl User {
    pub fn display_name(&self) -> &str {
        self.full_name.as_deref().unwrap_or(&self.name)
    }
}

#[cfg(target_os = "macos")]
const MIN_UID: u32 = 500;
#[cfg(not(target_os = "macos"))]
const MIN_UID: u32 = 1000;

pub fn is_login_user(name: &str, uid: u32, shell: &str) -> bool {
    let shell = shell.rsplit('/').next().unwrap_or(shell);
    uid >= MIN_UID && uid != 65534 && !name.starts_with('_') && shell != "nologin" && shell != "false"
}

fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

fn full_name(gecos: &str) -> Option<String> {
    gecos.split(',').next().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

pub fn local_users() -> Vec<User> {
    let mut users = Vec::new();
    unsafe {
        libc::setpwent();
        loop {
            let pw = libc::getpwent();
            if pw.is_null() {
                break;
            }
            let pw = &*pw;
            let name = text(pw.pw_name);
            if !is_login_user(&name, pw.pw_uid, &text(pw.pw_shell)) {
                continue;
            }
            users.push(User { name, full_name: full_name(&text(pw.pw_gecos)) });
        }
        libc::endpwent();
    }
    users.sort_by(|a, b| a.name.cmp(&b.name));
    users.dedup_by(|a, b| a.name == b.name);
    users
}

pub fn current() -> Option<User> {
    let pw = unsafe { libc::getpwuid(libc::getuid()) };
    if pw.is_null() {
        return None;
    }
    let pw = unsafe { &*pw };
    Some(User { name: text(pw.pw_name), full_name: full_name(&text(pw.pw_gecos)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_system_accounts() {
        assert!(is_login_user("tim", 1001, "/bin/sh"));
        assert!(!is_login_user("nobody", 65534, "/bin/sh"));
        assert!(!is_login_user("tim", 1001, "/usr/sbin/nologin"));
        assert!(!is_login_user("tim", 1001, "/usr/bin/false"));
        assert!(!is_login_user("_mojave", 1002, "/bin/sh"));
        assert!(!is_login_user("root", 0, "/bin/csh"));
    }
}
