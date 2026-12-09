use std::fmt::Write;

use mojave_core::ipc::{AppearanceInfo, Event, StatusInfo};
use mojave_core::notify::{Notification, Urgency, relative_age};
use mojave_core::phase::PhaseState;
use mojave_core::system::{HostInfo, SystemSample, WorkspaceInfo};

pub fn hhmm(minute: f64) -> String {
    let m = minute.rem_euclid(1440.0) as u32;
    format!("{:02}:{:02}", m / 60, m % 60)
}

pub fn phase(state: &PhaseState) -> String {
    if state.from == state.to || state.t <= 0.0 {
        state.from.label().into()
    } else if state.t >= 1.0 {
        state.to.label().into()
    } else {
        format!("{} → {} {:.0}%", state.from, state.to, state.t * 100.0)
    }
}

pub fn duration(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{s}s"),
        (0, 0, _) => format!("{m}m {s}s"),
        (0, _, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h {m}m"),
    }
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[unit]) }
}

pub fn status(s: &StatusInfo) -> String {
    let dnd = if s.do_not_disturb { " (do not disturb)" } else { "" };
    format!(
        "mojaved {} (pid {}, up {})\nplatform       {}\nconfig         {}\nsubscribers    {}\nnotifications  {}{dnd}",
        s.version,
        s.pid,
        duration(s.uptime_secs),
        s.platform,
        s.config_path,
        s.subscribers,
        s.notifications
    )
}

pub fn appearance(a: &AppearanceInfo) -> String {
    let mut out = format!("mode     {}\nphase    {}\nclock    {}", a.mode, phase(&a.state), hhmm(a.minute));
    if a.time_scale != 1.0 {
        let _ = write!(out, " ({}× speed)", a.time_scale);
    }
    if let Some((p, at)) = a.next {
        let _ = write!(out, "\nnext     {p} at {}", hhmm(at));
    }
    out
}

pub fn notifications(list: &[Notification], now: u64) -> String {
    if list.is_empty() {
        return "no notifications".into();
    }
    let mut out = String::new();
    for n in list {
        let mark = if n.urgency == Urgency::Critical { '!' } else { ' ' };
        let app = if n.app.is_empty() { String::new() } else { format!("{}: ", n.app) };
        let _ = writeln!(out, "{:>4}{mark} {:>4}  {app}{}", n.id, relative_age(n.timestamp, now), n.summary);
        for line in n.body.lines().filter(|l| !l.trim().is_empty()) {
            let _ = writeln!(out, "             {line}");
        }
    }
    out.pop();
    out
}

pub fn workspaces(list: &[WorkspaceInfo]) -> String {
    let lines: Vec<String> = list
        .iter()
        .map(|w| {
            let mark = if w.focused { '*' } else { ' ' };
            let mut line = format!("{mark} {}", w.index + 1);
            if w.name != (w.index + 1).to_string() {
                let _ = write!(line, "  {}", w.name);
            }
            if w.occupied {
                line.push_str("  occupied");
            }
            if w.urgent {
                line.push_str("  urgent");
            }
            line
        })
        .collect();
    lines.join("\n")
}

