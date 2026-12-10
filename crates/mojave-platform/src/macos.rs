use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mojave_core::config::{PowerProfile, ScreenshotMode};
use mojave_core::system::{
    AppEntry, AudioOutput, AudioState, BatteryInfo, BatteryState, Link, LinkKind, NetworkState, WifiNetwork,
    WifiSecurity, WorkspaceInfo,
};

use crate::sysinfo_monitor::SysinfoMonitor;
use crate::{
    Apps, Audio, Display, Network, Platform, PlatformError, Power, Result, SessionAction, WindowManager, cmd, ifconfig,
};

const AUDIO_TTL: Duration = Duration::from_secs(1);
const AUDIO_DEVICE_TTL: Duration = Duration::from_secs(30);
const NETWORK_TTL: Duration = Duration::from_secs(2);
const SHOT_TIMEOUT: Duration = Duration::from_secs(120);
const JOIN_TIMEOUT: Duration = Duration::from_secs(30);

pub fn platform() -> Platform {
    Platform {
        name: "macos",
        system: Arc::new(SysinfoMonitor::new()),
        power: Arc::new(MacPower),
        audio: Arc::new(MacAudio::default()),
        display: Arc::new(MacDisplay),
        network: Arc::new(MacNetwork::default()),
        wm: Arc::new(NoWindowManager),
        apps: Arc::new(MacApps),
        input: Arc::new(NoInput),
        media: Arc::new(NoMedia),
        default_apps: Arc::new(NoDefaultApps),
    }
}

struct NoInput;

impl crate::Input for NoInput {}

struct NoMedia;

impl crate::Media for NoMedia {}

struct NoDefaultApps;

impl crate::DefaultApps for NoDefaultApps {}

struct Cached<T> {
    slot: Mutex<Option<(Instant, T)>>,
    ttl: Duration,
}

impl<T: Clone> Cached<T> {
    fn new(ttl: Duration) -> Self {
        Cached { slot: Mutex::new(None), ttl }
    }

    fn get(&self, load: impl FnOnce() -> T) -> T {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, value)) = slot.as_ref()
            && at.elapsed() < self.ttl
        {
            return value.clone();
        }
        let value = load();
        *slot = Some((Instant::now(), value.clone()));
        value
    }

    fn update(&self, f: impl FnOnce(&mut T)) {
        if let Some((_, value)) = self.slot.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            f(value);
        }
    }

    fn invalidate(&self) {
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

struct MacPower;

impl Power for MacPower {
    fn battery(&self) -> Option<BatteryInfo> {
        parse_pmset_batt(&cmd::output("pmset", &["-g", "batt"]).ok()?)
    }

    fn profile(&self) -> PowerProfile {
        cmd::output("pmset", &["-g"]).map(|t| parse_power_mode(&t)).unwrap_or_default()
    }

    fn set_profile(&self, _profile: PowerProfile) -> Result<()> {
        Err(PlatformError::Unsupported("changing the macOS power mode (needs administrator rights)"))
    }

    fn session(&self, action: SessionAction) -> Result<()> {
        Err(PlatformError::Unsupported(match action {
            SessionAction::Lock => "locking the macOS session",
            SessionAction::Suspend => "suspending macOS",
            SessionAction::Logout => "logging out of macOS",
            SessionAction::Reboot => "restarting macOS",
            SessionAction::PowerOff => "shutting down macOS",
        }))
    }
}

fn parse_pmset_batt(text: &str) -> Option<BatteryInfo> {
    let ac_online = text.lines().next().is_some_and(|l| l.contains("'AC Power'"));
    let line = text.lines().find(|l| l.contains("InternalBattery"))?;
    if line.contains("present: false") {
        return None;
    }
    let (_, rest) = line.split_once('\t').or_else(|| line.split_once(") "))?;
    let mut fields = rest.split(';').map(str::trim);
    let percent: f32 = fields.next()?.strip_suffix('%')?.trim().parse().ok()?;
    let status = fields.next().unwrap_or_default();
    let state = match status {
        "discharging" => BatteryState::Discharging,
        "charging" | "finishing charge" => BatteryState::Charging,
        "charged" => BatteryState::Full,
        _ if percent >= 99.0 && ac_online => BatteryState::Full,
        _ => BatteryState::Unknown,
    };
    let minutes = fields
        .next()
        .and_then(|f| f.split_whitespace().next())
        .and_then(|t| t.split_once(':'))
        .and_then(|(h, m)| Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?))
        .filter(|&m| m > 0 && matches!(state, BatteryState::Charging | BatteryState::Discharging));
    Some(BatteryInfo { percent: percent.clamp(0.0, 100.0), state, minutes_remaining: minutes, ac_online })
}

