#[cfg(target_os = "freebsd")]
mod imp {
    use std::os::raw::c_char;

    fn copy(dst: &mut [c_char], src: &[u8]) {
        for (d, s) in dst.iter_mut().zip(src) {
            *d = *s as c_char;
        }
    }

    fn record(kind: libc::c_short, user: &str, line: &str, pid: i32) {
        let mut ut: libc::utmpx = unsafe { std::mem::zeroed() };
        ut.ut_type = kind;
        copy(&mut ut.ut_user, user.as_bytes());
        copy(&mut ut.ut_line, line.as_bytes());
        copy(&mut ut.ut_id, b"mjlg");
        ut.ut_pid = pid;
        unsafe {
            libc::gettimeofday(&mut ut.ut_tv, std::ptr::null_mut());
            libc::setutxent();
            libc::pututxline(&ut);
            libc::endutxent();
        }
    }

    pub fn login(user: &str, line: &str, pid: i32) {
        record(libc::USER_PROCESS, user, line, pid);
    }

    pub fn logout(line: &str, pid: i32) {
        record(libc::DEAD_PROCESS, "", line, pid);
    }
}

#[cfg(not(target_os = "freebsd"))]
mod imp {
    pub fn login(_user: &str, _line: &str, _pid: i32) {}

    pub fn logout(_line: &str, _pid: i32) {}
}

pub use imp::{login, logout};
