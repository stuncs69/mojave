use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use mojave_core::config::{PowerProfile, ScreenshotMode};
use mojave_core::rng::Rng;
use mojave_core::system::{
    AppEntry, AudioState, BatteryInfo, BatteryState, DiskInfo, HostInfo, Link, LinkKind, NetworkState, ProcessInfo,
    SystemSample, WifiNetwork, WorkspaceInfo,
};

use crate::{
    Apps, Audio, Display, Network, Platform, PlatformError, Power, Result, SessionAction, Signal, SystemMonitor,
    WindowManager,
};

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
    Proc { pid: 1622, name: "xterm", user: "tim", base_cpu: 0.1, memory: 12 * MIB, command: "xterm" },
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

const NETWORKS: &[(&str, u8, bool)] =
    &[("mojave-lab", 74, true), ("guest-5g", 58, false), ("print-shop", 41, true), ("cafe-annex", 23, true)];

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
    brightness: f32,
    wifi: bool,
    ssid: Option<String>,
    saved: Vec<String>,
    profile: PowerProfile,
    killed: Vec<u32>,
    focused_ws: u32,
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
            brightness: 0.7,
            wifi: true,
            ssid: Some(NETWORKS[0].0.into()),
            saved: vec![NETWORKS[0].0.into()],
            profile: PowerProfile::Balanced,
            killed: Vec::new(),
            focused_ws: 0,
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
        apps: Arc::new(m),
    }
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
        AudioState { volume: s.volume, muted: s.muted, device: "Realtek ALC257 (pcm0)".into() }
    }

    fn set_volume(&self, volume: f32) -> Result<()> {
        self.lock().volume = volume.clamp(0.0, 1.0);
        Ok(())
    }

    fn set_muted(&self, muted: bool) -> Result<()> {
        self.lock().muted = muted;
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

    fn set_wallpaper(&self, _path: &Path) -> Result<()> {
        Ok(())
    }

    fn screenshot(&self, _mode: ScreenshotMode, path: &Path) -> Result<()> {
        std::fs::write(path, PNG_1X1)?;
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
            .map(|&(ssid, signal, secured)| WifiNetwork {
                ssid: ssid.into(),
                signal,
                secured,
                connected: s.ssid.as_deref() == Some(ssid),
                saved: s.saved.iter().any(|x| x == ssid),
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
        let Some(&(_, _, secured)) = NETWORKS.iter().find(|n| n.0 == ssid) else {
            return Err(PlatformError::Command(format!("network `{ssid}` not in range")));
        };
        let passphrase = passphrase.filter(|p| !p.is_empty());
        let known = s.saved.iter().any(|x| x == ssid);
        if secured && !known && passphrase.is_none() {
            return Err(PlatformError::Command(format!("`{ssid}` needs a password")));
        }
        if passphrase == Some("wrong") {
            return Err(PlatformError::Command(format!("Couldn't join `{ssid}`. Check the password and try again.")));
        }
        if !known {
            s.saved.push(ssid.into());
        }
        s.ssid = Some(ssid.into());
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
        self.lock().focused_ws = index;
        Ok(())
    }

    fn watch(&self, _on_change: &mut dyn FnMut(Vec<WorkspaceInfo>)) -> Result<()> {
        Err(PlatformError::Unsupported("window manager events in the simulation"))
    }

    fn set_border_colors(&self, _normal: &str, _focused: &str) -> Result<()> {
        Ok(())
    }
}

impl Apps for Mock {
    fn applications(&self) -> Vec<AppEntry> {
        [
            ("firefox", "Firefox", "Web Browser", "firefox %u", &["browser", "web"][..]),
            ("xterm", "XTerm", "Terminal", "xterm", &["shell", "console"][..]),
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
}
