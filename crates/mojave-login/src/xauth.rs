use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

const FAMILY_LOCAL: u16 = 256;
const FAMILY_WILD: u16 = 65535;
const PROTOCOL: &[u8] = b"MIT-MAGIC-COOKIE-1";

pub fn cookie() -> io::Result<[u8; 16]> {
    let mut buf = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

pub fn hostname() -> String {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
}

pub fn entries(hostname: &str, display: u32, cookie: &[u8; 16]) -> Vec<u8> {
    let number = display.to_string();
    let mut out = Vec::new();
    for (family, address) in [(FAMILY_LOCAL, hostname.as_bytes()), (FAMILY_WILD, &[][..])] {
        out.extend_from_slice(&family.to_be_bytes());
        field(&mut out, address);
        field(&mut out, number.as_bytes());
        field(&mut out, PROTOCOL);
        field(&mut out, cookie);
    }
    out
}

pub fn to_hex(cookie: &[u8; 16]) -> String {
    cookie.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(text: &str) -> Option<[u8; 16]> {
    if text.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

pub fn write_file(path: &Path, bytes: &[u8], owner: Option<(u32, u32)>) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    if unsafe { libc::fchmod(file.as_raw_fd(), 0o600) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if let Some((uid, gid)) = owner
        && unsafe { libc::fchown(file.as_raw_fd(), uid, gid) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    file.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_local_and_wild_entries() {
        let mut expected = Vec::new();
        for (family, address) in [([1u8, 0u8], &b"host"[..]), ([255, 255], &b""[..])] {
            expected.extend_from_slice(&family);
            expected.extend_from_slice(&[0, address.len() as u8]);
            expected.extend_from_slice(address);
            expected.extend_from_slice(&[0, 1, b'0']);
            expected.extend_from_slice(&[0, 18]);
            expected.extend_from_slice(b"MIT-MAGIC-COOKIE-1");
            expected.extend_from_slice(&[0, 16]);
            expected.extend_from_slice(&[1; 16]);
        }
        assert_eq!(entries("host", 0, &[1; 16]), expected);
    }

    #[test]
    fn hex_round_trips() {
        let cookie = [0xab; 16];
        assert_eq!(from_hex(&to_hex(&cookie)), Some(cookie));
        assert_eq!(from_hex("zz"), None);
    }
}
