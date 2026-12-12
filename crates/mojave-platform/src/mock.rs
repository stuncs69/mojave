use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use mojave_core::config::{PowerProfile, ScreenshotMode};
use mojave_core::rng::Rng;
use mojave_core::system::{
    AppEntry, AudioOutput, AudioState, BatteryInfo, BatteryState, DiskInfo, HostInfo, Link, LinkKind, NetworkState,
    ProcessInfo, SystemSample, WifiNetwork, WifiSecurity, WindowInfo, WorkspaceInfo,
};
use mojave_core::system::{Geometry, OutputInfo, OutputMode, PointerDevice, PointerFeatures, Resolution};

use crate::media::Volume;
use crate::mime_apps::Defaults;
use crate::{
    Apps, Audio, Display, Network, Platform, PlatformError, Power, Result, SessionAction, Signal, SystemMonitor,
    WindowManager,
};
use crate::{DefaultApps, Media};
use crate::{Input, layout};

#[cfg(unix)]
fn live_x11() -> Result<()> {
    if std::env::var_os("MOJAVE_X11").is_some_and(|v| v == "1") {
        Ok(())
    } else {
        Err(PlatformError::Unsupported("a live X display (set MOJAVE_X11=1 to use $DISPLAY with the mock platform)"))
    }
}

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;
const THREADS: usize = 8;
const WORKSPACES: u32 = 5;

struct Proc {
    pid: u32,
    name: &'static str,
    user: &'static str,
    base_cpu: f32,
    memory: u64,
    command: &'static str,
}

const PROCESSES: &[Proc] = &[
    Proc {
        pid: 1204,
        name: "Xorg",
        user: "root",
        base_cpu: 3.0,
        memory: 142 * MIB,
        command: "/usr/local/bin/Xorg :0 vt9",
    },
    Proc { pid: 1288, name: "bspwm", user: "tim", base_cpu: 0.2, memory: 6 * MIB, command: "bspwm" },
    Proc {
        pid: 1290,
        name: "sxhkd",
        user: "tim",
        base_cpu: 0.0,
        memory: 4 * MIB,
        command: "sxhkd -c ~/.config/mojave/sxhkdrc",
    },
    Proc {
        pid: 1292,
        name: "picom",
        user: "tim",
        base_cpu: 1.4,
        memory: 38 * MIB,
        command: "picom --config ~/.config/mojave/picom.conf",
    },
    Proc { pid: 1295, name: "mojaved", user: "tim", base_cpu: 0.3, memory: 9 * MIB, command: "mojaved" },
    Proc { pid: 1301, name: "mojave-shell", user: "tim", base_cpu: 1.1, memory: 58 * MIB, command: "mojave-shell" },
    Proc {
        pid: 1544,
        name: "firefox",
        user: "tim",
        base_cpu: 11.0,
        memory: 1310 * MIB,
        command: "/usr/local/lib/firefox/firefox",
    },
    Proc {
        pid: 1561,
        name: "firefox",
        user: "tim",
        base_cpu: 4.0,
        memory: 520 * MIB,
        command: "/usr/local/lib/firefox/firefox -contentproc",
    },
    Proc { pid: 1622, name: "alacritty", user: "tim", base_cpu: 0.3, memory: 48 * MIB, command: "alacritty" },
    Proc { pid: 1630, name: "nvim", user: "tim", base_cpu: 0.6, memory: 44 * MIB, command: "nvim src/main.rs" },
    Proc { pid: 1702, name: "rust-analyzer", user: "tim", base_cpu: 6.0, memory: 780 * MIB, command: "rust-analyzer" },
    Proc {
        pid: 812,
        name: "powerd",
        user: "root",
        base_cpu: 0.0,
        memory: 2 * MIB,
        command: "/usr/sbin/powerd -a hiadaptive -b adaptive",
    },
    Proc { pid: 790, name: "devd", user: "root", base_cpu: 0.0, memory: 3 * MIB, command: "/sbin/devd" },
    Proc {
        pid: 744,
        name: "wpa_supplicant",
        user: "root",
        base_cpu: 0.1,
        memory: 5 * MIB,
        command: "/usr/sbin/wpa_supplicant -i wlan0",
    },
    Proc {
        pid: 760,
        name: "dbus-daemon",
        user: "tim",
        base_cpu: 0.0,
        memory: 4 * MIB,
        command: "dbus-daemon --session",
    },
    Proc { pid: 1810, name: "cargo", user: "tim", base_cpu: 0.0, memory: 210 * MIB, command: "cargo build --release" },
];

