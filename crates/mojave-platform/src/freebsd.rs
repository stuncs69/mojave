use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use mojave_core::config::PowerProfile;
use mojave_core::system::{AppEntry, AudioState, BatteryInfo, Link, LinkKind, NetworkState, WifiNetwork};

use crate::bspwm::Bspwm;
use crate::freebsd_parse as parse;
use crate::ifconfig::{self, Interface};
use crate::sysinfo_monitor::SysinfoMonitor;
use crate::{
    Apps, Audio, Display, Network, Platform, PlatformError, Power, Result, SessionAction, cmd, desktop_entry, sysctl,
};

const AUDIO_TTL: Duration = Duration::from_secs(1);

const SCAN_SETTLE: Duration = Duration::from_millis(1500);
const DEFAULT_WLAN: &str = "wlan0";

pub fn platform() -> Platform {
    Platform {
        name: "freebsd",
        system: Arc::new(SysinfoMonitor::new()),
        power: Arc::new(BsdPower),
        audio: Arc::new(BsdAudio::default()),
        display: Arc::new(BsdDisplay),
        network: Arc::new(BsdNetwork),
        wm: Arc::new(Bspwm::new()),
        apps: Arc::new(BsdApps),
    }
}

fn doas(args: &[&str]) -> Result<String> {
    let mut full = Vec::with_capacity(args.len() + 1);
    full.push("-n");
    full.extend_from_slice(args);
    cmd::output("doas", &full)
}

fn first_success(attempts: &[(&str, &dyn Fn() -> Result<()>)]) -> Result<()> {
    let mut errors = Vec::new();
    for (name, attempt) in attempts {
        match attempt() {
            Ok(()) => return Ok(()),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    Err(PlatformError::Command(errors.join("; ")))
}

struct BsdPower;

impl Power for BsdPower {
    fn battery(&self) -> Option<BatteryInfo> {
        if sysctl::int("hw.acpi.battery.units") == Some(0) {
            return None;
        }
        let life = sysctl::int("hw.acpi.battery.life")?;
        Some(parse::battery(
            life,
            sysctl::int("hw.acpi.battery.time"),
            sysctl::int("hw.acpi.battery.state"),
            sysctl::int("hw.acpi.acline"),
        ))
    }

    fn profile(&self) -> PowerProfile {
        cmd::output("sysrc", &["-n", "powerd_flags"])
            .map(|flags| parse::profile_from_powerd_flags(&flags))
            .unwrap_or_default()
    }

    fn set_profile(&self, profile: PowerProfile) -> Result<()> {
        doas(&["sysrc", &format!("powerd_flags={}", parse::powerd_flags(profile))])?;
        doas(&["service", "powerd", "restart"]).map(drop)
    }

    fn session(&self, action: SessionAction) -> Result<()> {
        match action {
            SessionAction::Lock => first_success(&[
                ("xdg-screensaver", &|| cmd::run("xdg-screensaver", &["lock"])),
                ("slock", &|| cmd::spawn_detached("slock", &[])),
                ("xlock", &|| cmd::spawn_detached("xlock", &[])),
            ]),
            SessionAction::Suspend => doas(&["zzz"]).map(drop),
            SessionAction::Logout => cmd::run("bspc", &["quit"]),
            SessionAction::Reboot => doas(&["shutdown", "-r", "now"]).map(drop),
            SessionAction::PowerOff => doas(&["shutdown", "-p", "now"]).map(drop),
        }
    }
}

#[derive(Default)]
struct BsdAudio {
    cache: Mutex<Option<(Instant, AudioState)>>,
}

impl BsdAudio {
    fn read() -> AudioState {
        let (volume, muted) =
            cmd::output("mixer", &["-o", "vol"]).ok().and_then(|t| parse::mixer(&t)).unwrap_or((0.0, false));
        let device =
            std::fs::read_to_string("/dev/sndstat").ok().and_then(|t| parse::sndstat_default(&t)).unwrap_or_default();
        AudioState { volume, muted, device }
    }

    fn update(&self, f: impl FnOnce(&mut AudioState)) {
        if let Some((_, state)) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            f(state);
        }
    }
}

impl Audio for BsdAudio {
    fn state(&self) -> AudioState {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, state)) = cache.as_ref()
            && at.elapsed() < AUDIO_TTL
        {
            return state.clone();
        }
        let state = Self::read();
        *cache = Some((Instant::now(), state.clone()));
        state
    }

    fn set_volume(&self, volume: f32) -> Result<()> {
        let volume = volume.clamp(0.0, 1.0);
        cmd::run("mixer", &[&format!("vol.volume={volume:.2}")])?;
        self.update(|s| s.volume = volume);
        Ok(())
    }

    fn set_muted(&self, muted: bool) -> Result<()> {
        cmd::run("mixer", &[if muted { "vol.mute=1" } else { "vol.mute=0" }])?;
        self.update(|s| s.muted = muted);
        Ok(())
    }
}

struct BsdDisplay;

impl Display for BsdDisplay {
    fn brightness(&self) -> Option<f32> {
        cmd::output("backlight", &["-q"]).ok().and_then(|t| parse::backlight(&t))
    }

    fn set_brightness(&self, value: f32) -> Result<()> {
        let percent = (value.clamp(0.0, 1.0) * 100.0).round() as u32;
        cmd::run("backlight", &[&percent.to_string()])
    }

    fn set_wallpaper(&self, path: &Path) -> Result<()> {
        let path = path.to_str().ok_or_else(|| PlatformError::Command("wallpaper path is not valid UTF-8".into()))?;
        first_success(&[
            ("xwallpaper", &|| cmd::run("xwallpaper", &["--zoom", path])),
            ("feh", &|| cmd::run("feh", &["--no-fehbg", "--bg-fill", path])),
        ])
    }
}

