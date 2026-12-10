use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use mojave_core::config::{PowerProfile, ScreenshotMode};
use mojave_core::system::{
    AppEntry, AudioOutput, AudioState, BatteryInfo, Link, LinkKind, NetworkState, WifiNetwork, WifiSecurity,
};

use crate::bspwm::Bspwm;
use crate::freebsd_parse as parse;
use crate::ifconfig::{self, Interface};
use crate::sysinfo_monitor::SysinfoMonitor;
use crate::{
    Apps, Audio, Display, Network, Platform, PlatformError, Power, Result, SessionAction, cmd, desktop_entry, sysctl,
    wpa_ctrl, x11,
};

const AUDIO_TTL: Duration = Duration::from_secs(1);

const SCAN_SETTLE: Duration = Duration::from_millis(1500);
const DEFAULT_WLAN: &str = "wlan0";
const SHOT_TIMEOUT: Duration = Duration::from_secs(120);
const JOIN_TIMEOUT: Duration = Duration::from_secs(20);
const JOIN_POLL: Duration = Duration::from_millis(500);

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
        input: Arc::new(crate::xinput::Xinput),
        media: Arc::new(crate::media::Autofs),
        default_apps: Arc::new(crate::mime_apps::Xdg { list: crate::mime_apps::user_list() }),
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
            Err(PlatformError::Cancelled) => return Err(PlatformError::Cancelled),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    Err(PlatformError::Command(errors.join("; ")))
}

