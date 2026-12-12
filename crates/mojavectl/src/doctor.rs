use std::fmt::Write;
use std::fs::OpenOptions;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mojave_core::config::{Renderer, RendererChoice};
use mojave_core::ipc::{Request, Response};
use mojave_core::system::{Geometry, Screen};
use mojave_core::wallpaper::WallpaperSource;
use mojave_core::window::WindowRole;
use mojave_core::{Config, paths};
use mojave_platform::bspwm::{self, BspMonitor};
use mojave_platform::x11::{self, Acceleration, ClientWindow};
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
const DOCK: &str = "_NET_WM_WINDOW_TYPE_DOCK";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Pass,
    Skip,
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

fn skip(what: impl Into<String>) -> Check {
    Check { level: Level::Skip, what: what.into(), fix: None }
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
const REINSTALL: &str = "install this Mojave build (dist/freebsd/install.sh), then log out and in";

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

#[derive(Debug, Default)]
struct Hardware {
    vm: Option<String>,
    lid: bool,
    wlan: Vec<String>,
    cpufreq: bool,
}

fn sysctl(name: &str) -> Option<String> {
    run("sysctl", &["-n", name]).filter(|(ok, _)| *ok).map(|(_, v)| v.trim().to_owned())
}

fn hardware() -> Hardware {
    Hardware {
        vm: sysctl("kern.vm_guest").filter(|v| !v.is_empty() && v != "none"),
        lid: sysctl("dev.acpi_lid.0.%desc").is_some(),
        wlan: sysctl("net.wlan.devices").map(|v| v.split_whitespace().map(str::to_owned).collect()).unwrap_or_default(),
        cpufreq: sysctl("dev.cpu.0.freq").is_some(),
    }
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

fn wifi_verdict(devices: &[String], sockets: &[String]) -> Option<Check> {
    match (devices.first(), sockets.is_empty()) {
        (None, true) => Some(skip("Wi-Fi: no wireless device")),
        (Some(dev), true) => Some(bad(
            Level::Warn,
            format!("Wi-Fi: {} found, but wpa_supplicant isn't running", devices.join(", ")),
            format!("sysrc wlans_{dev}=wlan0 ifconfig_wlan0=\"WPA DHCP\"; service netif restart"),
        )),
        (_, false) => None,
    }
}

fn in_group(id_gn: &str, group: &str) -> bool {
    id_gn.split_whitespace().any(|g| g == group)
}

fn lid_verdict(lid: bool, state: Option<&str>) -> Check {
    match (lid, state.map(str::trim)) {
        (false, _) => skip("lid switch: none on this machine"),
        (true, Some("NONE")) => bad(
            Level::Warn,
            "closing the lid does nothing (hw.acpi.lid_switch_state=NONE)",
            "add hw.acpi.lid_switch_state=S3 to /etc/sysctl.conf, or run install.sh",
        ),
        (true, Some(s)) => pass(format!("lid close: {s}")),
        (true, None) => bad(Level::Warn, "lid switch: hw.acpi.lid_switch_state is unreadable", "sysctl hw.acpi"),
    }
}

fn backlight_verdict(hw: &Hardware) -> Check {
    match &hw.vm {
        Some(vm) => skip(format!("brightness: no backlight device ({vm} virtual machine)")),
        None if hw.lid => bad(
            Level::Warn,
            "brightness: this laptop's panel has no backlight device",
            "load the GPU driver: pkg install drm-kmod; sysrc kld_list+=i915kms (Intel) or amdgpu (AMD); reboot",
        ),
        None => skip("brightness: no backlight device (external monitor)"),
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

fn geometry(g: Geometry) -> String {
    format!("{}x{}+{}+{}", g.width, g.height, g.x, g.y)
}

struct Desktop<'a> {
    screen: &'a Screen,
    windows: &'a [ClientWindow],
    managed: &'a [(u64, String)],
    monitors: &'a [BspMonitor],
    ignore_struts: Option<bool>,
    shell_running: bool,
}

fn bar_checks(d: &Desktop) -> Vec<Check> {
    let mut out = Vec::new();
    let bars: Vec<&ClientWindow> =
        d.windows.iter().filter(|w| w.class == "mojave-shell" && w.viewable && !w.override_redirect).collect();
    let Some(bar) = bars.first() else {
        out.push(if d.shell_running {
            bad(
                Level::Fail,
                "bar: mojave-shell runs, but no window has WM_CLASS mojave-shell, so bspwm can't recognise it",
                REINSTALL,
            )
        } else {
            bad(Level::Fail, "bar: mojave-shell isn't running", "bspc wm -r; see ~/.local/state/mojave/session.log")
        });
        return out;
    };
    if bars.len() > 1 {
        out.push(bad(
            Level::Fail,
            format!("bar: {} mojave-shell windows", bars.len()),
            "pkill -x mojave-shell; bspc wm -r",
        ));
    }
    if !bar.window_type.iter().any(|t| t == DOCK) {
        out.push(bad(Level::Fail, format!("bar: window type is {} instead of {DOCK}", types(bar)), REINSTALL));
    }
    if d.managed.iter().any(|(id, class)| *id == bar.id || class == "mojave-shell") {
        out.push(bad(
            Level::Fail,
            "bar: bspwm manages (tiles) the bar window",
            "mojavectl generate bspwm --write; bspc wm -r",
        ));
    }
    let Some(primary) = d.screen.primary() else { return out };
    let m = primary.geometry;
    let g = bar.geometry;
    if (g.x, g.y, g.width) != (m.x, m.y, m.width) {
        out.push(bad(
            Level::Fail,
            format!("bar: window is {}, but the primary monitor is {}", geometry(g), geometry(m)),
            "pkill -x mojave-shell (it restarts and reads the monitors again)",
        ));
    } else if out.is_empty() {
        out.push(pass(format!("bar: dock across the primary monitor at {}", geometry(g))));
    }
    out.extend(reserved_check(d, bar, m));
    out
}

fn types(w: &ClientWindow) -> String {
    if w.window_type.is_empty() { "unset (normal)".into() } else { w.window_type.join(", ") }
}

fn reserved_check(d: &Desktop, bar: &ClientWindow, monitor: Geometry) -> Vec<Check> {
    let mut out = Vec::new();
    let Some(bsp) = bspwm::monitor_at(d.monitors, monitor) else {
        out.push(bad(Level::Warn, format!("bar: bspwm has no monitor at {}", geometry(monitor)), "bspc wm -r"));
        return out;
    };
    let room = bar.strut.as_ref().and_then(|s| s.get(2)).map(|top| *top as i64 - i64::from(monitor.y));
    match room {
        Some(room) if room != i64::from(bsp.top_padding) => out.push(bad(
            Level::Warn,
            format!("bar: bspwm keeps {}px free on {}, the bar needs {room}px", bsp.top_padding, bsp.name),
            "pkill -x mojave-shell (it sets the padding again when it starts)",
        )),
        Some(room) => out.push(pass(format!("bar: {room}px reserved on {} (strut and bspwm padding agree)", bsp.name))),
        None if bsp.top_padding <= 0 => out.push(bad(
            Level::Warn,
            format!("bar: no room reserved on {}; tiled windows go under the bar", bsp.name),
            "pkill -x mojave-shell",
        )),
        None => out.push(pass(format!("bar: {}px reserved on {}", bsp.top_padding, bsp.name))),
    }
    if bar.strut.is_some() && d.ignore_struts == Some(false) {
        out.push(bad(
            Level::Warn,
            "bar: bspwm applies the bar's strut on top of the padding Mojave sets, so the room can be counted twice",
            "mojavectl generate bspwm --write; bspc wm -r",
        ));
    }
    out
}

fn window_checks(d: &Desktop) -> Vec<Check> {
    let mut out = Vec::new();
    for w in d.windows.iter().filter(|w| w.viewable && w.class != "mojave-shell") {
        let Some(role) = WindowRole::of_class(&w.class) else { continue };
        if let Some(want) = role.window_type()
            && !w.window_type.iter().any(|t| t == want)
        {
            out.push(bad(
                Level::Fail,
                format!("{}: window type is {} instead of {want}", w.class, types(w)),
                REINSTALL,
            ));
        }
        if !role.managed() && d.managed.iter().any(|(id, _)| *id == w.id) {
            out.push(bad(
                Level::Fail,
                format!("{}: bspwm manages a window that should be unmanaged", w.class),
                "mojavectl generate bspwm --write; bspc wm -r",
            ));
        }
        if role.override_redirect() && !w.override_redirect {
            out.push(bad(Level::Warn, format!("{}: window isn't override-redirect", w.class), REINSTALL));
        }
    }
    let nameless = d.managed.iter().filter(|(_, class)| class.is_empty()).count();
    if nameless > 0 {
        out.push(bad(
            Level::Warn,
            format!("{nameless} managed window(s) without WM_CLASS; bspwm rules can't match them"),
            format!("if Mojave windows are among them: {REINSTALL}"),
        ));
    }
    out
}

fn monitor_check(screen: &Screen, monitors: &[BspMonitor]) -> Check {
    let list: Vec<String> = screen
        .monitors
        .iter()
        .map(|m| {
            let name = if m.name.is_empty() { "screen" } else { &m.name };
            format!("{name} {}{}", geometry(m.geometry), if m.primary { " (primary)" } else { "" })
        })
        .collect();
    let missing: Vec<String> = screen
        .monitors
        .iter()
        .filter(|m| !monitors.iter().any(|b| b.rectangle == Some(m.geometry)))
        .map(|m| geometry(m.geometry))
        .collect();
    if !monitors.is_empty() && !missing.is_empty() {
        return bad(
            Level::Warn,
            format!("monitors: bspwm has no monitor matching {} (RandR: {})", missing.join(", "), list.join(", ")),
            "bspc wm -r",
        );
    }
    pass(format!("monitors ({}x{} screen): {}", screen.width, screen.height, list.join(", ")))
}

fn renderer_check(setting: Renderer, env: Option<&str>, accel: &Acceleration) -> Check {
    let gpu = || match &accel.render_node {
        Some(node) => format!("{} with DRI3", node.display()),
        None => "no usable /dev/dri render node".into(),
    };
    let reason = || match (&accel.render_node, accel.dri3) {
        (None, _) => "no /dev/dri render node",
        (Some(_), false) => "the X server has no DRI3",
        (Some(_), true) => "",
    };
    match setting.choose(env, || accel.available()) {
        RendererChoice::GtkDefault => pass(format!("GTK rendering: GPU ({})", gpu())),
        RendererChoice::Software => {
            pass(format!("GTK rendering: cairo (software): {}; normal for VMs and framebuffer drivers", reason()))
        }
        RendererChoice::Configured(name @ ("ngl" | "vulkan")) if !accel.available() => bad(
            Level::Warn,
            format!("GTK rendering: appearance.renderer forces {name}, but {}: Mesa renders on the CPU", reason()),
            "mojavectl config set appearance.renderer auto",
        ),
        RendererChoice::Configured(name) => pass(format!("GTK rendering: {name} (appearance.renderer)")),
        RendererChoice::Environment => {
            pass(format!("GTK rendering: GSK_RENDERER={} from the environment", env.unwrap_or("")))
        }
    }
}

fn duplicate_check(name: &str, pids: &[u32]) -> Option<Check> {
    (pids.len() > 1).then(|| {
        let list: Vec<String> = pids.iter().map(u32::to_string).collect();
        let fix =
            if name == "bspwm" { "log out and in again".to_owned() } else { format!("pkill -x {name}; bspc wm -r") };
        bad(Level::Fail, format!("{} copies of {name} running (pids {})", pids.len(), list.join(" ")), fix)
    })
}

fn png_size(path: &Path) -> Result<(u32, u32), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    Ok((info.width, info.height))
}

fn library_state(source: &WallpaperSource) -> Option<Result<(u32, u32), String>> {
    use mojave_theme::library::{self, Library};
    let path = match source {
        WallpaperSource::Scene(_) => return None,
        WallpaperSource::Imported(id) => match Library::open_default().get(id) {
            Some(found) => found.path,
            None => return Some(Err("it is not in the wallpaper library".into())),
        },
        WallpaperSource::File(path) => path.clone(),
    };
    Some(library::decode(&path).map(|p| (p.width, p.height)).map_err(|e| format!("{}: {e}", path.display())))
}

fn wallpaper_checks(
    config: &Config,
    root: Option<u64>,
    screen: &Screen,
    cache: Option<Result<(u32, u32), String>>,
    picture: Option<Result<(u32, u32), String>>,
) -> Vec<Check> {
    let w = &config.wallpaper;
    let mut out = Vec::new();
    let path = paths::cache_dir().join("wallpaper.png");
    let redraw = "pkill -x mojaved; bspc wm -r (mojaved redraws it when it starts)";
    let log = "grep 'mojaved: wallpaper' ~/.local/state/mojave/session.log";
    let cache_matches = |out: &mut Vec<Check>, what: &str, required: bool| match &cache {
        None if required => out.push(bad(
            Level::Fail,
            format!("wallpaper: mojaved hasn't drawn the {what} ({} is missing)", path.display()),
            log,
        )),
        None => {}
        Some(Err(e)) => {
            out.push(bad(Level::Fail, format!("wallpaper: {} is not a valid PNG: {e}", path.display()), redraw))
        }
        Some(Ok((cw, ch))) if (*cw, *ch) != (screen.width, screen.height) => out.push(bad(
            Level::Warn,
            format!("wallpaper: drawn for {cw}x{ch}, but the screen is {}x{}", screen.width, screen.height),
            redraw,
        )),
        Some(Ok(_)) => {}
    };
    match &w.source {
        WallpaperSource::Scene(id) => {
            let animated = w.animate;
            let before = out.len();
            cache_matches(&mut out, "adaptive wallpaper", !animated);
            if out.len() == before {
                let how = if animated { format!("animated at {} fps", w.fps()) } else { "still".to_owned() };
                out.push(pass(format!("wallpaper: {} ({how}), every monitor", id.label())));
            }
        }
        WallpaperSource::Imported(id) => match picture {
            Some(Ok((pw, ph))) => {
                out.push(pass(format!("wallpaper: imported:{id}, {pw}x{ph}, {}", w.scaling.id())));
                cache_matches(&mut out, "imported wallpaper", false);
            }
            Some(Err(e)) => out.push(bad(
                Level::Fail,
                format!("wallpaper: imported:{id} cannot be shown ({e}); mojaved falls back to the default scene"),
                "pick another in Settings › Appearance",
            )),
            None => {}
        },
        WallpaperSource::File(p) => match picture {
            Some(Ok(_)) => out.push(bad(
                Level::Warn,
                format!("wallpaper: {} is a legacy path; mojaved imports it into the library", p.display()),
                "restart mojaved, or pick the image again in Settings › Appearance",
            )),
            Some(Err(e)) => out.push(bad(
                Level::Fail,
                format!("wallpaper: {} cannot be imported ({e}); mojaved falls back to the default scene", p.display()),
                "pick another in Settings › Appearance",
            )),
            None => {}
        },
    }
    if root.is_none() {
        out.push(bad(Level::Fail, "wallpaper: the root window has no background pixmap (_XROOTPMAP_ID)", log));
    }
    out
}

fn pids(name: &str) -> Vec<u32> {
    let uid = unsafe { libc::getuid() }.to_string();
    run("pgrep", &["-x", "-U", &uid, name])
        .map(|(_, text)| text.lines().filter_map(|l| l.trim().parse().ok()).collect())
        .unwrap_or_default()
}

fn x_session(config: &Config, out: &mut Vec<Check>) {
    let screen = match x11::screen() {
        Ok(s) => s,
        Err(e) => {
            out.push(bad(Level::Fail, format!("X screen: {e}"), "check DISPLAY and XAUTHORITY"));
            return;
        }
    };
    let env = std::env::var("GSK_RENDERER").ok();
    out.push(renderer_check(config.appearance.renderer, env.as_deref(), &x11::acceleration()));

    let mut running = Vec::new();
    for name in ["bspwm", "sxhkd", "picom", "mojaved", "mojave-shell"] {
        let found = pids(name);
        out.extend(duplicate_check(name, &found));
        running.push((name, !found.is_empty()));
    }
    let dump = run("bspc", &["wm", "-d"]).filter(|(ok, _)| *ok).map(|(_, t)| t).unwrap_or_default();
    let monitors = bspwm::parse_monitors(&dump).unwrap_or_default();
    let managed = bspwm::managed_clients(&dump).unwrap_or_default();
    let ignore_struts = run("bspc", &["config", "ignore_ewmh_struts"]).map(|(_, v)| v.trim() == "true");
    out.push(monitor_check(&screen, &monitors));
    match x11::client_windows() {
        Ok(windows) => {
            let d = Desktop {
                screen: &screen,
                windows: &windows,
                managed: &managed,
                monitors: &monitors,
                ignore_struts,
                shell_running: running.iter().any(|(n, r)| *n == "mojave-shell" && *r),
            };
            out.extend(bar_checks(&d));
            out.extend(window_checks(&d));
        }
        Err(e) => out.push(bad(Level::Fail, format!("X windows: {e}"), "check DISPLAY and XAUTHORITY")),
    }
    let cache = paths::cache_dir().join("wallpaper.png");
    let cache = cache.exists().then(|| png_size(&cache));
    let picture = library_state(&config.wallpaper.source);
    out.extend(wallpaper_checks(config, x11::root_pixmap().ok().flatten(), &screen, cache, picture));
}

fn session(ctl: &Ctl, config: &Config, out: &mut Vec<Check>) {
    if std::env::var_os("DISPLAY").is_none() {
        out.push(skip("session: not inside an X session; run `mojavectl doctor` in a terminal in the session"));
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
    x_session(config, out);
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

fn wifi(hw: &Hardware, out: &mut Vec<Check>) {
    let sockets: Vec<String> = std::fs::read_dir(WPA_DIR)
        .map(|dir| {
            dir.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_socket()))
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    out.extend(wifi_verdict(&hw.wlan, &sockets));
    for iface in sockets {
        let ping = run("wpa_cli", &["-p", WPA_DIR, "-i", &iface, "ping"]).map_or_else(String::new, |(_, t)| t);
        out.push(wpa_verdict(&iface, &ping));
    }
}

fn backlight(hw: &Hardware, out: &mut Vec<Check>) {
    let devices: Vec<PathBuf> =
        std::fs::read_dir(BACKLIGHT_DIR).map(|dir| dir.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    if devices.is_empty() {
        out.push(backlight_verdict(hw));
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

fn system(hw: &Hardware, out: &mut Vec<Check>) {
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
    out.push(lid_verdict(hw.lid, sysctl("hw.acpi.lid_switch_state").as_deref()));
    out.push(if Path::new(DEVD_PIPE).exists() {
        pass("devd: lid and power-button suspends lock first")
    } else {
        bad(Level::Warn, format!("{DEVD_PIPE} is missing: suspends won't lock first"), "service devd start")
    });
    let rc = |var: &str| run("sysrc", &["-n", var]).is_some_and(|(ok, v)| ok && v.trim() == "YES");
    out.push(if !hw.cpufreq {
        skip("power profiles: no CPU frequency control (cpufreq) on this machine")
    } else if rc("powerd_enable") {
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

fn terminal(config: &Config, out: &mut Vec<Check>) {
    let program = config.launcher.terminal.split_whitespace().next().unwrap_or_default().to_owned();
    out.push(match find(&program) {
        Some(path) => pass(format!("terminal: {}", path.display())),
        None => bad(
            Level::Warn,
            format!("terminal `{program}` not found on PATH"),
            "pkg install alacritty, or set launcher.terminal in Settings",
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
    let config = Config::load(&paths::config_file()).unwrap_or_default();
    let hw = hardware();
    if let Some(vm) = &hw.vm {
        out.push(pass(format!("machine: {vm} virtual machine; checks for hardware it lacks are skipped")));
    }
    out.extend(tools(find));
    terminal(&config, &mut out);
    system(&hw, &mut out);
    doas(&mut out);
    wifi(&hw, &mut out);
    backlight(&hw, &mut out);
    session(ctl, &config, &mut out);
    out
}

pub fn render(checks: &[Check]) -> String {
    let mut s = String::new();
    for c in checks {
        let tag = match c.level {
            Level::Pass => "PASS",
            Level::Skip => "SKIP",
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
    use mojave_core::system::Monitor;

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
        assert!(checks.iter().all(|c| !c.what.contains("xwallpaper")));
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
    fn missing_hardware_is_skipped_not_warned() {
        assert_eq!(wifi_verdict(&[], &[]).map(|c| c.level), Some(Level::Skip));
        let unconfigured = wifi_verdict(&["iwm0".into()], &[]).unwrap();
        assert_eq!(unconfigured.level, Level::Warn);
        assert!(unconfigured.fix.unwrap().contains("wlans_iwm0=wlan0"));
        assert!(wifi_verdict(&["iwm0".into()], &["wlan0".into()]).is_none(), "the socket check takes over");

        assert_eq!(lid_verdict(false, Some("NONE")).level, Level::Skip, "VMs and desktops report NONE too");
        assert_eq!(lid_verdict(true, Some("NONE\n")).level, Level::Warn);
        assert_eq!(lid_verdict(true, Some("S3\n")).level, Level::Pass);

        let vm = Hardware { vm: Some("vmware".into()), ..Default::default() };
        let check = backlight_verdict(&vm);
        assert_eq!(check.level, Level::Skip);
        assert!(check.fix.is_none() && check.what.contains("vmware"));
        assert_eq!(backlight_verdict(&Hardware::default()).level, Level::Skip);
        let laptop = backlight_verdict(&Hardware { lid: true, ..Default::default() });
        assert_eq!(laptop.level, Level::Warn);
        assert!(laptop.fix.unwrap().contains("drm-kmod"));
    }

    #[test]
    fn groups_match_whole_names() {
        assert!(in_group("tim wheel video operator\n", "video"));
        assert!(!in_group("tim wheel videoext\n", "video"));
    }

    #[test]
    fn renders_a_fix_under_each_problem() {
        let text = render(&[
            pass("doas zzz"),
            skip("Wi-Fi: no wireless device"),
            bad(Level::Fail, "doas shutdown -p now: not permitted", "run it"),
        ]);
        assert_eq!(
            text,
            "PASS  doas zzz\nSKIP  Wi-Fi: no wireless device\nFAIL  doas shutdown -p now: not permitted\n      fix: run it\n"
        );
    }

    fn g(x: i32, y: i32, width: u32, height: u32) -> Geometry {
        Geometry { x, y, width, height }
    }

    fn vm_screen() -> Screen {
        Screen {
            width: 2358,
            height: 1280,
            monitors: vec![Monitor { name: "default".into(), primary: true, geometry: g(0, 0, 2358, 1280) }],
        }
    }

    fn bar(window_type: &[&str], geometry: Geometry, strut_top: Option<u64>) -> ClientWindow {
        ClientWindow {
            id: 0x1a00003,
            instance: "mojave-shell".into(),
            class: "mojave-shell".into(),
            window_type: window_type.iter().map(|s| (*s).to_owned()).collect(),
            override_redirect: false,
            viewable: true,
            geometry,
            strut: strut_top.map(|t| vec![0, 0, t, 0, 0, 0, 0, 0, 0, 2357, 0, 0]),
        }
    }

    fn bsp(top_padding: i32) -> Vec<BspMonitor> {
        vec![BspMonitor { id: 1, name: "default".into(), rectangle: Some(g(0, 0, 2358, 1280)), top_padding }]
    }

    fn levels(checks: &[Check]) -> Vec<Level> {
        checks.iter().map(|c| c.level).collect()
    }

    #[test]
    fn a_docked_bar_with_matching_padding_passes() {
        let screen = vm_screen();
        let windows = [bar(&[DOCK], g(0, 0, 2358, 26), Some(26))];
        let monitors = bsp(26);
        let d = Desktop {
            screen: &screen,
            windows: &windows,
            managed: &[],
            monitors: &monitors,
            ignore_struts: Some(true),
            shell_running: true,
        };
        let checks = bar_checks(&d);
        assert_eq!(levels(&checks), [Level::Pass, Level::Pass], "{checks:?}");
        assert!(window_checks(&d).is_empty());
    }

    #[test]
    fn the_reported_tiled_bar_fails() {
        let screen = vm_screen();
        let mut tiled = bar(&["_NET_WM_WINDOW_TYPE_NORMAL"], g(8, 8, 1163, 1264), None);
        tiled.class.clear();
        tiled.instance.clear();
        let windows = [tiled];
        let managed = [(0x1a00003, String::new())];
        let monitors = bsp(0);
        let d = Desktop {
            screen: &screen,
            windows: &windows,
            managed: &managed,
            monitors: &monitors,
            ignore_struts: Some(false),
            shell_running: true,
        };
        let checks = bar_checks(&d);
        assert_eq!(levels(&checks), [Level::Fail]);
        assert!(checks[0].what.contains("WM_CLASS"));
        let others = window_checks(&d);
        assert_eq!(levels(&others), [Level::Warn]);
        assert!(others[0].what.contains("without WM_CLASS"));
    }

    #[test]
    fn wrong_type_geometry_padding_and_double_struts_are_reported() {
        let screen = vm_screen();
        let windows = [bar(&[], g(0, 0, 1920, 26), Some(26))];
        let managed = [(0x1a00003, "mojave-shell".to_owned())];
        let monitors = bsp(52);
        let d = Desktop {
            screen: &screen,
            windows: &windows,
            managed: &managed,
            monitors: &monitors,
            ignore_struts: Some(false),
            shell_running: true,
        };
        let checks = bar_checks(&d);
        let text: Vec<&str> = checks.iter().map(|c| c.what.as_str()).collect();
        assert_eq!(levels(&checks), [Level::Fail, Level::Fail, Level::Fail, Level::Warn, Level::Warn], "{text:?}");
        assert!(text[0].contains("unset (normal)"));
        assert!(text[1].contains("manages"));
        assert!(text[2].contains("1920x26+0+0") && text[2].contains("2358x1280+0+0"));
        assert!(text[3].contains("52px") && text[3].contains("26px"));
        assert!(text[4].contains("twice"));
    }

    #[test]
    fn bar_on_a_monitor_bspwm_doesnt_know_and_duplicates() {
        let screen = vm_screen();
        let windows = [bar(&[DOCK], g(0, 0, 2358, 26), Some(26)), bar(&[DOCK], g(0, 0, 2358, 26), Some(26))];
        let d = Desktop {
            screen: &screen,
            windows: &windows,
            managed: &[],
            monitors: &[],
            ignore_struts: Some(true),
            shell_running: true,
        };
        assert_eq!(levels(&bar_checks(&d)), [Level::Fail, Level::Warn]);
        assert!(duplicate_check("mojaved", &[10]).is_none());
        let dup = duplicate_check("mojave-shell", &[10, 11]).unwrap();
        assert_eq!(dup.level, Level::Fail);
        assert!(dup.what.contains("10 11"));
    }

    #[test]
    fn overlays_must_carry_their_roles() {
        let screen = vm_screen();
        let mut launcher = bar(&["_NET_WM_WINDOW_TYPE_NORMAL"], g(900, 450, 560, 380), None);
        launcher.class = "mojave-launcher".into();
        launcher.id = 7;
        let mut notify = bar(&["_NET_WM_WINDOW_TYPE_NOTIFICATION"], g(1950, 40, 400, 600), None);
        notify.class = "mojave-notify".into();
        notify.id = 8;
        let mut settings = bar(&["_NET_WM_WINDOW_TYPE_NORMAL"], g(0, 26, 880, 600), None);
        settings.class = "mojave-settings".into();
        settings.id = 9;
        let windows = [launcher, notify, settings];
        let managed =
            [(7, "mojave-launcher".to_owned()), (8, "mojave-notify".to_owned()), (9, "mojave-settings".to_owned())];
        let d = Desktop {
            screen: &screen,
            windows: &windows,
            managed: &managed,
            monitors: &[],
            ignore_struts: Some(true),
            shell_running: true,
        };
        let checks = window_checks(&d);
        let text: Vec<&str> = checks.iter().map(|c| c.what.as_str()).collect();
        assert_eq!(levels(&checks), [Level::Fail, Level::Fail], "{text:?}");
        assert!(text[0].starts_with("mojave-launcher: window type"));
        assert!(text[1].starts_with("mojave-notify: bspwm manages"));
    }

    #[test]
    fn monitors_must_match_between_randr_and_bspwm() {
        let screen = vm_screen();
        assert_eq!(monitor_check(&screen, &bsp(0)).level, Level::Pass);
        assert!(monitor_check(&screen, &bsp(0)).what.contains("default 2358x1280+0+0 (primary)"));
        let stale = [BspMonitor { rectangle: Some(g(0, 0, 1920, 1080)), ..bsp(0).remove(0) }];
        assert_eq!(monitor_check(&screen, &stale).level, Level::Warn);
        assert_eq!(monitor_check(&Screen::single(800, 600), &[]).level, Level::Pass);
    }

    #[test]
    fn software_rendering_is_fine_unless_gl_is_forced() {
        let none = Acceleration { render_node: None, dri3: false };
        let gpu = Acceleration { render_node: Some("/dev/dri/renderD128".into()), dri3: true };
        let vm = renderer_check(Renderer::Auto, None, &none);
        assert_eq!(vm.level, Level::Pass);
        assert!(vm.what.contains("cairo") && vm.what.contains("render node"));
        assert!(renderer_check(Renderer::Auto, None, &gpu).what.contains("renderD128"));
        let forced = renderer_check(Renderer::Gl, None, &none);
        assert_eq!(forced.level, Level::Warn);
        assert_eq!(forced.fix.as_deref(), Some("mojavectl config set appearance.renderer auto"));
        assert_eq!(renderer_check(Renderer::Vulkan, None, &gpu).level, Level::Pass);
        let no_dri3 = Acceleration { render_node: Some("/dev/dri/renderD128".into()), dri3: false };
        assert!(renderer_check(Renderer::Auto, None, &no_dri3).what.contains("DRI3"));
    }

    #[test]
    fn wallpaper_checks_follow_the_selection() {
        let screen = vm_screen();
        let mut c = Config::default();
        c.wallpaper.animate = false;
        let check = |c: &Config, root, cache, picture| levels(&wallpaper_checks(c, root, &screen, cache, picture));
        assert_eq!(check(&c, Some(1), Some(Ok((2358, 1280))), None), [Level::Pass]);
        assert_eq!(check(&c, Some(1), Some(Ok((1920, 1080))), None), [Level::Warn]);
        assert_eq!(check(&c, None, Some(Err("unexpected end of file".into())), None), [Level::Fail, Level::Fail]);
        assert_eq!(check(&c, None, None, None), [Level::Fail, Level::Fail]);

        c.wallpaper.animate = true;
        assert_eq!(check(&c, Some(1), None, None), [Level::Pass], "an animation has no still on disk");
        assert_eq!(check(&c, Some(1), Some(Err("bad".into())), None), [Level::Fail]);

        c.wallpaper.source = WallpaperSource::Imported("0123456789abcdef".into());
        assert_eq!(check(&c, Some(1), None, Some(Ok((4000, 3000)))), [Level::Pass]);
        assert_eq!(check(&c, Some(1), None, Some(Err("it is not in the wallpaper library".into()))), [Level::Fail]);
        c.wallpaper.source = WallpaperSource::File("/nonexistent/mojave.png".into());
        assert_eq!(check(&c, Some(1), None, Some(Ok((10, 10)))), [Level::Warn], "legacy path awaiting import");
        assert_eq!(check(&c, Some(1), None, Some(Err("missing".into()))), [Level::Fail]);
    }

    #[test]
    fn png_validity() {
        let dir = std::env::temp_dir().join(format!("mojavectl-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("a.png");
        mojave_theme::wallpaper::save_png(&[1, 2, 3, 255].repeat(6), 3, 2, &png).unwrap();
        assert_eq!(png_size(&png), Ok((3, 2)));
        let bytes = std::fs::read(&png).unwrap();
        std::fs::write(&png, &bytes[..bytes.len() - 20]).unwrap();
        assert!(png_size(&png).is_err(), "truncated");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
