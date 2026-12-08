use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use mojave_core::system::{DiskInfo, HostInfo, ProcessInfo, SystemSample};
use sysinfo::{
    Components, CpuRefreshKind, DiskRefreshKind, Disks, MemoryRefreshKind, Networks, ProcessRefreshKind,
    ProcessesToUpdate, System, UpdateKind,
};

use crate::{PlatformError, Result, Signal, SystemMonitor};

const PSEUDO_FS: &[&str] =
    &["devfs", "fdescfs", "procfs", "linprocfs", "linsysfs", "tmpfs", "nullfs", "autofs", "mtmfs", "nfs4"];

const VIRTUAL_IFACES: &[&str] = &[
    "lo", "utun", "awdl", "llw", "bridge", "gif", "stf", "anpi", "ap", "tap", "tun", "epair", "pflog", "pfsync",
    "vlan", "ipsec", "wg", "lagg",
];

const CPU_SENSORS: &[&str] = &["cpu", "core", "tdie", "tctl", "package", "soc"];

struct State {
    system: System,
    networks: Networks,
    disks: Disks,
    components: Option<Option<Components>>,
    last_net: Instant,
    users: HashMap<libc::uid_t, Option<String>>,
    processes_primed: bool,
}

pub struct SysinfoMonitor {
    state: Option<Mutex<State>>,
}

impl SysinfoMonitor {
    pub fn new() -> Self {
        let state = (|| -> std::result::Result<State, sysinfo::Error> {
            let mut system = System::new()?;
            system.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage().with_frequency());
            system.refresh_memory_specifics(MemoryRefreshKind::everything());
            Ok(State {
                system,
                networks: Networks::new_with_refreshed_list()?,
                disks: Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage())?,
                components: None,
                last_net: Instant::now(),
                users: HashMap::new(),
                processes_primed: false,
            })
        })();
        SysinfoMonitor { state: state.ok().map(Mutex::new) }
    }

    fn lock(&self) -> Option<MutexGuard<'_, State>> {
        self.state.as_ref().map(|m| m.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl SystemMonitor for SysinfoMonitor {
    fn host(&self) -> HostInfo {
        let (cpu_model, cpu_threads, memory_total) = match self.lock() {
            Some(s) => (
                s.system.cpus().first().map(|c| c.brand().trim().to_owned()).unwrap_or_default(),
                s.system.cpus().len() as u32,
                s.system.total_memory(),
            ),
            None => (String::new(), 0, 0),
        };
        let uts = uname();
        HostInfo {
            hostname: System::host_name().unwrap_or_else(|_| uts.nodename.clone()),
            os: os_name(&uts),
            kernel: kernel_name(&uts),
            machine: machine_name(),
            cpu_model,
            cpu_threads,
            memory_total,
            simulated: false,
        }
    }

    fn sample(&self) -> SystemSample {
        let Some(mut guard) = self.lock() else { return SystemSample::default() };
        let s = &mut *guard;
        s.system.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage().with_frequency());
        s.system.refresh_memory_specifics(MemoryRefreshKind::everything());

        s.networks.refresh(true);
        let now = Instant::now();
        let elapsed = now.duration_since(s.last_net).as_secs_f64().max(1e-3);
        s.last_net = now;
        let (rx, tx) = s
            .networks
            .iter()
            .filter(|(name, _)| name.to_str().is_some_and(|n| !is_virtual_iface(n)))
            .fold((0u64, 0u64), |(rx, tx), (_, data)| (rx + data.received(), tx + data.transmitted()));

        s.disks.refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
        let disks = merge_disks(s.disks.iter().map(|d| RawDisk {
            mount: d.mount_point().to_string_lossy().into_owned(),
            filesystem: d.file_system().to_string_lossy().into_owned(),
            total: d.total_space(),
            available: d.available_space(),
        }));

        let components = s.components.get_or_insert_with(|| Components::new_with_refreshed_list().ok());
        let temperature_c = components.as_mut().and_then(|c| {
            c.refresh(false);
            cpu_temperature(c.iter().map(|c| (c.label(), c.temperature())))
        });

        let cpus = s.system.cpus();
        let freqs: Vec<u64> = cpus.iter().map(|c| c.frequency()).filter(|&f| f > 0).collect();
        let cpu_freq_mhz = (!freqs.is_empty()).then(|| (freqs.iter().sum::<u64>() / freqs.len() as u64) as u32);
        let load = System::load_average().map(|l| [l.one as f32, l.five as f32, l.fifteen as f32]).unwrap_or_default();

        SystemSample {
            cpu_total: s.system.global_cpu_usage().clamp(0.0, 100.0),
            cpu_cores: cpus.iter().map(|c| c.usage().clamp(0.0, 100.0)).collect(),
            cpu_freq_mhz,
            memory_used: s.system.used_memory(),
            memory_total: s.system.total_memory(),
            swap_used: s.system.used_swap(),
            swap_total: s.system.total_swap(),
            load,
            uptime_secs: System::uptime().unwrap_or(0),
            net_rx_bps: (rx as f64 / elapsed) as u64,
            net_tx_bps: (tx as f64 / elapsed) as u64,
            temperature_c,
            disks,
        }
    }

    fn processes(&self, limit: usize) -> Vec<ProcessInfo> {
        let Some(mut guard) = self.lock() else { return Vec::new() };
        let s = &mut *guard;
        let kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_user(UpdateKind::OnlyIfNotSet);
        if !s.processes_primed {
            s.system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
            std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
            s.processes_primed = true;
        }
        s.system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let mut procs: Vec<_> = s.system.processes().values().collect();
        procs.sort_by(|a, b| b.cpu_usage().total_cmp(&a.cpu_usage()));
        procs.truncate(limit);
        let mut out = Vec::with_capacity(procs.len());
        for p in procs {
            let user = p.user_id().and_then(|uid| s.users.entry(**uid).or_insert_with(|| user_name(**uid)).clone());
            let name = p.name().to_string_lossy().into_owned();
            let command = if p.cmd().is_empty() {
                name.clone()
            } else {
                p.cmd().iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
            };
            out.push(ProcessInfo {
                pid: p.pid().as_u32(),
                name,
                user,
                cpu: p.cpu_usage(),
                memory: p.memory(),
                command,
            });
        }
        out
    }

    fn signal(&self, pid: u32, signal: Signal) -> Result<()> {
        let pid = libc::pid_t::try_from(pid)
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| PlatformError::Command(format!("kill: {pid}: invalid process id")))?;
        let sig = match signal {
            Signal::Terminate => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };

        if unsafe { libc::kill(pid, sig) } == 0 {
            Ok(())
        } else {
            let e = std::io::Error::last_os_error();
            Err(PlatformError::Command(format!("kill: {pid}: {e}")))
        }
    }
}