const NETWORKS: &[(&str, u8, WifiSecurity)] = &[
    ("mojave-lab", 74, WifiSecurity::PskSae),
    ("guest-5g", 58, WifiSecurity::Open),
    ("print-shop", 41, WifiSecurity::Psk),
    ("library", 36, WifiSecurity::Owe),
    ("campus", 30, WifiSecurity::Enterprise),
    ("cafe-annex", 23, WifiSecurity::Sae),
    ("attic", 12, WifiSecurity::Wep),
];

const STALE: &str = "wrong";

const SOUND_OUTPUTS: [(&str, &str); 3] =
    [("pcm0", "Realtek ALC257 Speakers"), ("pcm1", "HDMI · LG UltraFine"), ("pcm2", "Jabra Evolve2 USB Headset")];

const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0b, 0x49,
    0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0xe9, 0xfa, 0xdc, 0xd8, 0x00,
    0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

struct State {
    rng: Rng,
    tick: u64,
    cores: [f32; THREADS],
    burst: u32,
    memory_used: f32,
    rx: f32,
    tx: f32,
    battery: f32,
    charging: bool,
    volume: f32,
    muted: bool,
    output: usize,
    brightness: f32,
    wifi: bool,
    ssid: Option<String>,
    saved: Vec<(String, Option<String>)>,
    profile: PowerProfile,
    killed: Vec<u32>,
    focused_ws: u32,
    window_focus: Vec<u64>,
    outputs: Vec<OutputInfo>,
}

#[derive(Clone)]
pub struct Mock(Arc<Mutex<State>>);

