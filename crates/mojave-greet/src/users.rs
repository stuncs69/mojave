use std::ffi::CStr;
use std::os::raw::c_char;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub full_name: Option<String>,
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
            let gecos = text(pw.pw_gecos);
            let full_name = gecos.split(',').next().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
            users.push(User { name, full_name });
        }
        libc::endpwent();
    }
    users.sort_by(|a, b| a.name.cmp(&b.name));
    users.dedup_by(|a, b| a.name == b.name);
    users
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