struct BsdNetwork;

impl BsdNetwork {
    fn interfaces() -> Vec<Interface> {
        cmd::output("ifconfig", &[]).map(|t| ifconfig::parse(&t)).unwrap_or_default()
    }

    fn wlan(ifaces: &[Interface]) -> Option<&Interface> {
        ifaces.iter().find(|i| i.groups.iter().any(|g| g == "wlan"))
    }

    fn wlan_name() -> String {
        Self::wlan(&Self::interfaces()).map_or_else(|| DEFAULT_WLAN.to_owned(), |i| i.name.clone())
    }

    fn wpa_cli(iface: &str, args: &[&str]) -> Result<String> {
        let mut full = vec!["-i", iface];
        full.extend_from_slice(args);
        let out = cmd::output("wpa_cli", &full)?;
        if out.trim() == "FAIL" || out.contains("Failed to connect") {
            return Err(PlatformError::Command(format!("wpa_cli {}: {}", args.join(" "), out.trim())));
        }
        Ok(out)
    }

    fn wpa_ok(iface: &str, args: &[&str]) -> Result<()> {
        let out = Self::wpa_cli(iface, args)?;
        if out.trim() == "OK" {
            Ok(())
        } else {
            Err(PlatformError::Command(format!("wpa_cli {}: {}", args.join(" "), out.trim())))
        }
    }
}

impl Network for BsdNetwork {
    fn state(&self) -> NetworkState {
        let ifaces = Self::interfaces();
        let wlan = Self::wlan(&ifaces);
        let wifi_enabled = wlan.is_some_and(Interface::is_up);
        if let Some(w) = wlan.filter(|w| w.is_up() && w.is_linked())
            && let Some(ssid) = &w.ssid
        {
            let signal = Self::wpa_cli(&w.name, &["signal_poll"]).ok().and_then(|t| parse::signal_poll(&t));
            return NetworkState {
                wifi_enabled,
                link: Some(Link {
                    kind: LinkKind::Wifi,
                    interface: w.name.clone(),
                    name: ssid.clone(),
                    signal,
                    address: w.inet.clone(),
                }),
            };
        }
        let wired = ifaces.iter().find(|i| {
            !i.has_flag("LOOPBACK")
                && !i.is_wireless()
                && i.is_up()
                && i.is_linked()
                && i.inet.is_some()
                && i.media.as_deref().is_some_and(|m| m.starts_with("Ethernet"))
        });
        let link = wired.map(|i| Link {
            kind: LinkKind::Ethernet,
            interface: i.name.clone(),
            name: i.description.clone().unwrap_or_else(|| "Ethernet".into()),
            signal: None,
            address: i.inet.clone(),
        });
        NetworkState { wifi_enabled, link }
    }

    fn scan(&self) -> Vec<WifiNetwork> {
        let ifaces = Self::interfaces();
        let Some(wlan) = Self::wlan(&ifaces).filter(|w| w.is_up()) else { return Vec::new() };

        if Self::wpa_ok(&wlan.name, &["scan"]).is_ok() {
            thread::sleep(SCAN_SETTLE);
        }
        let current = wlan.ssid.as_deref().filter(|_| wlan.is_linked());
        Self::wpa_cli(&wlan.name, &["scan_results"]).map(|t| parse::scan_results(&t, current)).unwrap_or_default()
    }

    fn set_wifi_enabled(&self, enabled: bool) -> Result<()> {
        let wlan = Self::wlan_name();
        doas(&["service", "netif", if enabled { "start" } else { "stop" }, &wlan]).map(drop)
    }

    fn connect(&self, ssid: &str) -> Result<()> {
        let wlan = Self::wlan_name();
        let saved = Self::wpa_cli(&wlan, &["list_networks"])?;
        let id = match parse::network_id(&saved, ssid) {
            Some(id) => id.to_string(),
            None => {
                let open = Self::wpa_cli(&wlan, &["scan_results"])
                    .map(|t| parse::scan_results(&t, None))
                    .unwrap_or_default()
                    .into_iter()
                    .any(|n| n.ssid == ssid && !n.secured);
                if !open {
                    return Err(PlatformError::Command(format!(
                        "`{ssid}` is not a saved network; add it with its passphrase to wpa_supplicant.conf"
                    )));
                }
                let id = Self::wpa_cli(&wlan, &["add_network"])?.lines().last().unwrap_or_default().trim().to_owned();
                if id.parse::<u32>().is_err() {
                    return Err(PlatformError::Command(format!("wpa_cli add_network: {id}")));
                }
                Self::wpa_ok(&wlan, &["set_network", &id, "ssid", &format!("\"{ssid}\"")])?;
                Self::wpa_ok(&wlan, &["set_network", &id, "key_mgmt", "NONE"])?;
                id
            }
        };
        Self::wpa_ok(&wlan, &["select_network", &id])
    }
}

struct BsdApps;

impl Apps for BsdApps {
    fn applications(&self) -> Vec<AppEntry> {
        desktop_entry::scan(&desktop_entry::xdg_data_dirs())
    }

    fn launch(&self, app: &AppEntry) -> Result<()> {
        if app.terminal {
            let terminal = std::env::var("TERMINAL").ok().filter(|t| !t.trim().is_empty());
            let terminal = terminal.as_deref().unwrap_or("xterm");
            cmd::spawn_shell_detached(&format!("{terminal} -e {}", app.exec))
        } else {
            cmd::spawn_shell_detached(&app.exec)
        }
    }

    fn open(&self, target: &Path) -> Result<()> {
        let target = target.to_str().ok_or_else(|| PlatformError::Command("path is not valid UTF-8".into()))?;
        cmd::spawn_detached("xdg-open", &[target])
    }
}