impl Mock {
    pub fn new(seed: u64) -> Self {
        Mock(Arc::new(Mutex::new(State {
            rng: Rng::new(seed),
            tick: 0,
            cores: [8.0; THREADS],
            burst: 0,
            memory_used: 5.1 * GIB as f32,
            rx: 40_000.0,
            tx: 6_000.0,
            battery: 78.0,
            charging: false,
            volume: 0.62,
            muted: false,
            output: 0,
            brightness: 0.7,
            wifi: true,
            ssid: Some(NETWORKS[0].0.into()),
            saved: vec![
                (NETWORKS[0].0.into(), Some("correct horse".into())),
                ("cafe-annex".into(), Some(STALE.into())),
            ],
            profile: PowerProfile::Balanced,
            killed: Vec::new(),
            focused_ws: 0,
            window_focus: MOCK_WINDOWS.iter().map(|w| w.0).collect(),
            outputs: mock_outputs(),
        })))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn platform() -> Platform {
    let m = Mock::new(0x7480);
    Platform {
        name: "mock",
        system: Arc::new(m.clone()),
        power: Arc::new(m.clone()),
        audio: Arc::new(m.clone()),
        display: Arc::new(m.clone()),
        network: Arc::new(m.clone()),
        wm: Arc::new(m.clone()),
        apps: Arc::new(m.clone()),
        input: Arc::new(m),
        media: Arc::new(MockMedia::default()),
        default_apps: Arc::new(MockDefaultApps::default()),
    }
}

fn mock_outputs() -> Vec<OutputInfo> {
    let output = |name: &str, primary: bool, x: Option<i32>, sizes: &[(u32, u32)]| {
        let modes: Vec<OutputMode> = sizes
            .iter()
            .enumerate()
            .map(|(i, &(width, height))| OutputMode {
                size: Resolution { width, height },
                current: i == 0,
                preferred: i == 0,
            })
            .collect();
        let (width, height) = sizes.first().copied().unwrap_or_default();
        let geometry = x.map(|x| Geometry { x, y: 0, width, height });
        OutputInfo { name: name.into(), connected: !sizes.is_empty(), primary, geometry, modes }
    };
    vec![
        output("eDP-1", true, Some(0), &[(1920, 1080), (1680, 1050), (1600, 900), (1280, 720)]),
        output("DP-1", false, None, &[]),
        output("HDMI-1", false, Some(1920), &[(2560, 1440), (1920, 1080), (1680, 1050), (1280, 720), (1024, 768)]),
    ]
}

impl SystemMonitor for Mock {
    fn host(&self) -> HostInfo {
        HostInfo {
            hostname: "t480".into(),
            os: "FreeBSD 14.3-RELEASE".into(),
            kernel: "14.3-RELEASE GENERIC amd64".into(),
            machine: "ThinkPad T480".into(),
            cpu_model: "Intel Core i5-8350U @ 1.70GHz".into(),
            cpu_threads: THREADS as u32,
            memory_total: 16 * GIB,
            simulated: true,
        }
    }

    fn sample(&self) -> SystemSample {
        let mut s = self.lock();
        s.tick += 1;
        if s.burst == 0 && s.rng.below(40) == 0 {
            s.burst = 6 + s.rng.below(10);
        }
        let busy = s.burst > 0;
        s.burst = s.burst.saturating_sub(1);
        let profile_scale = match s.profile {
            PowerProfile::Saver => 0.8,
            PowerProfile::Balanced => 1.0,
            PowerProfile::Performance => 1.1,
        };
        for i in 0..THREADS {
            let target =
                if busy { s.rng.range(70.0, 98.0) } else { s.rng.range(2.0, 18.0) + if i == 0 { 6.0 } else { 0.0 } };
            let cur = s.cores[i];
            s.cores[i] = (cur + (target - cur) * 0.45).clamp(0.0, 100.0);
        }
        let cpu_total = s.cores.iter().sum::<f32>() / THREADS as f32;
        let mem_target = if busy { 7.4 } else { 5.0 } * GIB as f32;
        s.memory_used += (mem_target - s.memory_used) * 0.15 + s.rng.range(-30.0, 30.0) * MIB as f32;
        let rx_target = if s.rng.below(12) == 0 { s.rng.range(1.5e6, 4.2e6) } else { s.rng.range(8e3, 9e4) };
        let tx_target = s.rng.range(2e3, 3e4) + if s.rng.below(20) == 0 { 6e5 } else { 0.0 };
        s.rx += (rx_target - s.rx) * 0.5;
        s.tx += (tx_target - s.tx) * 0.5;
        if !s.wifi {
            s.rx = 0.0;
            s.tx = 0.0;
        }

        if s.charging {
            s.battery += 0.25;
            if s.battery >= 100.0 {
                s.battery = 100.0;
                s.charging = false;
            }
        } else {
            s.battery -= if busy { 0.12 } else { 0.05 };
            if s.battery <= 12.0 {
                s.charging = true;
            }
        }
        let freq = 1700.0 + cpu_total * 20.0 * profile_scale;
        SystemSample {
            cpu_total,
            cpu_cores: s.cores.to_vec(),
            cpu_freq_mhz: Some(freq as u32),
            memory_used: s.memory_used as u64,
            memory_total: 16 * GIB,
            swap_used: 0,
            swap_total: 4 * GIB,
            load: [cpu_total / 100.0 * THREADS as f32 * 0.6, cpu_total / 100.0 * 4.0, 0.9],
            uptime_secs: 3 * 3600 + 17 * 60 + s.tick * 2,
            net_rx_bps: s.rx as u64,
            net_tx_bps: s.tx as u64,
            temperature_c: Some(41.0 + cpu_total * 0.38),
            disks: vec![
                DiskInfo { mount: "/".into(), filesystem: "zfs".into(), used: 96 * GIB, total: 220 * GIB },
                DiskInfo { mount: "/home".into(), filesystem: "zfs".into(), used: 141 * GIB, total: 220 * GIB },
            ],
        }
    }

    fn processes(&self, limit: usize) -> Vec<ProcessInfo> {
        let mut s = self.lock();
        let busy = s.burst > 0;
        let mut out: Vec<ProcessInfo> = Vec::with_capacity(PROCESSES.len());
        for p in PROCESSES {
            if s.killed.contains(&p.pid) {
                continue;
            }
            let mut cpu = p.base_cpu * s.rng.range(0.6, 1.4);
            if p.name == "cargo" {
                cpu = if busy { s.rng.range(380.0, 640.0) } else { 0.0 };
            }
            out.push(ProcessInfo {
                pid: p.pid,
                name: p.name.into(),
                user: Some(p.user.into()),
                cpu,
                memory: p.memory,
                command: p.command.into(),
            });
        }
        out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        out.truncate(limit);
        out
    }

    fn signal(&self, pid: u32, _signal: Signal) -> Result<()> {
        let mut s = self.lock();
        if PROCESSES.iter().any(|p| p.pid == pid) && !s.killed.contains(&pid) {
            s.killed.push(pid);
            Ok(())
        } else {
            Err(PlatformError::Command(format!("kill: {pid}: No such process")))
        }
    }
}

impl Power for Mock {
    fn battery(&self) -> Option<BatteryInfo> {
        let s = self.lock();
        let (state, minutes) = if s.charging {
            (BatteryState::Charging, ((100.0 - s.battery) * 1.1) as u32)
        } else if s.battery >= 99.5 {
            (BatteryState::Full, 0)
        } else {
            (BatteryState::Discharging, (s.battery * 4.2) as u32)
        };
        Some(BatteryInfo {
            percent: s.battery,
            state,
            minutes_remaining: (minutes > 0).then_some(minutes),
            ac_online: s.charging,
        })
    }

    fn profile(&self) -> PowerProfile {
        self.lock().profile
    }

    fn set_profile(&self, profile: PowerProfile) -> Result<()> {
        self.lock().profile = profile;
        Ok(())
    }

    fn session(&self, _action: SessionAction) -> Result<()> {
        Ok(())
    }
}

impl Audio for Mock {
    fn state(&self) -> AudioState {
        let s = self.lock();
        let (id, name) = SOUND_OUTPUTS[s.output];
        AudioState { volume: s.volume, muted: s.muted, device: format!("{name} ({id})") }
    }

    fn set_volume(&self, volume: f32) -> Result<()> {
        self.lock().volume = volume.clamp(0.0, 1.0);
        Ok(())
    }

    fn set_muted(&self, muted: bool) -> Result<()> {
        self.lock().muted = muted;
        Ok(())
    }

    fn outputs(&self) -> Result<Vec<AudioOutput>> {
        let current = self.lock().output;
        Ok(SOUND_OUTPUTS
            .iter()
            .enumerate()
            .map(|(i, (id, name))| AudioOutput { id: (*id).into(), name: (*name).into(), default: i == current })
            .collect())
    }

    fn set_output(&self, id: &str) -> Result<()> {
        let i = SOUND_OUTPUTS
            .iter()
            .position(|(o, _)| *o == id)
            .ok_or_else(|| PlatformError::Command(format!("{id} is not a sound device")))?;
        self.lock().output = i;
        Ok(())
    }
}

impl Display for Mock {
    fn brightness(&self) -> Option<f32> {
        Some(self.lock().brightness)
    }

    fn set_brightness(&self, value: f32) -> Result<()> {
        self.lock().brightness = value.clamp(0.05, 1.0);
        Ok(())
    }

    #[cfg(unix)]
    fn screen(&self) -> Result<mojave_core::system::Screen> {
        live_x11()?;
        crate::x11::screen()
    }

    #[cfg(unix)]
    fn root_canvas(&self) -> Result<Box<dyn crate::RootCanvas>> {
        live_x11()?;
        crate::x11::canvas()
    }

    #[cfg(unix)]
    fn screen_saver_active(&self) -> Option<bool> {
        live_x11().ok()?;
        crate::x11::screen_saver_active()
    }

    #[cfg(unix)]
    fn watch_screen(&self, on_change: &mut dyn FnMut()) -> Result<()> {
        live_x11()?;
        crate::x11::watch_screen(on_change)
    }

    fn screenshot(&self, _mode: ScreenshotMode, path: &Path) -> Result<()> {
        std::fs::write(path, PNG_1X1)?;
        Ok(())
    }

    fn outputs(&self, _probe: bool) -> Result<Vec<OutputInfo>> {
        Ok(self.lock().outputs.clone())
    }

    fn apply_outputs(&self, config: &mojave_core::config::Displays) -> Result<()> {
        let mut s = self.lock();
        let plans = layout::plan(&s.outputs, config).map_err(PlatformError::Command)?;
        layout::simulate(&mut s.outputs, &plans);
        Ok(())
    }
}

impl Input for Mock {
    fn pointers(&self) -> Result<Vec<PointerDevice>> {
        let all = PointerFeatures {
            tap_to_click: true,
            natural_scrolling: true,
            pointer_speed: true,
            disable_while_typing: true,
        };
        let mouse = PointerFeatures { natural_scrolling: true, pointer_speed: true, ..Default::default() };
        Ok(vec![
            PointerDevice { id: 11, name: "SynPS/2 Synaptics TouchPad".into(), touchpad: true, features: all },
            PointerDevice { id: 14, name: "Logitech USB Receiver Mouse".into(), touchpad: false, features: mouse },
        ])
    }

    fn apply(&self, _config: &mojave_core::config::Input) -> Result<()> {
        Ok(())
    }
}

impl Network for Mock {
    fn state(&self) -> NetworkState {
        let s = self.lock();
        let link = s.ssid.as_ref().filter(|_| s.wifi).map(|ssid| Link {
            kind: LinkKind::Wifi,
            interface: "wlan0".into(),
            name: ssid.clone(),
            signal: NETWORKS.iter().find(|n| n.0 == ssid).map(|n| n.1),
            address: Some("192.168.40.23".into()),
        });
        NetworkState { wifi_enabled: s.wifi, link }
    }

    fn scan(&self) -> Vec<WifiNetwork> {
        let s = self.lock();
        if !s.wifi {
            return Vec::new();
        }
        NETWORKS
            .iter()
            .map(|&(ssid, signal, security)| WifiNetwork {
                ssid: ssid.into(),
                signal,
                security,
                connected: s.ssid.as_deref() == Some(ssid),
                saved: s.saved.iter().any(|x| x.0 == ssid),
            })
            .collect()
    }

    fn set_wifi_enabled(&self, enabled: bool) -> Result<()> {
        let mut s = self.lock();
        s.wifi = enabled;
        if enabled && s.ssid.is_none() {
            s.ssid = Some(NETWORKS[0].0.into());
        }
        Ok(())
    }

    fn connect(&self, ssid: &str, passphrase: Option<&str>) -> Result<()> {
        let mut s = self.lock();
        if !s.wifi {
            return Err(PlatformError::Command("Wi-Fi is off".into()));
        }
        let Some(&(_, _, security)) = NETWORKS.iter().find(|n| n.0 == ssid) else {
            return Err(PlatformError::Command(format!("network `{ssid}` not in range")));
        };
        let passphrase = passphrase.filter(|p| !p.is_empty());
        let saved = s.saved.iter().position(|x| x.0 == ssid);
        if saved.is_none()
            && let Some(why) = security.unsupported()
        {
            return Err(PlatformError::Command(format!("`{ssid}` {why}")));
        }
        let password = match (security.needs_password(), passphrase, saved) {
            (false, ..) => None,
            (true, Some(p), _) => Some(p.to_owned()),
            (true, None, Some(i)) => s.saved[i].1.clone(),
            (true, None, None) => return Err(PlatformError::Command(format!("`{ssid}` needs a password"))),
        };
        if password.as_deref() == Some(STALE) {
            return Err(PlatformError::Command(if passphrase.is_some() {
                format!("Couldn't join `{ssid}`. Check the password and try again.")
            } else {
                format!("Couldn't join `{ssid}`.")
            }));
        }
        match saved {
            Some(i) => s.saved[i].1 = password,
            None => s.saved.push((ssid.into(), password)),
        }
        s.ssid = Some(ssid.into());
        Ok(())
    }

    fn forget(&self, ssid: &str) -> Result<()> {
        let mut s = self.lock();
        s.saved.retain(|x| x.0 != ssid);
        if s.ssid.as_deref() == Some(ssid) {
            s.ssid = None;
        }
        Ok(())
    }
}

impl WindowManager for Mock {
    fn workspaces(&self) -> Result<Vec<WorkspaceInfo>> {
        let focused = self.lock().focused_ws;
        Ok((0..WORKSPACES)
            .map(|i| WorkspaceInfo {
                index: i,
                name: (i + 1).to_string(),
                occupied: i < 3,
                focused: i == focused,
                urgent: false,
            })
            .collect())
    }

    fn focus_workspace(&self, index: u32) -> Result<()> {
        if index >= WORKSPACES {
            return Err(PlatformError::Command(format!("no workspace {}", index + 1)));
        }
        let mut s = self.lock();
        s.focused_ws = index;
        let latest = s.window_focus.iter().position(|id| MOCK_WINDOWS.iter().any(|w| w.0 == *id && w.1 == index));
        if let Some(i) = latest {
            let id = s.window_focus.remove(i);
            s.window_focus.insert(0, id);
        }
        Ok(())
    }

    fn watch(&self, _on_change: &mut dyn FnMut(crate::WmEvent)) -> Result<()> {
        Err(PlatformError::Unsupported("window manager events in the simulation"))
    }

    fn windows(&self) -> Result<Vec<WindowInfo>> {
        let s = self.lock();
        let focused =
            s.window_focus.first().copied().filter(|id| MOCK_WINDOWS.iter().any(|w| w.0 == *id && w.1 == s.focused_ws));
        Ok(MOCK_WINDOWS
            .iter()
            .map(|&(id, desktop, title, class)| WindowInfo {
                id,
                desktop,
                title: title.into(),
                class: class.into(),
                focused: focused == Some(id),
                recency: s.window_focus.iter().position(|f| *f == id).unwrap_or(usize::MAX) as u32,
            })
            .collect())
    }

    fn focus_window(&self, id: u64) -> Result<()> {
        let Some(&(_, desktop, ..)) = MOCK_WINDOWS.iter().find(|w| w.0 == id) else {
            return Err(PlatformError::Command(format!("no window {id:#x}")));
        };
        let mut s = self.lock();
        s.focused_ws = desktop;
        s.window_focus.retain(|f| *f != id);
        s.window_focus.insert(0, id);
        Ok(())
    }

    fn set_border_colors(&self, _normal: &str, _focused: &str) -> Result<()> {
        Ok(())
    }
}

const MOCK_WINDOWS: [(u64, u32, &str, &str); 5] = [
    (0x0140_0003, 0, "mojave — ~/src/mojave", "Alacritty"),
    (0x0160_0021, 0, "Mojave Adaptive — Mozilla Firefox", "firefox"),
    (0x0180_0004, 1, "Files — Documents", "mojave-files"),
    (0x01a0_0012, 1, "notes.md — Visual Studio Code", "Code"),
    (0x01c0_0007, 2, "Untitled.xcf — GIMP", "Gimp"),
];

impl Apps for Mock {
    fn applications(&self) -> Vec<AppEntry> {
        [
            ("firefox", "Firefox", "Web Browser", "firefox %u", &["browser", "web"][..]),
            ("Alacritty", "Alacritty", "Terminal", "alacritty", &["shell", "console"][..]),
            ("gimp", "GIMP", "Image Editor", "gimp-2.10 %U", &["photo", "paint"][..]),
            ("mpv", "mpv", "Media Player", "mpv --player-operation-mode=pseudo-gui -- %U", &["video", "audio"][..]),
        ]
        .into_iter()
        .map(|(id, name, generic, exec, kw)| AppEntry {
            id: format!("{id}.desktop"),
            name: name.into(),
            generic_name: Some(generic.into()),
            comment: None,
            exec: exec.into(),
            icon: Some(id.into()),
            keywords: kw.iter().map(|s| (*s).into()).collect(),
            categories: Vec::new(),
            terminal: false,
            mime_types: Vec::new(),
        })
        .collect()
    }

    fn launch(&self, _app: &AppEntry) -> Result<()> {
        Err(PlatformError::Unsupported("launching applications in the simulation"))
    }

    fn open(&self, _target: &Path) -> Result<()> {
        Err(PlatformError::Unsupported("opening files in the simulation"))
    }
}

pub struct MockMedia(Mutex<Vec<Volume>>);

impl Default for MockMedia {
    fn default() -> Self {
        let root = std::env::temp_dir().join("mojave-preview-media");
        let volume = |key: &str, label: &str, device: &str, fstype: Option<&str>| Volume {
            path: root.join(key),
            label: label.into(),
            device: Some(device.into()),
            fstype: fstype.map(Into::into),
            mounted: fstype.is_some(),
        };
        MockMedia(Mutex::new(vec![
            volume("SANDISK", "SANDISK", "da0s1", Some("msdosfs")),
            volume("da1p1", "32 GB volume", "da1p1", None),
        ]))
    }
}

impl Media for MockMedia {
    fn volumes(&self) -> Result<Vec<Volume>> {
        let volumes = self.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for v in &volumes {
            if !v.path.is_dir() {
                std::fs::create_dir_all(v.path.join("Photos"))?;
                std::fs::write(v.path.join("README.txt"), "A simulated USB stick.\n")?;
            }
        }
        Ok(volumes)
    }

    fn eject(&self, volume: &Volume) -> Result<()> {
        let mut volumes = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let v = volumes
            .iter_mut()
            .find(|v| v.path == volume.path)
            .ok_or(PlatformError::Command("no such volume".into()))?;
        v.mounted = false;
        Ok(())
    }
}

pub struct MockDefaultApps(Mutex<Defaults>);

const BROWSER: &[&str] = &["text/html", "application/xhtml+xml", "x-scheme-handler/http", "x-scheme-handler/https"];
const IMAGES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/tiff"];
const VIDEO: &[&str] = &["video/mp4", "video/x-matroska", "video/webm", "video/mpeg", "video/quicktime"];
const AUDIO: &[&str] = &["audio/mpeg", "audio/flac", "audio/ogg", "audio/mp4"];

impl Default for MockDefaultApps {
    fn default() -> Self {
        let defaults = [
            ("text/html", "firefox.desktop"),
            ("x-scheme-handler/http", "firefox.desktop"),
            ("x-scheme-handler/https", "firefox.desktop"),
            ("inode/directory", "org.mojave.Files.desktop"),
            ("application/pdf", "org.pwmt.zathura.desktop"),
            ("video/mp4", "mpv.desktop"),
            ("text/plain", "gedit-legacy.desktop"),
        ];
        MockDefaultApps(Mutex::new(defaults.into_iter().map(|(m, a)| (m.into(), vec![a.into()])).collect()))
    }
}

impl DefaultApps for MockDefaultApps {
    fn handlers(&self) -> Vec<AppEntry> {
        let app = |id: &str, name: &str, categories: &[&str], mimes: &[&[&str]]| AppEntry {
            id: format!("{id}.desktop"),
            name: name.into(),
            exec: id.rsplit('.').next().unwrap_or(id).to_lowercase(),
            categories: categories.iter().map(|s| (*s).into()).collect(),
            mime_types: mimes.iter().flat_map(|m| m.iter()).map(|s| (*s).into()).collect(),
            ..AppEntry::default()
        };
        vec![
            app("alacritty", "Alacritty", &["System", "TerminalEmulator"], &[]),
            app("chromium-browser", "Chromium", &["Network", "WebBrowser"], &[BROWSER, &["application/pdf"]]),
            app("org.mojave.Files", "Files", &["System", "FileManager"], &[&["inode/directory"]]),
            app("firefox", "Firefox", &["Network", "WebBrowser"], &[BROWSER, &["application/pdf"]]),
            app("feh", "feh", &["Graphics", "Viewer"], &[IMAGES]),
            app("gimp", "GIMP", &["Graphics"], &[IMAGES, &["image/svg+xml"]]),
            app("mousepad", "Mousepad", &["Utility", "TextEditor"], &[&["text/plain", "text/markdown"]]),
            app("mpv", "mpv", &["AudioVideo"], &[VIDEO, AUDIO]),
            app("pcmanfm", "PCManFM", &["System", "FileManager"], &[&["inode/directory"]]),
            app("thunderbird", "Thunderbird", &["Network", "Email"], &[&["x-scheme-handler/mailto", "message/rfc822"]]),
            app("vlc", "VLC media player", &["AudioVideo"], &[VIDEO, AUDIO]),
            app("Alacritty", "Alacritty", &["System", "TerminalEmulator"], &[]),
            app("org.pwmt.zathura", "Zathura", &["Office", "Viewer"], &[&["application/pdf"]]),
        ]
    }

    fn defaults(&self) -> Result<Defaults> {
        Ok(self.0.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    fn set_defaults(&self, changes: &[(&str, Option<&str>)]) -> Result<()> {
        let mut defaults = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for (mime, app) in changes {
            match app {
                Some(app) => defaults.insert((*mime).into(), vec![(*app).into()]),
                None => defaults.remove(*mime),
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_are_reflected() {
        let p = platform();
        p.audio.set_volume(1.4).unwrap();
        assert_eq!(p.audio.state().volume, 1.0);
        p.network.set_wifi_enabled(false).unwrap();
        assert!(p.network.state().link.is_none());
        assert!(p.network.scan().is_empty());
        assert!(p.network.connect("guest-5g", None).is_err());
        p.network.set_wifi_enabled(true).unwrap();
        p.network.connect("guest-5g", None).unwrap();
        assert_eq!(p.network.state().link.unwrap().name, "guest-5g");
    }

    #[test]
    fn secured_networks_need_the_right_password() {
        let p = platform();
        let err = |r: Result<()>| r.unwrap_err().to_string();
        assert!(err(p.network.connect("print-shop", None)).contains("needs a password"));
        assert!(err(p.network.connect("print-shop", Some("wrong"))).contains("Check the password"));
        assert!(p.network.scan().iter().all(|n| n.ssid != "print-shop" || !n.saved));
        p.network.connect("print-shop", Some("correct horse")).unwrap();
        assert!(p.network.scan().iter().any(|n| n.ssid == "print-shop" && n.saved && n.connected));
        p.network.connect("mojave-lab", None).unwrap();
        p.network.connect("print-shop", None).unwrap();
    }

    #[test]
    fn stale_saved_password_survives_failed_retries() {
        let p = platform();
        let err = |r: Result<()>| r.unwrap_err().to_string();
        assert!(err(p.network.connect("cafe-annex", None)).ends_with("Couldn't join `cafe-annex`."));
        p.network.connect("cafe-annex", Some("new secret")).unwrap();
        assert!(err(p.network.connect("cafe-annex", Some(STALE))).contains("Check the password"));
        p.network.connect("mojave-lab", None).unwrap();
        p.network.connect("cafe-annex", None).unwrap();
        p.network.forget("cafe-annex").unwrap();
        assert!(p.network.state().link.is_none());
        assert!(err(p.network.connect("cafe-annex", None)).contains("needs a password"));
        assert!(err(p.network.connect("attic", Some("12345678"))).contains("WEP"));
        p.network.connect("library", None).unwrap();
    }

    #[test]
    fn screenshot_is_a_valid_png() {
        fn crc32(data: &[u8]) -> u32 {
            !data.iter().fold(!0u32, |mut c, &b| {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
                }
                c
            })
        }
        let path = std::env::temp_dir().join("mojave-mock-shot.png");
        platform().display.screenshot(ScreenshotMode::Screen, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let mut rest = &bytes[8..];
        let mut kinds = Vec::new();
        while !rest.is_empty() {
            let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            let body = &rest[4..8 + len];
            assert_eq!(u32::from_be_bytes(rest[8 + len..12 + len].try_into().unwrap()), crc32(body));
            kinds.push(String::from_utf8_lossy(&body[..4]).into_owned());
            rest = &rest[12 + len..];
        }
        assert_eq!(kinds, ["IHDR", "IDAT", "IEND"]);
    }

    #[test]
    fn samples_stay_in_range() {
        let p = platform();
        for _ in 0..500 {
            let s = p.system.sample();
            assert_eq!(s.cpu_cores.len(), THREADS);
            assert!((0.0..=100.0).contains(&s.cpu_total));
            assert!(s.memory_used < s.memory_total);
        }
        let b = p.power.battery().unwrap();
        assert!((0.0..=100.0).contains(&b.percent));
    }

    #[test]
    fn killed_process_disappears() {
        let p = platform();
        p.system.signal(1622, Signal::Terminate).unwrap();
        assert!(p.system.processes(100).iter().all(|q| q.pid != 1622));
        assert!(p.system.signal(1622, Signal::Kill).is_err());
    }

    #[test]
    fn display_layout_applies_and_refuses_all_off() {
        use mojave_core::config::{Displays, OutputConfig, Placement};
        let p = platform();
        let mut d = Displays::default();
        d.outputs
            .insert("HDMI-1".into(), OutputConfig { placement: Placement::Left, primary: true, ..Default::default() });
        d.outputs.insert(
            "eDP-1".into(),
            OutputConfig { mode: Some(Resolution { width: 1280, height: 720 }), ..Default::default() },
        );
        p.display.apply_outputs(&d).unwrap();
        let outs = p.display.outputs(false).unwrap();
        let geo = |n: &str| outs.iter().find(|o| o.name == n).unwrap().geometry.map(|g| (g.x, g.width, g.height));
        assert_eq!(geo("HDMI-1"), Some((0, 2560, 1440)));
        assert_eq!(geo("eDP-1"), Some((2560, 1280, 720)));
        assert!(outs.iter().any(|o| o.name == "HDMI-1" && o.primary));

        for c in d.outputs.values_mut() {
            c.enabled = false;
        }
        assert!(p.display.apply_outputs(&d).is_err());
        assert_eq!(p.display.outputs(false).unwrap(), outs);
    }
}