fn parse_power_mode(text: &str) -> PowerProfile {
    let mut profile = PowerProfile::Balanced;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some("lowpowermode"), Some("1")) | (Some("powermode"), Some("1")) => return PowerProfile::Saver,
            (Some("powermode"), Some("2")) => profile = PowerProfile::Performance,
            _ => {}
        }
    }
    profile
}

struct MacAudio {
    state: Cached<AudioState>,
    device: Cached<String>,
}

impl Default for MacAudio {
    fn default() -> Self {
        MacAudio { state: Cached::new(AUDIO_TTL), device: Cached::new(AUDIO_DEVICE_TTL) }
    }
}

impl MacAudio {
    fn osascript(script: &str) -> Result<String> {
        cmd::output("osascript", &["-e", script])
    }
}

impl Audio for MacAudio {
    fn state(&self) -> AudioState {
        self.state.get(|| {
            let (volume, muted) = Self::osascript("get volume settings")
                .ok()
                .and_then(|t| parse_volume_settings(&t))
                .unwrap_or((0.0, false));
            let device = self.device.get(|| {
                cmd::output("system_profiler", &["SPAudioDataType"])
                    .ok()
                    .and_then(|t| parse_default_output(&t))
                    .unwrap_or_default()
            });
            AudioState { volume, muted, device }
        })
    }

    fn set_volume(&self, volume: f32) -> Result<()> {
        let volume = volume.clamp(0.0, 1.0);
        Self::osascript(&format!("set volume output volume {}", (volume * 100.0).round() as u32))?;
        self.state.update(|s| s.volume = volume);
        Ok(())
    }

    fn set_muted(&self, muted: bool) -> Result<()> {
        Self::osascript(&format!("set volume output muted {muted}"))?;
        self.state.update(|s| s.muted = muted);
        Ok(())
    }

    fn outputs(&self) -> Result<Vec<AudioOutput>> {
        let current = switch_audio(&["-c", "-t", "output"])?;
        Ok(parse_switch_audio(&switch_audio(&["-a", "-t", "output"])?, &current))
    }

    fn set_output(&self, id: &str) -> Result<()> {
        switch_audio(&["-t", "output", "-s", id])?;
        self.device.invalidate();
        self.state.invalidate();
        Ok(())
    }
}

fn switch_audio(args: &[&str]) -> Result<String> {
    cmd::output("SwitchAudioSource", args).map_err(|e| match e {
        PlatformError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            PlatformError::Unsupported("choosing the audio output without SwitchAudioSource")
        }
        e => e,
    })
}

fn parse_switch_audio(list: &str, current: &str) -> Vec<AudioOutput> {
    let name = |line: &str| line.trim().trim_end_matches(" (output)").to_owned();
    let current = name(current);
    list.lines()
        .map(name)
        .filter(|n| !n.is_empty())
        .map(|n| AudioOutput { default: n == current, id: n.clone(), name: n })
        .collect()
}

fn parse_volume_settings(text: &str) -> Option<(f32, bool)> {
    let mut volume = None;
    let mut muted = None;
    for field in text.trim().split(',') {
        let (key, value) = field.split_once(':')?;
        match key.trim() {
            "output volume" => volume = Some(value.trim().parse::<f32>().map_or(0.0, |v| (v / 100.0).clamp(0.0, 1.0))),
            "output muted" => muted = Some(value.trim() == "true"),
            _ => {}
        }
    }
    Some((volume?, muted.unwrap_or(false)))
}

