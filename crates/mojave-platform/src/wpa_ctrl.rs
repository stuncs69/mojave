use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{PlatformError, Result};

pub const CTRL_HINT: &str = "Can't reach wpa_supplicant. Add `ctrl_interface=DIR=/var/run/wpa_supplicant GROUP=wheel` and `update_config=1` to /etc/wpa_supplicant.conf, and make sure you're in that group.";

const CTRL_DIR: &str = "/var/run/wpa_supplicant";
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);

fn private_dir() -> io::Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join(format!("mojave-wpa-{}", unsafe { libc::geteuid() }));
    match DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "unsafe wpa_supplicant client directory"));
    }
    Ok(dir)
}

fn exchange(server: &Path, client: &Path, command: &str) -> io::Result<String> {
    let socket = UnixDatagram::bind(client)?;
    socket.set_read_timeout(Some(REPLY_TIMEOUT))?;
    socket.set_write_timeout(Some(REPLY_TIMEOUT))?;
    socket.connect(server)?;
    socket.send(command.as_bytes())?;
    let mut buf = vec![0u8; 4096];
    let n = socket.recv(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

pub fn request(iface: &str, command: &str) -> Result<String> {
    let reach = |e: io::Error| match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            PlatformError::Command(CTRL_HINT.into())
        }
        _ => PlatformError::Io(e),
    };
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let client = private_dir().map_err(PlatformError::Io)?.join(format!("{}-{nanos}", std::process::id()));
    let result = exchange(&Path::new(CTRL_DIR).join(iface), &client, command);
    let _ = fs::remove_file(&client);
    result.map_err(reach)
}
