use std::fmt::Write;
use std::fs::OpenOptions;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mojave_core::ipc::{Request, Response};
use mojave_core::{Config, paths};
use serde::Serialize;

use crate::{Ctl, Res, call, print_json};

const DOAS_CONF: &str = "/usr/local/etc/doas.conf";
const WPA_DIR: &str = "/var/run/wpa_supplicant";
const BACKLIGHT_DIR: &str = "/dev/backlight";
const UNLOCK_PAM: &str = "/usr/local/etc/pam.d/mojave-unlock";
const LIBINPUT_DRV: &str = "/usr/local/lib/xorg/modules/input/libinput_drv.so";
const DEVD_PIPE: &str = "/var/run/devd.pipe";
const MEDIA_MAP: &str = "/etc/autofs/special_media_mojave";
const DEVD_AUTOFS: &str = "/etc/devd/autofs.conf";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Serialize)]
pub struct Check {
    pub level: Level,
    pub what: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

fn pass(what: impl Into<String>) -> Check {
    Check { level: Level::Pass, what: what.into(), fix: None }
}

fn bad(level: Level, what: impl Into<String>, fix: impl Into<String>) -> Check {
    Check { level, what: what.into(), fix: Some(fix.into()) }
}

struct Tool {
    names: &'static [&'static str],
    purpose: &'static str,
    missing: Level,
    fix: &'static str,
}

const fn tool(names: &'static [&'static str], purpose: &'static str, missing: Level, fix: &'static str) -> Tool {
    Tool { names, purpose, missing, fix }
}

const INSTALL: &str = "run dist/freebsd/install.sh as root";

const TOOLS: &[Tool] = &[
    tool(&["bspwm"], "window manager", Level::Fail, "pkg install bspwm"),
    tool(&["bspc"], "window manager control", Level::Fail, "pkg install bspwm"),
    tool(&["sxhkd"], "keyboard shortcuts", Level::Fail, "pkg install sxhkd"),
    tool(&["picom"], "compositor", Level::Warn, "pkg install picom"),
    tool(&["mojaved"], "session daemon", Level::Fail, INSTALL),
    tool(&["mojave-shell"], "bar and tray", Level::Fail, INSTALL),
    tool(&["mojave-supervise"], "crash recovery", Level::Fail, INSTALL),
    tool(&["mojave-lock"], "lock screen", Level::Fail, INSTALL),
    tool(&["doas"], "suspend, reboot, power profiles", Level::Fail, "pkg install doas"),
    tool(&["dbus-launch"], "session bus", Level::Fail, "pkg install dbus"),
    tool(&["xrandr"], "displays", Level::Fail, "pkg install xrandr"),
    tool(&["xinput"], "touchpad and mouse settings", Level::Fail, "pkg install xinput"),
    tool(&["setxkbmap"], "keyboard layouts", Level::Fail, "pkg install setxkbmap"),
    tool(&["xdg-open"], "opening files and default apps", Level::Fail, "pkg install xdg-utils"),
    tool(&["wpa_cli"], "Wi-Fi", Level::Fail, "part of the FreeBSD base system"),
    tool(&["mixer"], "volume", Level::Fail, "part of the FreeBSD base system (14.0 or newer)"),
    tool(&["backlight"], "brightness", Level::Fail, "part of the FreeBSD base system (13.0 or newer)"),
    tool(&["maim", "scrot", "import"], "screenshots", Level::Warn, "pkg install maim"),
    tool(&["xclip"], "screenshots to the clipboard", Level::Warn, "pkg install xclip"),
    tool(&["xwallpaper", "feh"], "wallpaper", Level::Warn, "pkg install xwallpaper"),
];

fn tools(find: impl Fn(&str) -> Option<PathBuf>) -> Vec<Check> {
    TOOLS
        .iter()
        .map(|t| match t.names.iter().find_map(|n| find(n)) {
            Some(path) => pass(format!("{}: {}", t.purpose, path.display())),
            None => bad(t.missing, format!("{}: {} not found on PATH", t.purpose, t.names.join(", ")), t.fix),
        })
        .collect()
}

fn doas_commands() -> Vec<Vec<&'static str>> {
    vec![
        vec!["zzz"],
        vec!["shutdown", "-r", "now"],
        vec!["shutdown", "-p", "now"],
        vec!["sysrc", "powerd_flags=-a adaptive -b min"],
        vec!["sysrc", "powerd_flags=-a hiadaptive -b adaptive"],
        vec!["sysrc", "powerd_flags=-a maximum -b hiadaptive"],
        vec!["service", "powerd", "restart"],
        vec!["service", "netif", "start", "wlan0"],
        vec!["service", "netif", "stop", "wlan0"],
        vec!["sysctl", "hw.snd.default_unit=0"],
        vec!["automount", "-u"],
    ]
}

