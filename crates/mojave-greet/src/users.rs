use std::ffi::CStr;
use std::os::raw::c_char;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub full_name: Option<String>,
    pub uid: u32,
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

const PW_DEFAULT_GECOS: &str = "User &";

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

pub fn full_name(gecos: &str, login: &str) -> Option<String> {
    let field = gecos.split(',').next().map(str::trim).filter(|s| !s.is_empty())?;
    if field == PW_DEFAULT_GECOS {
        return None;
    }
    let mut chars = login.chars();
    let capitalised: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
    let name = field.replace('&', &capitalised);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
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
            let full_name = full_name(&text(pw.pw_gecos), &name);
            users.push(User { name, full_name, uid: pw.pw_uid });
        }
        libc::endpwent();
    }
    users.sort_by(|a, b| a.name.cmp(&b.name));
    users.dedup_by(|a, b| a.name == b.name);
    users
}

pub fn current() -> Option<User> {
    let uid = unsafe { libc::getuid() };
    let pw = unsafe { libc::getpwuid(uid) };
    if pw.is_null() {
        return None;
    }
    let pw = unsafe { &*pw };
    let name = text(pw.pw_name);
    let full_name = full_name(&text(pw.pw_gecos), &name);
    Some(User { name, full_name, uid })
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

    #[test]
    fn gecos_follows_the_bsd_conventions() {
        assert_eq!(full_name("Tim Meyer,Room 4,555-0100,,", "tim").as_deref(), Some("Tim Meyer"));
        assert_eq!(full_name("  Tim Meyer  ", "tim").as_deref(), Some("Tim Meyer"));
        assert_eq!(full_name("&", "tim").as_deref(), Some("Tim"));
        assert_eq!(full_name("& Meyer", "tim").as_deref(), Some("Tim Meyer"));
        assert_eq!(full_name("Dr. &", "émile").as_deref(), Some("Dr. Émile"));
        assert_eq!(full_name("& &", "ann").as_deref(), Some("Ann Ann"));
    }

    #[test]
    fn the_pw_default_placeholder_and_empty_fields_are_no_name() {
        assert_eq!(full_name("User &", "tim"), None);
        assert_eq!(full_name("User &,,,", "tim"), None);
        assert_eq!(full_name(" User & ,Room 4", "tim"), None);
        assert_eq!(full_name("", "tim"), None);
        assert_eq!(full_name(",,,", "tim"), None);
        assert_eq!(full_name("   ", "tim"), None);
        assert_eq!(full_name("User Tim", "tim").as_deref(), Some("User Tim"));
    }
}