fn parse_default_output(text: &str) -> Option<String> {
    let mut current: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "Default Output Device: Yes" {
            return current.map(str::to_owned);
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 8
            && let Some(name) = trimmed.strip_suffix(':')
        {
            current = Some(name);
        }
    }
    None
}

struct MacDisplay;

impl Display for MacDisplay {
    fn brightness(&self) -> Option<f32> {
        None
    }

    fn set_brightness(&self, _value: f32) -> Result<()> {
        Err(PlatformError::Unsupported("setting display brightness on macOS"))
    }

    fn set_wallpaper(&self, _path: &Path) -> Result<()> {
        Err(PlatformError::Unsupported("changing the macOS desktop picture"))
    }

    fn screenshot(&self, mode: ScreenshotMode, path: &Path) -> Result<()> {
        let path = path.to_str().ok_or_else(|| PlatformError::Command("screenshot path is not valid UTF-8".into()))?;
        let (args, timeout): (&[&str], _) = match mode {
            ScreenshotMode::Screen => (&["-x", path], cmd::SHORT),
            ScreenshotMode::Window => (&["-x", "-W", path], SHOT_TIMEOUT),
            ScreenshotMode::Area => (&["-x", "-i", path], SHOT_TIMEOUT),
        };
        cmd::interactive("screencapture", args, timeout)?;
        match std::fs::metadata(path) {
            Ok(m) if m.len() > 0 => Ok(()),
            _ => Err(PlatformError::Cancelled),
        }
    }

    fn idle_time(&self) -> Option<Duration> {
        cmd::output("ioreg", &["-c", "IOHIDSystem", "-d", "4"]).ok().and_then(|t| parse_hid_idle(&t))
    }
}

struct HardwarePort {
    name: String,
    device: String,
}

struct MacNetwork {
    state: Cached<NetworkState>,
}

impl Default for MacNetwork {
    fn default() -> Self {
        MacNetwork { state: Cached::new(NETWORK_TTL) }
    }
}

impl MacNetwork {
    fn ports() -> Vec<HardwarePort> {
        cmd::output("networksetup", &["-listallhardwareports"]).map(|t| parse_hardware_ports(&t)).unwrap_or_default()
    }

    fn wifi_device(ports: &[HardwarePort]) -> Option<&str> {
        ports.iter().find(|p| p.name == "Wi-Fi" || p.name == "AirPort").map(|p| p.device.as_str())
    }

    fn wifi_powered(device: &str) -> bool {
        cmd::output("networksetup", &["-getairportpower", device]).is_ok_and(|t| t.trim_end().ends_with(": On"))
    }

    fn read_state() -> NetworkState {
        let ports = Self::ports();
        let wifi = Self::wifi_device(&ports);
        let wifi_enabled = wifi.is_some_and(Self::wifi_powered);
        let ifaces = cmd::output("ifconfig", &[]).map(|t| ifconfig::parse(&t)).unwrap_or_default();
        let address = |dev: &str| ifaces.iter().find(|i| i.name == dev && i.is_up()).and_then(|i| i.inet.clone());

        if let Some(dev) = wifi.filter(|_| wifi_enabled)
            && let Some(summary) = cmd::output("ipconfig", &["getsummary", dev]).ok()
            && let Some(ssid) = parse_summary_ssid(&summary)
        {
            return NetworkState {
                wifi_enabled,
                link: Some(Link {
                    kind: LinkKind::Wifi,
                    interface: dev.to_owned(),
                    name: ssid.unwrap_or_else(|| dev.to_owned()),
                    signal: None,
                    address: address(dev),
                }),
            };
        }

        let ethernet = ifaces.iter().find(|i| {
            i.name.starts_with("en") && Some(i.name.as_str()) != wifi && i.is_up() && i.is_linked() && i.inet.is_some()
        });
        let link = ethernet.map(|i| Link {
            kind: LinkKind::Ethernet,
            interface: i.name.clone(),
            name: ports.iter().find(|p| p.device == i.name).map_or_else(|| "Ethernet".to_owned(), |p| p.name.clone()),
            signal: None,
            address: i.inet.clone(),
        });
        NetworkState { wifi_enabled, link }
    }
}