fn doas_verdict(command: &str, output: &str) -> Check {
    let what = format!("doas {command}");
    match output.trim() {
        "permit nopass" => pass(what),
        "permit" => bad(
            Level::Fail,
            format!("{what}: asks for a password, so Mojave's `doas -n` fails"),
            format!("{INSTALL} (the Mojave rules go last in {DOAS_CONF})"),
        ),
        "deny" => bad(
            Level::Fail,
            format!("{what}: not permitted"),
            format!("{INSTALL} -u $USER, then log in again so the wheel membership applies"),
        ),
        other => bad(Level::Fail, format!("{what}: doas -C: {other}"), INSTALL),
    }
}

fn wpa_verdict(iface: &str, ping: &str) -> Check {
    if ping.lines().any(|l| l.trim() == "PONG") {
        pass(format!("Wi-Fi control socket for {iface}"))
    } else {
        bad(
            Level::Fail,
            format!("Wi-Fi control socket for {iface}: {}", ping.lines().last().unwrap_or("no reply").trim()),
            "add `ctrl_interface=DIR=/var/run/wpa_supplicant GROUP=wheel` to /etc/wpa_supplicant.conf, join \
             wheel, then `service netif restart`",
        )
    }
}

fn in_group(id_gn: &str, group: &str) -> bool {
    id_gn.split_whitespace().any(|g| g == group)
}

fn lid_verdict(state: &str) -> Check {
    match state.trim() {
        "NONE" => bad(
            Level::Warn,
            "closing the lid does nothing (hw.acpi.lid_switch_state=NONE)",
            "add hw.acpi.lid_switch_state=S3 to /etc/sysctl.conf, or run install.sh",
        ),
        s => pass(format!("lid close: {s}")),
    }
}

fn run(program: &str, args: &[&str]) -> Option<(bool, String)> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().ok()?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Some((out.status.success(), text))
}

