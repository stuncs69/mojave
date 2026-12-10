#![cfg_attr(not(target_os = "freebsd"), allow(dead_code))]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acpi {
    Suspend,
    Resume,
}

pub fn acpi_event(line: &str) -> Option<Acpi> {
    let (mut system, mut subsystem) = (None, None);
    for field in line.strip_prefix('!')?.split_ascii_whitespace() {
        match field.split_once('=') {
            Some(("system", v)) => system = Some(v),
            Some(("subsystem", v)) => subsystem = Some(v),
            _ => {}
        }
    }
    if system? != "ACPI" {
        return None;
    }
    match subsystem? {
        "Suspend" => Some(Acpi::Suspend),
        "Resume" => Some(Acpi::Resume),
        _ => None,
    }
}

#[cfg(target_os = "freebsd")]
pub use watch::watch;

#[cfg(target_os = "freebsd")]
mod watch {
    use std::sync::Arc;
    use std::time::Duration;

    use mojave_platform::SessionAction;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::UnixStream;
    use tokio::time::sleep;

    use super::{Acpi, acpi_event};
    use crate::daemon::{Daemon, offload};

    const PIPE: &str = "/var/run/devd.pipe";
    const RETRY_MIN: Duration = Duration::from_secs(1);
    const RETRY_MAX: Duration = Duration::from_secs(60);

    pub async fn watch(daemon: Arc<Daemon>) {
        let mut delay = RETRY_MIN;
        let mut down = false;
        loop {
            match UnixStream::connect(PIPE).await {
                Ok(stream) => {
                    if down {
                        eprintln!("mojaved: devd: connected");
                    }
                    (down, delay) = (false, RETRY_MIN);
                    if let Err(e) = read(&daemon, stream).await {
                        eprintln!("mojaved: devd: {e}");
                    }
                }
                Err(e) if !down => {
                    eprintln!("mojaved: devd: {PIPE}: {e}; the screen won't lock on lid or power-button suspend");
                    down = true;
                }
                Err(_) => {}
            }
            sleep(delay).await;
            delay = (delay * 2).min(RETRY_MAX);
        }
    }

    async fn read(daemon: &Arc<Daemon>, stream: UnixStream) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            if reader.read_until(b'\n', &mut buf).await? == 0 {
                return Ok(());
            }
            let line = String::from_utf8_lossy(&buf);
            let line = line.trim_end();
            crate::hardware::devd_event(daemon, line);
            match acpi_event(line) {
                Some(Acpi::Suspend) if !daemon.take_own_suspend() => {
                    let p = daemon.platform.clone();
                    tokio::spawn(async move {
                        if let Err(e) = offload(move || p.power.session(SessionAction::Lock)).await {
                            eprintln!("mojaved: lock before suspend: {e}");
                        }
                    });
                }
                Some(Acpi::Resume) => {
                    daemon.take_own_suspend();
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_acpi_suspend_and_resume() {
        assert_eq!(acpi_event(r"!system=ACPI subsystem=Suspend type=\ notify=0x03"), Some(Acpi::Suspend));
        assert_eq!(acpi_event(r"!system=ACPI subsystem=Resume type=\ notify=0x03"), Some(Acpi::Resume));
        assert_eq!(acpi_event("!system=ACPI subsystem=Suspend type=\\ notify=0x04\n"), Some(Acpi::Suspend));
    }

    #[test]
    fn ignores_other_events() {
        for line in [
            r"!system=ACPI subsystem=Lid type=\_SB_.LID0 notify=0x00",
            r"!system=ACPI subsystem=Button type=\_SB_.PWRB notify=0x00",
            r"!system=ACPI subsystem=ACAD type=\_SB_.PCI0.LPCB.AC notify=0x00",
            "!system=IFNET subsystem=wlan0 type=LINK_UP",
            "!system=DRM subsystem=CONNECTOR type=HOTPLUG cdev=dri/card0",
            "+uhid0 at bus=0 sernum=\"\" on uhub1",
            "system=ACPI subsystem=Suspend type=\\",
            "!system=ACPI subsystem=Suspended type=\\",
            "!system=ACPI",
            "",
        ] {
            assert_eq!(acpi_event(line), None, "{line}");
        }
    }
}
