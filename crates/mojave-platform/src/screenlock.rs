use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use mojave_core::unlock::SOCKET_ENV;

use crate::{PlatformError, Result, cmd};

pub const PROGRAM: &str = "mojave-lock";
pub const ALREADY_LOCKED: i32 = 3;
pub const READY: &str = "locked";
const READY_TIMEOUT: Duration = Duration::from_millis(2500);
const LOCKED: &[u8] = b"locked\n";
const ACQUIRE_PATIENCE: Duration = Duration::from_millis(200);
const ACQUIRE_RETRY: Duration = Duration::from_millis(20);

pub fn available() -> bool {
    let set = |k| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    set(SOCKET_ENV) && set("DISPLAY")
}

pub fn state_path() -> PathBuf {
    mojave_core::paths::runtime_dir().join("lock")
}

fn try_flock(file: &File, op: libc::c_int) -> io::Result<bool> {
    if unsafe { libc::flock(file.as_raw_fd(), op | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::WouldBlock { Ok(false) } else { Err(e) }
}

fn says_locked(file: &File) -> io::Result<bool> {
    let mut buf = [0u8; LOCKED.len() + 1];
    let n = file.read_at(&mut buf, 0)?;
    Ok(buf[..n] == *LOCKED)
}

fn open_existing(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path)
}

pub struct Hold(File);

impl Hold {
    pub fn acquire(path: &Path) -> io::Result<Option<Hold>> {
        if let Some(dir) = path.parent() {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        let deadline = Instant::now() + ACQUIRE_PATIENCE;
        while !try_flock(&file, libc::LOCK_EX)? {
            if Instant::now() >= deadline {
                return Ok(None);
            }
            thread::sleep(ACQUIRE_RETRY);
        }
        file.set_len(0)?;
        file.write_all_at(LOCKED, 0)?;
        Ok(Some(Hold(file)))
    }

    pub fn release_unlocked(self) -> io::Result<()> {
        self.0.set_len(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Held,
    Free { abandoned: bool },
}

pub fn probe(path: &Path) -> io::Result<State> {
    let file = match open_existing(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::Free { abandoned: false }),
        Err(e) => return Err(e),
    };
    if !try_flock(&file, libc::LOCK_SH)? {
        return Ok(State::Held);
    }
    Ok(State::Free { abandoned: says_locked(&file)? })
}

fn held(path: &Path) -> bool {
    matches!(probe(path), Ok(State::Held))
}

pub fn active() -> bool {
    held(&state_path())
}

pub fn wait_released(path: &Path) -> io::Result<bool> {
    let file = open_existing(path)?;
    while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH) } != 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
    says_locked(&file)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    Locked,
    AlreadyLocked,
}

pub struct Launch {
    child: Child,
    lines: Receiver<String>,
}

fn program() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(PROGRAM)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PROGRAM.into())
}

pub fn launch() -> io::Result<Launch> {
    let mut command = Command::new(program());
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    unsafe {
        command.pre_exec(|| if libc::setsid() == -1 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    let mut child = command.spawn().map_err(|e| io::Error::new(e.kind(), format!("{PROGRAM}: {e}")))?;
    let stdout = child.stdout.take().ok_or_else(|| io::Error::other("no stdout pipe"))?;
    let (tx, lines) = mpsc::channel();
    thread::Builder::new().name("mojave-lock-out".into()).spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(io::Result::ok) {
            let _ = tx.send(line);
        }
    })?;
    Ok(Launch { child, lines })
}

impl Launch {
    pub fn ready(&mut self, timeout: Duration) -> io::Result<Option<Started>> {
        let deadline = Instant::now() + timeout;
        loop {
            let line = self.lines.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            match line {
                Ok(l) if l == READY => return Ok(Some(Started::Locked)),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => {
                    let status = self.child.wait()?;
                    if status.code() == Some(ALREADY_LOCKED) {
                        return Ok(Some(Started::AlreadyLocked));
                    }
                    return Err(io::Error::other(format!("{PROGRAM} exited ({status})")));
                }
            }
        }
    }

    pub fn wait(mut self) -> io::Result<ExitStatus> {
        self.child.wait()
    }

    pub fn kill(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    pub fn detach(self) {
        let mut child = self.child;
        thread::spawn(move || child.wait());
    }
}

pub fn fallback() -> Result<()> {
    let mut errors = Vec::new();
    for program in ["slock", "xlock"] {
        match cmd::spawn_detached(program, &[]) {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(e.to_string()),
        }
    }
    Err(PlatformError::Command(errors.join("; ")))
}

pub fn lock() -> Result<()> {
    if !available() {
        return fallback();
    }
    let error = match launch() {
        Ok(mut l) => match l.ready(READY_TIMEOUT) {
            Ok(_) => {
                l.detach();
                return Ok(());
            }
            Err(e) => e,
        },
        Err(e) => e,
    };
    fallback().map_err(|f| PlatformError::Command(format!("{error}; {f}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mojave-screenlock-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("mojave").join("lock")
    }

    #[test]
    fn a_hold_is_exclusive_and_an_unlock_clears_the_state() {
        let path = temp("exclusive");
        assert_eq!(probe(&path).unwrap(), State::Free { abandoned: false });
        assert!(!held(&path));
        let hold = Hold::acquire(&path).unwrap().expect("free");
        assert!(held(&path));
        assert!(Hold::acquire(&path).unwrap().is_none());
        hold.release_unlocked().unwrap();
        assert!(!held(&path));
        assert_eq!(probe(&path).unwrap(), State::Free { abandoned: false });
        fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn a_holder_that_dies_leaves_the_screen_abandoned() {
        let path = temp("abandoned");
        drop(Hold::acquire(&path).unwrap().expect("free"));
        assert_eq!(probe(&path).unwrap(), State::Free { abandoned: true });
        let again = Hold::acquire(&path).unwrap().expect("a dead holder's claim is gone");
        assert_eq!(probe(&path).unwrap(), State::Held);
        again.release_unlocked().unwrap();
        fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn wait_released_reports_how_the_holder_left() {
        let path = temp("wait");
        for unlock in [true, false] {
            let hold = Hold::acquire(&path).unwrap().expect("free");
            let p = path.clone();
            let waiter = thread::spawn(move || wait_released(&p).unwrap());
            thread::sleep(Duration::from_millis(50));
            assert!(!waiter.is_finished());
            if unlock {
                hold.release_unlocked().unwrap();
            } else {
                drop(hold);
            }
            assert_eq!(waiter.join().unwrap(), !unlock);
        }
        fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }
}