pub fn sysinfo(host: Option<&HostInfo>, s: &SystemSample) -> String {
    let mut out = String::new();
    if let Some(h) = host {
        let machine = if h.machine.is_empty() { String::new() } else { format!(", {}", h.machine) };
        let simulated = if h.simulated { " [simulated]" } else { "" };
        let _ = writeln!(out, "host     {} ({}{machine}){simulated}", h.hostname, h.os);
        let _ = writeln!(out, "cpu      {}, {} threads", h.cpu_model, h.cpu_threads);
    }
    let freq = s.cpu_freq_mhz.map(|f| format!(" @ {f} MHz")).unwrap_or_default();
    let _ = writeln!(out, "usage    {:.1}%{freq}", s.cpu_total);
    let _ = writeln!(out, "load     {:.2} {:.2} {:.2}", s.load[0], s.load[1], s.load[2]);
    let _ = writeln!(
        out,
        "memory   {} / {} ({:.0}%)",
        bytes(s.memory_used),
        bytes(s.memory_total),
        s.memory_fraction() * 100.0
    );
    if s.swap_total > 0 {
        let _ = writeln!(out, "swap     {} / {}", bytes(s.swap_used), bytes(s.swap_total));
    }
    let _ = writeln!(out, "network  ↓ {}/s  ↑ {}/s", bytes(s.net_rx_bps), bytes(s.net_tx_bps));
    if let Some(t) = s.temperature_c {
        let _ = writeln!(out, "temp     {t:.0} °C");
    }
    let _ = writeln!(out, "uptime   {}", duration(s.uptime_secs));
    for d in &s.disks {
        let _ = writeln!(out, "disk     {} {} / {} ({})", d.mount, bytes(d.used), bytes(d.total), d.filesystem);
    }
    out.pop();
    out
}

pub fn event(e: &Event) -> String {
    match e {
        Event::Appearance(a) => {
            let mut line = format!("appearance {} {} sun {:+.2}", phase(&a.state), hhmm(a.minute), a.sun.elevation);
            if a.mode != mojave_core::AppearanceMode::Adaptive {
                let _ = write!(line, " (pinned {})", a.mode);
            }
            if a.time_scale != 1.0 {
                let _ = write!(line, " ×{}", a.time_scale);
            }
            line
        }
        Event::Notification { notification: n, popup } => {
            let silent = if *popup { "" } else { " (silent)" };
            format!("notification #{} {}: {}{silent}", n.id, n.app, n.summary)
        }
        Event::ActionInvoked { id, action } => format!("notification-action #{id} {action}"),
        Event::NotificationClosed { id } => format!("notification-closed #{id}"),
        Event::NotificationsCleared => "notifications-cleared".into(),
        Event::DoNotDisturb { enabled } => format!("do-not-disturb {}", if *enabled { "on" } else { "off" }),
        Event::ConfigChanged => "config-changed".into(),
        Event::Workspaces(ws) => {
            let names: Vec<String> =
                ws.iter().map(|w| if w.focused { format!("[{}]", w.name) } else { w.name.clone() }).collect();
            format!("workspaces {}", names.join(" "))
        }
        Event::System(s) => format!(
            "system cpu {:.0}% mem {:.0}% load {:.2} ↓ {}/s ↑ {}/s",
            s.cpu_total,
            s.memory_fraction() * 100.0,
            s.load[0],
            bytes(s.net_rx_bps),
            bytes(s.net_tx_bps)
        ),
        Event::Action(a) => format!("action {}", a.label()),
        Event::Tray(items) => {
            let names: Vec<&str> =
                items.iter().map(|i| if i.title.is_empty() { i.id.as_str() } else { i.title.as_str() }).collect();
            format!("tray {}", names.join(", "))
        }
        Event::Osd(o) => {
            let kind = match o.kind {
                mojave_core::ipc::OsdKind::Volume => "volume",
                mojave_core::ipc::OsdKind::Brightness => "brightness",
            };
            let muted = if o.muted { " (muted)" } else { "" };
            format!("osd {kind} {:.0}%{muted}", o.level * 100.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::Phase;

    #[test]
    fn clock_and_sizes() {
        assert_eq!(hhmm(1155.5), "19:15");
        assert_eq!(hhmm(1440.0 + 30.0), "00:30");
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(5 * 1024 * 1024 * 1024 + 1024 * 1024 * 100), "5.1 GiB");
        assert_eq!(duration(3 * 86_400 + 4 * 3600 + 12 * 60), "3d 4h 12m");
        assert_eq!(duration(65), "1m 5s");
    }

    #[test]
    fn phase_labels() {
        assert_eq!(phase(&PhaseState::fixed(Phase::Dusk)), "Dusk");
        let mid = PhaseState { from: Phase::Daylight, to: Phase::Dusk, t: 0.344 };
        assert_eq!(phase(&mid), "Daylight → Dusk 34%");
    }
}
