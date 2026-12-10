#![cfg_attr(not(target_os = "freebsd"), allow(dead_code))]

use std::sync::Arc;
use std::time::Duration;

use mojave_core::config::{Displays, Input};
use mojave_core::notify::NewNotification;
use mojave_core::system::OutputInfo;
use mojave_platform::{Platform, PlatformError, layout};
use tokio::sync::Notify;

use crate::daemon::{Daemon, offload};

const SETTLE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Wake {
    pub config: Notify,
    pub displays: Notify,
    pub pointers: Notify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hotplug {
    Display,
    Pointer,
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.strip_prefix('!')?.split_ascii_whitespace().find_map(|f| f.strip_prefix(key)?.strip_prefix('='))
}

fn hotplug(line: &str) -> Option<Hotplug> {
    match (field(line, "system")?, field(line, "subsystem")?) {
        ("DRM", "CONNECTOR") => Some(Hotplug::Display),
        ("DEVFS", "CDEV")
            if field(line, "type") == Some("CREATE") && field(line, "cdev")?.starts_with("input/event") =>
        {
            Some(Hotplug::Pointer)
        }
        _ => None,
    }
}

pub fn devd_event(daemon: &Daemon, line: &str) {
    match hotplug(line) {
        Some(Hotplug::Display) => daemon.hardware.displays.notify_one(),
        Some(Hotplug::Pointer) => daemon.hardware.pointers.notify_one(),
        None => {}
    }
}

pub async fn task(daemon: Arc<Daemon>) {
    let mut displays: Option<(Displays, u32)> = None;
    let mut input: Option<Input> = None;
    let mut connected: Option<Vec<String>> = None;
    let (mut displays_supported, mut input_supported) = (true, true);
    loop {
        let (want_displays, want_input) = {
            let st = daemon.lock();
            ((st.config.displays.clone(), st.config.tiling.workspaces), st.config.input.clone())
        };
        if displays_supported && displays.as_ref() != Some(&want_displays) {
            let (p, (config, workspaces)) = (daemon.platform.clone(), want_displays.clone());
            match offload(move || supported(arrange(&p, &config, workspaces))).await {
                Ok(Some(now)) => connected = Some(now),
                Ok(None) => displays_supported = false,
                Err(e) => report(&daemon, "Display settings not applied", "display", &e),
            }
            displays = Some(want_displays);
        }
        if input_supported && input.as_ref() != Some(&want_input) {
            let (p, config) = (daemon.platform.clone(), want_input.clone());
            match offload(move || supported(p.input.apply(&config))).await {
                Ok(Some(())) => {}
                Ok(None) => input_supported = false,
                Err(e) => report(&daemon, "Pointer settings not applied", "settings", &e),
            }
            input = Some(want_input);
        }
        let wake = &daemon.hardware;
        tokio::select! {
            () = wake.config.notified() => {}
            () = wake.displays.notified() => {
                tokio::time::sleep(SETTLE).await;
                let p = daemon.platform.clone();
                let now = offload(move || p.display.outputs(true)).await.ok().map(|o| connected_names(&o));
                if now != connected {
                    displays = None;
                }
            }
            () = wake.pointers.notified() => {
                tokio::time::sleep(SETTLE).await;
                input = None;
            }
        }
    }
}

fn arrange(p: &Platform, config: &Displays, workspaces: u32) -> mojave_platform::Result<Vec<String>> {
    p.display.apply_outputs(config)?;
    let outputs = p.display.outputs(false)?;
    match p.wm.arrange_monitors(&layout::monitors(&outputs), workspaces) {
        Ok(()) | Err(PlatformError::Unsupported(_)) => Ok(connected_names(&outputs)),
        Err(e) => Err(e),
    }
}

fn connected_names(outputs: &[OutputInfo]) -> Vec<String> {
    outputs.iter().filter(|o| o.connected).map(|o| o.name.clone()).collect()
}

fn supported<T>(r: mojave_platform::Result<T>) -> mojave_platform::Result<Option<T>> {
    match r {
        Err(PlatformError::Unsupported(_)) => Ok(None),
        r => r.map(Some),
    }
}

fn report(daemon: &Daemon, summary: &str, icon: &str, error: &str) {
    eprintln!("mojaved: {summary}: {error}");
    daemon.notify(NewNotification {
        app: "Settings".into(),
        summary: summary.into(),
        body: error.into(),
        icon: Some(icon.into()),
        ..Default::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_connector_and_input_hotplugs() {
        let events = [
            ("!system=DRM subsystem=CONNECTOR type=HOTPLUG cdev=dri/card0", Some(Hotplug::Display)),
            ("!system=DRM subsystem=CONNECTOR type=HOTPLUG cdev=dri/card0 connector=95", Some(Hotplug::Display)),
            ("!system=DEVFS subsystem=CDEV type=CREATE cdev=input/event7", Some(Hotplug::Pointer)),
            ("!system=DEVFS subsystem=CDEV type=DESTROY cdev=input/event7", None),
            ("!system=DEVFS subsystem=CDEV type=CREATE cdev=ugen0.3", None),
            ("!system=ACPI subsystem=Lid type=\\_SB_.LID0 notify=0x00", None),
            ("+uhid0 at bus=0 sernum=\"\" on uhub1", None),
        ];
        for (line, want) in events {
            assert_eq!(hotplug(line), want, "{line}");
        }
    }
}