impl Network for MacNetwork {
    fn state(&self) -> NetworkState {
        self.state.get(Self::read_state)
    }

    fn scan(&self) -> Vec<WifiNetwork> {
        let ports = Self::ports();
        let Some(dev) = Self::wifi_device(&ports) else { return Vec::new() };
        let Ok(summary) = cmd::output("ipconfig", &["getsummary", dev]) else { return Vec::new() };
        let Some(ssid) = parse_summary_ssid(&summary) else { return Vec::new() };
        let security = summary_value(&summary, "Security").map_or(WifiSecurity::Open, mac_security);
        vec![WifiNetwork {
            ssid: ssid.unwrap_or_else(|| dev.to_owned()),
            signal: 0,
            security,
            connected: true,
            saved: true,
        }]
    }

    fn set_wifi_enabled(&self, enabled: bool) -> Result<()> {
        let ports = Self::ports();
        let dev =
            Self::wifi_device(&ports).ok_or(PlatformError::Unsupported("Wi-Fi on a Mac without Wi-Fi hardware"))?;
        let out = cmd::output("networksetup", &["-setairportpower", dev, if enabled { "on" } else { "off" }])?;
        self.state.invalidate();

        if out.contains("Error") {
            return Err(PlatformError::Command(format!("networksetup: {}", out.trim())));
        }
        Ok(())
    }

    fn connect(&self, ssid: &str, passphrase: Option<&str>) -> Result<()> {
        let ports = Self::ports();
        let dev =
            Self::wifi_device(&ports).ok_or(PlatformError::Unsupported("Wi-Fi on a Mac without Wi-Fi hardware"))?;
        let mut args = vec!["-setairportnetwork", dev, ssid];
        args.extend(passphrase.filter(|p| !p.is_empty()));
        let out = cmd::output_within("networksetup", &args, JOIN_TIMEOUT)?;
        self.state.invalidate();
        if out.trim().is_empty() {
            Ok(())
        } else {
            Err(PlatformError::Command(format!("networksetup: {}", out.trim())))
        }
    }

    fn forget(&self, ssid: &str) -> Result<()> {
        let ports = Self::ports();
        let dev =
            Self::wifi_device(&ports).ok_or(PlatformError::Unsupported("Wi-Fi on a Mac without Wi-Fi hardware"))?;
        let out = cmd::output("networksetup", &["-removepreferredwirelessnetwork", dev, ssid])?;
        self.state.invalidate();
        if out.contains("Error") {
            return Err(PlatformError::Command(format!("networksetup: {}", out.trim())));
        }
        Ok(())
    }
}

fn parse_hardware_ports(text: &str) -> Vec<HardwarePort> {
    let mut ports = Vec::new();
    let mut name = None;
    for line in text.lines() {
        if let Some(n) = line.strip_prefix("Hardware Port: ") {
            name = Some(n.trim().to_owned());
        } else if let Some(dev) = line.strip_prefix("Device: ")
            && let Some(name) = name.take()
        {
            ports.push(HardwarePort { name, device: dev.trim().to_owned() });
        }
    }
    ports
}

fn parse_hid_idle(text: &str) -> Option<Duration> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        key.trim_end().ends_with("\"HIDIdleTime\"").then(|| value.trim().parse().ok().map(Duration::from_nanos))?
    })
}

fn summary_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (k, v) = line.trim().split_once(" : ")?;
        (k == key).then(|| v.trim())
    })
}