fn find(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|p| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

fn session(ctl: &Ctl, out: &mut Vec<Check>) {
    if std::env::var_os("DISPLAY").is_none() {
        out.push(bad(
            Level::Warn,
            "not inside an X session; session checks skipped",
            "run `mojavectl doctor` in a terminal inside the Mojave session",
        ));
        return;
    }
    let bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
        && run(
            "dbus-send",
            &[
                "--session",
                "--print-reply",
                "--reply-timeout=2000",
                "--dest=org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus.GetId",
            ],
        )
        .is_some_and(|(ok, _)| ok);
    out.push(if bus {
        pass("D-Bus session bus")
    } else {
        bad(
            Level::Fail,
            "no D-Bus session bus: tray icons, notifications from apps and media keys won't work",
            "log in through mojave-login or start `mojave-session`, which runs bspwm under dbus-launch",
        )
    });
    let mojaved = ctl
        .try_connect()
        .ok()
        .flatten()
        .is_some_and(|mut c| matches!(call(&mut c, Request::Ping), Ok(Response::Pong { .. })));
    out.push(if mojaved {
        pass("mojaved answers")
    } else {
        bad(
            Level::Fail,
            "mojaved isn't running",
            "run `bspc wm -r`; see ~/.local/state/mojave/session.log for why it stopped",
        )
    });
    out.push(match run("xrandr", &["--current"]) {
        Some((true, text)) => pass(format!("xrandr: {} connected output(s)", text.matches(" connected").count())),
        _ => bad(Level::Fail, "xrandr can't query the X server", "pkg install xrandr; check DISPLAY"),
    });
    out.push(match run("xinput", &["list", "--name-only"]) {
        Some((true, _)) => pass("xinput"),
        _ => bad(Level::Fail, "xinput can't list input devices", "pkg install xinput"),
    });
    match std::env::var_os("MOJAVE_UNLOCK_SOCK").map(PathBuf::from) {
        Some(sock) if sock.metadata().is_ok_and(|m| m.file_type().is_socket()) => {
            out.push(pass(format!("lock screen unlock socket {}", sock.display())));
        }
        Some(sock) => out.push(bad(
            Level::Fail,
            format!("lock screen: {} isn't a socket", sock.display()),
            "see /var/log/mojave-login.log; `service mojave_login restart` ends the session",
        )),
        None => {
            let fallback = ["slock", "xlock"].into_iter().find_map(find);
            out.push(match fallback {
                Some(p) => bad(
                    Level::Warn,
                    format!("manual session: locking falls back to {}", p.display()),
                    "log in through mojave-login for the Mojave lock screen",
                ),
                None => bad(
                    Level::Fail,
                    "manual session and no fallback locker: the screen can't lock",
                    "pkg install slock, or log in through mojave-login",
                ),
            });
        }
    }
}

fn doas(out: &mut Vec<Check>) {
    if find("doas").is_none() {
        return;
    }
    if !Path::new(DOAS_CONF).exists() {
        out.push(bad(Level::Fail, format!("{DOAS_CONF} is missing"), INSTALL));
        return;
    }
    for command in doas_commands() {
        let mut args = vec!["-C", DOAS_CONF];
        args.extend(&command);
        let text = run("doas", &args).map_or_else(|| "can't run doas".into(), |(_, t)| t);
        out.push(doas_verdict(&command.join(" "), &text));
    }
}

fn wifi(out: &mut Vec<Check>) {
    let sockets: Vec<String> = std::fs::read_dir(WPA_DIR)
        .map(|dir| {
            dir.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_socket()))
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    if sockets.is_empty() {
        out.push(bad(
            Level::Warn,
            "wpa_supplicant isn't running: no Wi-Fi",
            "set wlans_<driver>=\"wlan0\" and ifconfig_wlan0=\"WPA DHCP\" with sysrc, then `service netif restart`",
        ));
    }
    for iface in sockets {
        let ping = run("wpa_cli", &["-p", WPA_DIR, "-i", &iface, "ping"]).map_or_else(String::new, |(_, t)| t);
        out.push(wpa_verdict(&iface, &ping));
    }
}

fn backlight(out: &mut Vec<Check>) {
    let devices: Vec<PathBuf> =
        std::fs::read_dir(BACKLIGHT_DIR).map(|dir| dir.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    if devices.is_empty() {
        out.push(bad(
            Level::Warn,
            "no backlight device: brightness can't change (normal on desktops and VMs)",
            "load the GPU driver: pkg install drm-kmod; sysrc kld_list+=i915kms (Intel) or amdgpu (AMD)",
        ));
    }
    for dev in devices {
        out.push(match OpenOptions::new().write(true).open(&dev) {
            Ok(_) => pass(format!("brightness: {} writable", dev.display())),
            Err(e) => bad(
                Level::Fail,
                format!("brightness: {}: {e}", dev.display()),
                "join the video group (pw groupmod video -m $USER as root), then log in again",
            ),
        });
    }
}

fn system(out: &mut Vec<Check>) {
    let groups = run("id", &["-Gn"]).map_or_else(String::new, |(_, t)| t);
    for (group, purpose) in
        [("wheel", "doas rules and Wi-Fi"), ("video", "brightness"), ("operator", "writing to USB sticks")]
    {
        out.push(if in_group(&groups, group) {
            pass(format!("member of {group} ({purpose})"))
        } else {
            bad(
                Level::Warn,
                format!("not in the {group} group ({purpose})"),
                format!("pw groupmod {group} -m $USER as root, then log in again"),
            )
        });
    }
    if let Some((true, state)) = run("sysctl", &["-n", "hw.acpi.lid_switch_state"]) {
        out.push(lid_verdict(&state));
    }
    out.push(if Path::new(DEVD_PIPE).exists() {
        pass("devd: lid and power-button suspends lock first")
    } else {
        bad(Level::Warn, format!("{DEVD_PIPE} is missing: suspends won't lock first"), "service devd start")
    });
    let rc = |var: &str| run("sysrc", &["-n", var]).is_some_and(|(ok, v)| ok && v.trim() == "YES");
    out.push(if rc("powerd_enable") {
        pass("powerd enabled (power profiles)")
    } else {
        bad(Level::Warn, "powerd is off: power profiles won't apply", "sysrc powerd_enable=YES; service powerd start")
    });
    out.push(if Path::new(LIBINPUT_DRV).exists() {
        pass("libinput X driver (touchpad settings)")
    } else {
        bad(Level::Fail, "the libinput X driver is missing: no touchpad settings", "pkg install xf86-input-libinput")
    });
    out.push(if Path::new(UNLOCK_PAM).exists() {
        pass(format!("lock screen PAM service {UNLOCK_PAM}"))
    } else {
        bad(Level::Fail, format!("{UNLOCK_PAM} is missing: the lock screen can't unlock"), INSTALL)
    });
    let media = rc("autofs_enable")
        && run("mount", &["-t", "autofs"]).is_some_and(|(_, t)| t.lines().any(|l| l.contains(" on /media ")));
    out.push(if media {
        pass("autofs mounts USB media under /media")
    } else {
        bad(Level::Warn, "USB media won't mount: autofs isn't serving /media", INSTALL)
    });
    for (path, what, fix) in [
        (DEVD_AUTOFS, "media removal events", "part of the FreeBSD base system; restore it with freebsd-update"),
        (MEDIA_MAP, "writable FAT/exFAT media", INSTALL),
    ] {
        out.push(if Path::new(path).exists() {
            pass(format!("{what}: {path}"))
        } else {
            bad(Level::Warn, format!("{what}: {path} is missing"), fix)
        });
    }
}

fn terminal(out: &mut Vec<Check>) {
    let config = Config::load(&paths::config_file()).unwrap_or_default();
    let program = config.launcher.terminal.split_whitespace().next().unwrap_or_default().to_owned();
    out.push(match find(&program) {
        Some(path) => pass(format!("terminal: {}", path.display())),
        None => bad(
            Level::Warn,
            format!("terminal `{program}` not found on PATH"),
            "pkg install xterm, or set launcher.terminal in Settings",
        ),
    });
}

pub fn run_all(ctl: &Ctl) -> Vec<Check> {
    let mut out = Vec::new();
    if !cfg!(target_os = "freebsd") {
        out.push(bad(
            Level::Warn,
            "not FreeBSD: these checks describe a FreeBSD install",
            "run on the FreeBSD machine",
        ));
    }
    out.extend(tools(find));
    terminal(&mut out);
    system(&mut out);
    doas(&mut out);
    wifi(&mut out);
    backlight(&mut out);
    session(ctl, &mut out);
    out
}

pub fn render(checks: &[Check]) -> String {
    let mut s = String::new();
    for c in checks {
        let tag = match c.level {
            Level::Pass => "PASS",
            Level::Warn => "WARN",
            Level::Fail => "FAIL",
        };
        let _ = writeln!(s, "{tag}  {}", c.what);
        if let Some(fix) = &c.fix {
            let _ = writeln!(s, "      fix: {fix}");
        }
    }
    s
}

pub fn doctor(ctl: &Ctl) -> Res {
    let checks = run_all(ctl);
    if ctl.json {
        print_json(&checks);
    } else {
        print!("{}", render(&checks));
    }
    match checks.iter().filter(|c| c.level == Level::Fail).count() {
        0 => Ok(()),
        n => Err(format!("{n} check(s) failed")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_doas_check_output() {
        assert_eq!(doas_verdict("zzz", "permit nopass\n").level, Level::Pass);
        let asks = doas_verdict("zzz", "permit\n");
        assert_eq!(asks.level, Level::Fail);
        assert!(asks.what.contains("password"));
        assert_eq!(doas_verdict("shutdown -p now", "deny\n").level, Level::Fail);
        let broken =
            doas_verdict("zzz", "doas: could not open config file /usr/local/etc/doas.conf: Permission denied");
        assert_eq!(broken.level, Level::Fail);
        assert!(broken.what.contains("Permission denied"));
    }

    #[test]
    fn doas_commands_match_what_the_platform_runs() {
        let cmds = doas_commands();
        assert!(cmds.contains(&vec!["shutdown", "-p", "now"]));
        assert!(cmds.contains(&vec!["sysrc", "powerd_flags=-a hiadaptive -b adaptive"]));
    }

    #[test]
    fn tools_accept_any_alternative() {
        let checks = tools(|n| (n == "scrot").then(|| PathBuf::from("/usr/local/bin/scrot")));
        let shots = checks.iter().find(|c| c.what.starts_with("screenshots:")).unwrap();
        assert_eq!(shots.level, Level::Pass);
        assert!(shots.what.ends_with("/usr/local/bin/scrot"));
        let wm = checks.iter().find(|c| c.what.starts_with("window manager:")).unwrap();
        assert_eq!(wm.level, Level::Fail);
        assert_eq!(wm.fix.as_deref(), Some("pkg install bspwm"));
        let wallpaper = checks.iter().find(|c| c.what.starts_with("wallpaper:")).unwrap();
        assert_eq!(wallpaper.level, Level::Warn);
    }

    #[test]
    fn wpa_ping_needs_pong() {
        assert_eq!(wpa_verdict("wlan0", "PONG\n").level, Level::Pass);
        let denied =
            wpa_verdict("wlan0", "Failed to connect to non-global ctrl_ifname: wlan0  error: Permission denied\n");
        assert_eq!(denied.level, Level::Fail);
        assert!(denied.what.contains("Permission denied"));
        assert_eq!(wpa_verdict("wlan0", "").level, Level::Fail);
    }

    #[test]
    fn groups_match_whole_names() {
        assert!(in_group("tim wheel video operator\n", "video"));
        assert!(!in_group("tim wheel videoext\n", "video"));
    }

    #[test]
    fn lid_none_warns() {
        assert_eq!(lid_verdict("NONE\n").level, Level::Warn);
        assert_eq!(lid_verdict("S3\n").level, Level::Pass);
    }

    #[test]
    fn renders_a_fix_under_each_problem() {
        let text = render(&[pass("doas zzz"), bad(Level::Fail, "doas shutdown -p now: not permitted", "run it")]);
        assert_eq!(text, "PASS  doas zzz\nFAIL  doas shutdown -p now: not permitted\n      fix: run it\n");
    }
}