fn is_virtual_iface(name: &str) -> bool {
    VIRTUAL_IFACES.iter().any(|prefix| {
        name.strip_prefix(prefix).is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn cpu_temperature<'a>(sensors: impl Iterator<Item = (&'a str, Option<f32>)>) -> Option<f32> {
    sensors
        .filter(|(label, _)| {
            let label = label.to_ascii_lowercase();
            CPU_SENSORS.iter().any(|k| label.contains(k))
        })
        .filter_map(|(_, t)| t.filter(|t| t.is_finite() && (1.0..150.0).contains(t)))
        .reduce(f32::max)
}

struct RawDisk {
    mount: String,
    filesystem: String,
    total: u64,
    available: u64,
}

fn merge_disks(raw: impl Iterator<Item = RawDisk>) -> Vec<DiskInfo> {
    let mut groups: Vec<(RawDisk, u64)> = Vec::new();
    for d in raw {
        if d.total == 0 || PSEUDO_FS.contains(&d.filesystem.as_str()) || is_system_volume(&d.mount) {
            continue;
        }
        let used = d.total.saturating_sub(d.available);
        match groups.iter_mut().find(|(g, _)| g.filesystem == d.filesystem && g.available == d.available) {
            Some((g, group_used)) => {
                if d.filesystem == "zfs" {
                    *group_used += used;
                }
                if d.mount.len() < g.mount.len() {
                    g.mount = d.mount;
                }
            }
            None => groups.push((d, used)),
        }
    }
    groups
        .into_iter()
        .map(|(g, used)| DiskInfo { mount: g.mount, filesystem: g.filesystem, used, total: used + g.available })
        .collect()
}

fn is_system_volume(mount: &str) -> bool {
    mount.starts_with("/System/Volumes/")
        || mount.starts_with("/Library/Developer/")
        || mount.starts_with("/private/var/")
}

struct Uname {
    sysname: String,
    nodename: String,
    release: String,
    machine: String,
}

fn uname() -> Uname {
    let uts = unsafe {
        let mut uts: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut uts) != 0 {
            return Uname {
                sysname: String::new(),
                nodename: String::new(),
                release: String::new(),
                machine: String::new(),
            };
        }
        uts
    };
    let field = |f: &[libc::c_char]| unsafe { CStr::from_ptr(f.as_ptr()) }.to_string_lossy().into_owned();
    Uname {
        sysname: field(&uts.sysname),
        nodename: field(&uts.nodename),
        release: field(&uts.release),
        machine: field(&uts.machine),
    }
}