fn mac_security(value: &str) -> WifiSecurity {
    let v = value.to_ascii_uppercase();
    let has = |k| v.contains(k);
    if has("ENTERPRISE") || has("EAP") || has("8021X") {
        WifiSecurity::Enterprise
    } else if has("OWE") {
        WifiSecurity::Owe
    } else if has("TRANSITION") || has("WPA2") && has("WPA3") {
        WifiSecurity::PskSae
    } else if has("WPA3") || has("SAE") {
        WifiSecurity::Sae
    } else if has("WPA") || has("PSK") || has("PERSONAL") {
        WifiSecurity::Psk
    } else if has("WEP") {
        WifiSecurity::Wep
    } else {
        WifiSecurity::Open
    }
}

fn parse_summary_ssid(text: &str) -> Option<Option<String>> {
    let ssid = summary_value(text, "SSID")?;
    Some((ssid != "<redacted>" && !ssid.is_empty()).then(|| ssid.to_owned()))
}

struct NoWindowManager;

impl WindowManager for NoWindowManager {
    fn workspaces(&self) -> Result<Vec<WorkspaceInfo>> {
        Err(PlatformError::Unsupported("bspwm workspaces on macOS"))
    }

    fn focus_workspace(&self, _index: u32) -> Result<()> {
        Err(PlatformError::Unsupported("bspwm workspaces on macOS"))
    }

    fn watch(&self, _on_change: &mut dyn FnMut(crate::WmEvent)) -> Result<()> {
        Err(PlatformError::Unsupported("bspwm events on macOS"))
    }

    fn set_border_colors(&self, _normal: &str, _focused: &str) -> Result<()> {
        Err(PlatformError::Unsupported("bspwm border colours on macOS"))
    }
}

struct MacApps;

impl MacApps {
    fn dirs() -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> =
            ["/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities"]
                .into_iter()
                .map(PathBuf::from)
                .collect();
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Applications"));
        }
        dirs
    }
}

