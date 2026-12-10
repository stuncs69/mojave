use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::{PlatformError, Result};

pub const SHORT: Duration = Duration::from_secs(3);

pub fn output(program: &str, args: &[&str]) -> Result<String> {
    output_within(program, args, SHORT)
}

pub fn output_within(program: &str, args: &[&str], timeout: Duration) -> Result<String> {
    let out = captured(program, args, timeout)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(failure(program, args, out.status, &out.stderr, &out.stdout))
    }
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
pub fn interactive(program: &str, args: &[&str], timeout: Duration) -> Result<()> {
    let out = captured(program, args, timeout)?;
    if out.status.success() {
        return Ok(());
    }
    let text = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    if out.status.code() == Some(1) && (text.trim().is_empty() || text.to_lowercase().contains("cancel")) {
        return Err(PlatformError::Cancelled);
    }
    Err(failure(program, args, out.status, &out.stderr, &out.stdout))
}

fn captured(program: &str, args: &[&str], timeout: Duration) -> Result<Output> {
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| spawn_error(program, e))?;
    let pid = child.id();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = match rx.recv_timeout(timeout) {
        Ok(result) => result?,
        Err(_) => {
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
            return Err(PlatformError::Command(format!(
                "{} timed out after {}s",
                describe(program, args),
                timeout.as_secs_f32()
            )));
        }
    };
    Ok(out)
}

pub fn run(program: &str, args: &[&str]) -> Result<()> {
    output(program, args).map(drop)
}

pub fn spawn_detached(program: &str, args: &[&str]) -> Result<()> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());

    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn().map_err(|e| spawn_error(program, e))?;
    reap(child);
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
pub fn spawn_shell_detached(command_line: &str) -> Result<()> {
    spawn_detached("/bin/sh", &["-c", &format!("exec {command_line}")])
}

fn reap(mut child: Child) {
    let spawned = thread::Builder::new().name("mojave-reaper".into()).stack_size(32 * 1024).spawn(move || {
        let _ = child.wait();
    });

    drop(spawned);
}

fn spawn_error(program: &str, e: io::Error) -> PlatformError {
    if e.kind() == io::ErrorKind::NotFound {
        PlatformError::Io(io::Error::new(io::ErrorKind::NotFound, format!("{program}: command not found")))
    } else {
        PlatformError::Io(io::Error::new(e.kind(), format!("{program}: {e}")))
    }
}

fn failure(program: &str, args: &[&str], status: ExitStatus, stderr: &[u8], stdout: &[u8]) -> PlatformError {
    let stderr = String::from_utf8_lossy(stderr);
    let stdout = String::from_utf8_lossy(stdout);
    let detail = [stderr.trim(), stdout.trim()].into_iter().find(|s| !s.is_empty()).map(str::to_owned);
    let detail = detail.unwrap_or_else(|| match status.code() {
        Some(code) => format!("exit status {code}"),
        None => "killed by a signal".into(),
    });
    PlatformError::Command(format!("{}: {detail}", describe(program, args)))
}

fn describe(program: &str, args: &[&str]) -> String {
    match args.first() {
        Some(first) => format!("{program} {first}"),
        None => program.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_stdout_and_reports_failures() {
        assert_eq!(output("/bin/sh", &["-c", "printf hi"]).unwrap(), "hi");
        let err = output("/bin/sh", &["-c", "echo nope >&2; exit 3"]).unwrap_err();
        assert!(matches!(&err, PlatformError::Command(m) if m.ends_with("nope")), "{err}");
        let missing = output("/nonexistent/mojave-helper", &[]).unwrap_err();
        assert!(matches!(missing, PlatformError::Io(e) if e.kind() == io::ErrorKind::NotFound));
    }

    #[test]
    fn kills_commands_that_overrun() {
        let started = std::time::Instant::now();
        let err = output_within("/bin/sleep", &["5"], Duration::from_millis(100)).unwrap_err();
        assert!(matches!(err, PlatformError::Command(m) if m.contains("timed out")));
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