#[cfg(target_os = "macos")]
fn os_name(_uts: &Uname) -> String {
    match System::os_version() {
        Ok(v) => format!("macOS {v}"),
        Err(_) => "macOS".into(),
    }
}

#[cfg(target_os = "freebsd")]
fn os_name(uts: &Uname) -> String {
    format!("{} {}", uts.sysname, uts.release)
}

#[cfg(target_os = "macos")]
fn kernel_name(uts: &Uname) -> String {
    format!("{} {} {}", uts.sysname, uts.release, uts.machine)
}

#[cfg(target_os = "freebsd")]
fn kernel_name(uts: &Uname) -> String {
    match crate::sysctl::string("kern.ident") {
        Some(ident) => format!("{} {ident} {}", uts.release, uts.machine),
        None => format!("{} {}", uts.release, uts.machine),
    }
}

#[cfg(target_os = "macos")]
fn machine_name() -> String {
    crate::sysctl::string("hw.model").unwrap_or_default()
}

#[cfg(target_os = "freebsd")]
fn machine_name() -> String {
    fn meaningful(s: &str) -> bool {
        let lower = s.to_ascii_lowercase();
        s.chars().any(char::is_alphabetic)
            && ![
                "to be filled",
                "system version",
                "system product",
                "not applicable",
                "default string",
                "none",
                "not specified",
                "o.e.m",
            ]
            .iter()
            .any(|junk| lower.contains(junk))
    }
    if let Ok(v) = sysinfo::Product::version()
        && meaningful(&v)
    {
        return v.trim().to_owned();
    }
    if let Ok(name) = sysinfo::Product::name()
        && meaningful(&name)
    {
        return match sysinfo::Product::vendor_name() {
            Ok(vendor) if meaningful(&vendor) => format!("{} {}", vendor.trim(), name.trim()),
            _ => name.trim().to_owned(),
        };
    }
    sysinfo::Motherboard::new()
        .ok()
        .and_then(|m| m.name())
        .filter(|n| meaningful(n))
        .map(|n| n.trim().to_owned())
        .unwrap_or_default()
}

fn user_name(uid: libc::uid_t) -> Option<String> {
    let mut buf = vec![0 as libc::c_char; 1024];

    unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(uid, &mut pwd, buf.as_mut_ptr(), buf.len(), &mut result);
        if rc != 0 || result.is_null() || pwd.pw_name.is_null() {
            return None;
        }
        Some(CStr::from_ptr(pwd.pw_name).to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(mount: &str, fs: &str, total: u64, available: u64) -> RawDisk {
        RawDisk { mount: mount.into(), filesystem: fs.into(), total, available }
    }

    #[test]
    fn apfs_container_volumes_collapse_to_root() {
        let merged = merge_disks(
            [
                disk("/", "apfs", 500, 200),
                disk("/System/Volumes/Data", "apfs", 500, 200),
                disk("/Volumes/Backup", "apfs", 1000, 900),
                disk("/dev", "devfs", 1, 0),
            ]
            .into_iter(),
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0], DiskInfo { mount: "/".into(), filesystem: "apfs".into(), used: 300, total: 500 });
        assert_eq!(merged[1].mount, "/Volumes/Backup");
    }

    #[test]
    fn zfs_datasets_sum_into_their_pool() {
        let merged = merge_disks(
            [
                disk("/usr/home", "zfs", 150, 100),
                disk("/", "zfs", 120, 100),
                disk("/tmp", "tmpfs", 10, 10),
                disk("/var/log", "zfs", 101, 100),
            ]
            .into_iter(),
        );
        assert_eq!(merged, vec![DiskInfo { mount: "/".into(), filesystem: "zfs".into(), used: 71, total: 171 }]);
    }

    #[test]
    fn virtual_interfaces_are_excluded() {
        for name in ["lo0", "utun3", "awdl0", "bridge0", "tap1", "wg0", "vlan100"] {
            assert!(is_virtual_iface(name), "{name}");
        }
        for name in ["en0", "em0", "wlan0", "re0", "vmx0", "lo", "apple"] {
            assert!(!is_virtual_iface(name), "{name}");
        }
    }

    #[test]
    fn temperature_uses_hottest_cpu_sensor() {
        let sensors = [("CPU 1", Some(48.0)), ("CPU 2", Some(52.5)), ("Battery", Some(60.0)), ("PMU tdie3", None)];
        assert_eq!(cpu_temperature(sensors.into_iter()), Some(52.5));
        assert_eq!(cpu_temperature([("acpi tz0", Some(40.0))].into_iter()), None);
    }
}