fn have(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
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
            SessionAction::Lock => crate::screenlock::lock(),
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

    fn outputs(&self) -> Result<Vec<AudioOutput>> {
        Ok(parse::sndstat_outputs(&std::fs::read_to_string("/dev/sndstat")?))
    }

    fn set_output(&self, id: &str) -> Result<()> {
        let unit = parse::pcm_unit(id).ok_or_else(|| PlatformError::Command(format!("{id} is not a sound device")))?;
        doas(&["sysctl", &format!("hw.snd.default_unit={unit}")])?;
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
        if !have("xwallpaper") {
            return Err(PlatformError::Command("xwallpaper is not installed (pkg install xwallpaper)".into()));
        }
        cmd::run("xwallpaper", &["--zoom", path])
    }

    fn screen(&self) -> Result<mojave_core::system::Screen> {
        x11::screen()
    }

    fn set_root_image(&self, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
        x11::set_root_image(width, height, rgba)
    }

    fn watch_screen(&self, on_change: &mut dyn FnMut()) -> Result<()> {
        x11::watch_screen(on_change)
    }

    fn screenshot(&self, mode: ScreenshotMode, path: &Path) -> Result<()> {
        if !["maim", "scrot", "import"].into_iter().any(have) {
            return Err(PlatformError::Command("install maim, scrot or ImageMagick to take screenshots".into()));
        }
        let p = path.to_str().ok_or_else(|| PlatformError::Command("screenshot path is not valid UTF-8".into()))?;
        let timeout = if matches!(mode, ScreenshotMode::Screen) { cmd::SHORT } else { SHOT_TIMEOUT };
        let run = |program: &str, args: &[&str]| {
            if matches!(mode, ScreenshotMode::Screen) {
                cmd::output_within(program, args, timeout).map(drop)
            } else {
                cmd::interactive(program, args, timeout)
            }
        };
        let focused = || cmd::output("bspc", &["query", "-N", "-n", "focused"]).map(|id| id.trim().to_owned());
        first_success(&[
            ("maim", &|| match mode {
                ScreenshotMode::Screen => run("maim", &[p]),
                ScreenshotMode::Window => run("maim", &["-i", &focused()?, p]),
                ScreenshotMode::Area => run("maim", &["-s", p]),
            }),
            ("scrot", &|| {
                let args: &[&str] = match mode {
                    ScreenshotMode::Screen => &["-o", p],
                    ScreenshotMode::Window => &["-o", "-u", p],
                    ScreenshotMode::Area => &["-o", "-s", p],
                };
                run("scrot", args)
            }),
            ("import", &|| match mode {
                ScreenshotMode::Screen => run("import", &["-window", "root", p]),
                ScreenshotMode::Window => run("import", &["-window", &focused()?, p]),
                ScreenshotMode::Area => run("import", &[p]),
            }),
        ])?;
        if have("xclip") {
            let _ = cmd::spawn_detached("xclip", &["-selection", "clipboard", "-t", "image/png", "-i", p]);
        }
        Ok(())
    }

    fn idle_time(&self) -> Option<Duration> {
        x11::idle_time()
    }

    fn outputs(&self, probe: bool) -> Result<Vec<mojave_core::system::OutputInfo>> {
        crate::xrandr::outputs(probe)
    }

    fn apply_outputs(&self, config: &mojave_core::config::Displays) -> Result<()> {
        crate::xrandr::apply(config)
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
        let unreachable = || PlatformError::Command(wpa_ctrl::CTRL_HINT.into());
        let out = cmd::output("wpa_cli", &full)
            .map_err(|e| if e.to_string().contains("Failed to connect") { unreachable() } else { e })?;
        if out.contains("Failed to connect") {
            return Err(unreachable());
        }
        if out.trim() == "FAIL" {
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

    fn add_network(wlan: &str, fields: &[(&str, String)]) -> Result<String> {
        let id = Self::wpa_cli(wlan, &["add_network"])?.lines().last().unwrap_or_default().trim().to_owned();
        if id.parse::<u32>().is_err() {
            return Err(PlatformError::Command(format!("wpa_cli add_network: {id}")));
        }
        let configured = fields.iter().try_for_each(|(name, value)| {
            let out = wpa_ctrl::request(wlan, &format!("SET_NETWORK {id} {name} {value}"))?;
            if out.trim() == "OK" {
                Ok(())
            } else {
                Err(PlatformError::Command(format!("wpa_supplicant set_network {name}: {}", out.trim())))
            }
        });
        match configured {
            Ok(()) => Ok(id),
            Err(e) => {
                let _ = Self::wpa_ok(wlan, &["remove_network", &id]);
                Err(e)
            }
        }
    }

    fn joined(wlan: &str, id: &str) -> bool {
        let deadline = Instant::now() + JOIN_TIMEOUT;
        loop {
            thread::sleep(JOIN_POLL);
            if let Ok(status) = Self::wpa_cli(wlan, &["status"])
                && parse::status_field(&status, "wpa_state") == Some("COMPLETED")
                && parse::status_field(&status, "id") == Some(id)
            {
                return true;
            }
            let rejected = Self::wpa_cli(wlan, &["list_networks"]).is_ok_and(|t| parse::temp_disabled(&t, id));
            if rejected || Instant::now() >= deadline {
                return false;
            }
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
        let saved = Self::wpa_cli(&wlan.name, &["list_networks"]).map(|t| parse::saved_ssids(&t)).unwrap_or_default();
        let mut networks =
            Self::wpa_cli(&wlan.name, &["scan_results"]).map(|t| parse::scan_results(&t, current)).unwrap_or_default();
        for n in &mut networks {
            n.saved = saved.contains(&n.ssid);
        }
        networks
    }

    fn set_wifi_enabled(&self, enabled: bool) -> Result<()> {
        let wlan = Self::wlan_name();
        doas(&["service", "netif", if enabled { "start" } else { "stop" }, &wlan]).map(drop)
    }

    fn connect(&self, ssid: &str, passphrase: Option<&str>) -> Result<()> {
        let wlan = Self::wlan_name();
        let psk = passphrase
            .filter(|p| !p.is_empty())
            .map(|p| {
                parse::psk_arg(p).ok_or_else(|| PlatformError::Command("Wi-Fi passwords are 8 to 63 characters".into()))
            })
            .transpose()?;
        let old = parse::network_ids(&Self::wpa_cli(&wlan, &["list_networks"])?, ssid);
        let (id, fresh) = match old.first() {
            Some(id) if psk.is_none() => (id.clone(), false),
            _ => {
                let fallback = if psk.is_some() { WifiSecurity::Psk } else { WifiSecurity::Open };
                let security = Self::wpa_cli(&wlan, &["scan_results"])
                    .ok()
                    .and_then(|t| parse::scan_results(&t, None).into_iter().find(|n| n.ssid == ssid))
                    .map_or(fallback, |n| n.security);
                let caps = Self::wpa_cli(&wlan, &["get_capability", "key_mgmt"]).unwrap_or_default();
                let fields =
                    parse::network_fields(ssid, security, psk.as_deref(), &caps).map_err(PlatformError::Command)?;
                (Self::add_network(&wlan, &fields)?, true)
            }
        };
        let selected = Self::wpa_ok(&wlan, &["select_network", &id]);
        let joined = selected.is_ok() && Self::joined(&wlan, &id);
        let stale: &[String] = match (joined, fresh) {
            (true, true) => &old,
            (false, true) => std::slice::from_ref(&id),
            (_, false) => &[],
        };
        for s in stale {
            let _ = Self::wpa_ok(&wlan, &["remove_network", s]);
        }
        let _ = Self::wpa_ok(&wlan, &["enable_network", "all"]);
        if joined {
            let _ = Self::wpa_ok(&wlan, &["save_config"]);
            return Ok(());
        }
        selected?;
        Err(PlatformError::Command(if psk.is_some() {
            format!("Couldn't join `{ssid}`. Check the password and try again.")
        } else {
            format!("Couldn't join `{ssid}`.")
        }))
    }

    fn forget(&self, ssid: &str) -> Result<()> {
        let wlan = Self::wlan_name();
        let ids = parse::network_ids(&Self::wpa_cli(&wlan, &["list_networks"])?, ssid);
        if ids.is_empty() {
            return Ok(());
        }
        for id in &ids {
            Self::wpa_ok(&wlan, &["remove_network", id])?;
        }
        Self::wpa_ok(&wlan, &["save_config"])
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
