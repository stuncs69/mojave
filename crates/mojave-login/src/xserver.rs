use std::fs;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, Command};

use crate::config::LoginConfig;

pub struct XServer {
    child: Child,
}

fn clear_stale_lock(n: u32) {
    let lock = format!("/tmp/.X{n}-lock");
    let Ok(text) = fs::read_to_string(&lock) else { return };
    let Ok(pid) = text.trim().parse::<libc::pid_t>() else { return };
    if pid > 0 && unsafe { libc::kill(pid, 0) } != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
        let _ = fs::remove_file(&lock);
        let _ = fs::remove_file(format!("/tmp/.X11-unix/X{n}"));
    }
}

impl XServer {
    pub async fn start(cfg: &LoginConfig, auth_file: &Path) -> io::Result<XServer> {
        let n = cfg.display;
        clear_stale_lock(n);
        let mut cmd = Command::new(&cfg.xorg);
        cmd.arg(format!(":{n}")).arg(format!("vt{}", cfg.vt)).arg("-auth").arg(auth_file).args([
            "-noreset",
            "-background",
            "none",
        ]);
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
        let socket = format!("/tmp/.X11-unix/X{n}");
        for _ in 0..100 {
            if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
                return Ok(XServer { child });
            }
            if let Some(status) = child.try_wait()? {
                return Err(io::Error::other(format!("Xorg exited ({status}); see /var/log/Xorg.{n}.log")));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let _ = child.kill().await;
        Err(io::Error::other("Xorg did not accept connections within 10 s"))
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
