use std::ffi::CString;

fn raw(name: &str) -> Option<Vec<u8>> {
    let cname = CString::new(name).ok()?;
    let mut len: libc::size_t = 0;

    let rc = unsafe { libc::sysctlbyname(cname.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 || len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len];

    let rc = unsafe { libc::sysctlbyname(cname.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 {
        return None;
    }
    buf.truncate(len);
    Some(buf)
}

pub fn string(name: &str) -> Option<String> {
    let buf = raw(name)?;
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let s = String::from_utf8_lossy(&buf[..end]).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

#[cfg(any(target_os = "freebsd", test))]
pub fn int(name: &str) -> Option<i64> {
    let buf = raw(name)?;
    match buf.len() {
        4 => Some(i32::from_ne_bytes(buf[..4].try_into().ok()?) as i64),
        8 => Some(i64::from_ne_bytes(buf[..8].try_into().ok()?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_kernel_values() {
        assert!(super::string("kern.ostype").is_some());
        assert!(super::int("hw.ncpu").is_some_and(|n| n > 0));
        assert!(super::int("mojave.does.not.exist").is_none());
    }
}
