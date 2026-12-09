use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

use crate::config::LoginConfig;

const SOCKET_DIR: &str = "/tmp/.X11-unix";

pub struct XServer {
    child: Child,
}

fn clear_stale_lock(n: u32) {
    let lock = format!("/tmp/.X{n}-lock");
    let Ok(meta) = fs::symlink_metadata(&lock) else { return };
    let pid = (meta.is_file() && meta.uid() == 0)
        .then(|| fs::read_to_string(&lock).ok()?.trim().parse::<libc::pid_t>().ok())
        .flatten()
        .filter(|&pid| pid > 0);
    let alive = pid.is_some_and(|pid| {
        let rc = unsafe { libc::kill(pid, 0) };
        rc == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    });
    if !alive {
        let _ = fs::remove_file(&lock);
        let _ = fs::remove_file(format!("{SOCKET_DIR}/X{n}"));
    }
}

fn root_owned_socket(n: u32) -> bool {
    let dir = fs::symlink_metadata(SOCKET_DIR);
    let socket = fs::symlink_metadata(format!("{SOCKET_DIR}/X{n}"));
    matches!((dir, socket), (Ok(d), Ok(s)) if d.uid() == 0 && d.mode() & 0o1002 != 0o002 && s.uid() == 0)
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    if unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((read, write))
}

impl XServer {
    pub async fn start(cfg: &LoginConfig, auth_file: &Path) -> io::Result<XServer> {
        let n = cfg.display;
        clear_stale_lock(n);
        let (ready, ready_fd) = pipe()?;
        let mut cmd = Command::new(&cfg.xorg);
        cmd.arg(format!(":{n}")).arg(format!("vt{}", cfg.vt)).arg("-auth").arg(auth_file);
        cmd.arg("-displayfd").arg(ready_fd.as_raw_fd().to_string()).args(["-noreset", "-background", "none"]);
        if let Some(scale) = cfg.scale() {
            cmd.arg("-dpi").arg((96 * scale).to_string());
        }
        let mut child = cmd
            .args(&cfg.xorg_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        drop(ready_fd);
        let mut ready = tokio::fs::File::from_std(File::from(ready));
        let mut buf = [0u8; 16];
        let error = match tokio::time::timeout(Duration::from_secs(10), ready.read(&mut buf)).await {
            Ok(Ok(0)) => match child.wait().await {
                Ok(status) => format!("Xorg exited ({status}); see /var/log/Xorg.{n}.log"),
                Err(e) => e.to_string(),
            },
            Ok(Ok(_)) if root_owned_socket(n) => return Ok(XServer { child }),
            Ok(Ok(_)) => format!("{SOCKET_DIR}/X{n} is not owned by root"),
            Ok(Err(e)) => e.to_string(),
            Err(_) => "Xorg did not become ready within 10 s".into(),
        };
        let _ = child.kill().await;
        Err(io::Error::other(error))
    }

    pub async fn stop(mut self) {
        if let Some(pid) = self.child.id() {
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        }
        if tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
    }
}