impl Apps for MacApps {
    fn applications(&self) -> Vec<AppEntry> {
        let mut apps: Vec<AppEntry> = Vec::new();
        for dir in Self::dirs() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "app") {
                    continue;
                }
                let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
                if apps.iter().any(|a| a.name == name) {
                    continue;
                }
                let bundle = path.to_string_lossy().into_owned();
                apps.push(AppEntry { id: bundle.clone(), name: name.to_owned(), exec: bundle, ..AppEntry::default() });
            }
        }
        apps.sort_by_cached_key(|a| a.name.to_lowercase());
        apps
    }

    fn launch(&self, app: &AppEntry) -> Result<()> {
        if app.exec.ends_with(".app") {
            cmd::run("open", &["-a", &app.exec])
        } else {
            cmd::spawn_shell_detached(&app.exec)
        }
    }

    fn open(&self, target: &Path) -> Result<()> {
        let target = target.to_str().ok_or_else(|| PlatformError::Command("path is not valid UTF-8".into()))?;
        cmd::run("open", &[target])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_states() {
        let held = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=23396451)\t80%; AC attached; not charging present: true\n";
        let b = parse_pmset_batt(held).unwrap();
        assert_eq!((b.percent, b.state, b.minutes_remaining, b.ac_online), (80.0, BatteryState::Unknown, None, true));

        let discharging = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=4653155)\t76%; discharging; 4:32 remaining present: true\n";
        let b = parse_pmset_batt(discharging).unwrap();
        assert_eq!((b.state, b.minutes_remaining, b.ac_online), (BatteryState::Discharging, Some(272), false));

        let charging =
            "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t41%; charging; (no estimate) present: true\n";
        let b = parse_pmset_batt(charging).unwrap();
        assert_eq!((b.state, b.minutes_remaining), (BatteryState::Charging, None));

        let full =
            "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true\n";
        assert_eq!(parse_pmset_batt(full).unwrap().state, BatteryState::Full);
    }

    #[test]
    fn desktop_macs_have_no_battery() {
        assert_eq!(parse_pmset_batt("Now drawing from 'AC Power'\n"), None);
        assert_eq!(
            parse_pmset_batt(
                "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t0%; AC attached; not charging present: false\n"
            ),
            None
        );
    }

    #[test]
    fn power_modes() {
        assert_eq!(parse_power_mode(" standby 1\n lowpowermode         0\n womp 1\n"), PowerProfile::Balanced);
        assert_eq!(parse_power_mode(" lowpowermode         1\n"), PowerProfile::Saver);
        assert_eq!(parse_power_mode(" powermode            2\n"), PowerProfile::Performance);
    }

    #[test]
    fn switch_audio_outputs() {
        let list = "MacBook Air Speakers\nLG UltraFine Display Audio (output)\n\n";
        let outs = parse_switch_audio(list, "LG UltraFine Display Audio\n");
        assert_eq!(
            outs.iter().map(|o| (o.id.as_str(), o.default)).collect::<Vec<_>>(),
            [("MacBook Air Speakers", false), ("LG UltraFine Display Audio", true)]
        );
    }

    #[test]
    fn volume_settings() {
        let text = "output volume:71, input volume:53, alert volume:100, output muted:false\n";
        assert_eq!(parse_volume_settings(text), Some((0.71, false)));
        let text = "output volume:missing value, input volume:missing value, alert volume:100, output muted:true";
        assert_eq!(parse_volume_settings(text), Some((0.0, true)));
        assert_eq!(parse_volume_settings("garbage"), None);
    }

    #[test]
    fn default_output_device() {
        let text = "Audio:\n\n    Devices:\n\n        MacBook Air Microphone:\n\n          Default Input Device: Yes\n          Input Channels: 1\n\n        MacBook Air Speakers:\n\n          Default Output Device: Yes\n          Manufacturer: Apple Inc.\n";
        assert_eq!(parse_default_output(text).as_deref(), Some("MacBook Air Speakers"));
        assert_eq!(parse_default_output("Audio:\n"), None);
    }

    #[test]
    fn hardware_ports_and_summary() {
        let ports = parse_hardware_ports(
            "\nHardware Port: Ethernet Adapter (en3)\nDevice: en3\nEthernet Address: 2e:e6\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: 84:94\n\nVLAN Configurations\n===================\n",
        );
        assert_eq!(ports.len(), 2);
        assert_eq!(MacNetwork::wifi_device(&ports), Some("en0"));
        assert_eq!(ports[0].name, "Ethernet Adapter (en3)");

        let redacted = "<dictionary> {\n  BSSID : <redacted>\n  IPv4 : <array> {\n  }\n  SSID : <redacted>\n  Security : WPA2_PSK\n}\n";
        assert_eq!(parse_summary_ssid(redacted), Some(None));
        assert_eq!(summary_value(redacted, "Security"), Some("WPA2_PSK"));
        let kinds = ["WPA2_PSK", "WPA3_SAE", "WPA3_Transition", "WPA2_Enterprise", "WEP", "None", "OWE"];
        assert_eq!(
            kinds.map(mac_security),
            [
                WifiSecurity::Psk,
                WifiSecurity::Sae,
                WifiSecurity::PskSae,
                WifiSecurity::Enterprise,
                WifiSecurity::Wep,
                WifiSecurity::Open,
                WifiSecurity::Owe
            ]
        );
        assert_eq!(parse_summary_ssid("<dictionary> {\n  SSID : home net\n}\n"), Some(Some("home net".into())));
        assert_eq!(parse_summary_ssid("<dictionary> {\n  InterfaceType : WiFi\n}\n"), None);
    }

    #[test]
    fn hid_idle_time() {
        let text = "    | |   \"HIDIdleTime\" = 2500000000\n    | |   \"HIDIdleTimeOther\" = 7\n";
        assert_eq!(parse_hid_idle(text), Some(Duration::from_millis(2500)));
        assert_eq!(parse_hid_idle("    \"HIDIdleTime\" = abc\n"), None);
        assert_eq!(parse_hid_idle("nothing here\n"), None);
    }
}
