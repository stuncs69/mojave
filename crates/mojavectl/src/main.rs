mod doctor;
mod local;
mod show;

use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use mojave_core::config::{Action, ScreenshotMode};
use mojave_core::ipc::{Client, Request, Response, Topic};
use mojave_core::notify::{NewNotification, Urgency};
use mojave_core::phase::{AppearanceMode, Phase};
use mojave_core::{Config, paths};
use mojave_platform::Platform;
use mojave_platform::clock::{now, unix_now};
use mojave_theme::{Appearance, export};
use serde::Serialize;

#[derive(Parser)]
#[command(name = "mojavectl", version, about = "Control the Mojave Adaptive desktop")]
struct Cli {
    #[arg(long, global = true, help = "Print raw JSON")]
    json: bool,
    #[arg(
        long,
        global = true,
        value_name = "PATH",
        help = "mojaved socket (default: $MOJAVE_SOCKET or the runtime dir)"
    )]
    socket: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Show daemon status")]
    Status,
    #[command(about = "Check that mojaved answers")]
    Ping,
    #[command(about = "Show or change the appearance phase")]
    Phase {
        #[command(subcommand)]
        action: Option<PhaseCmd>,
    },
    #[command(about = "Post a notification")]
    Notify {
        summary: String,
        body: Option<String>,
        #[arg(long, default_value = "mojavectl")]
        app: String,
        #[arg(long, default_value = "normal", value_name = "low|normal|critical")]
        urgency: Urgency,
        #[arg(long, value_name = "NAME")]
        icon: Option<String>,
    },
    #[command(about = "List or manage notifications")]
    Notifications {
        #[command(subcommand)]
        action: Option<NotificationsCmd>,
    },
    #[command(about = "Read or change config.toml")]
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
    #[command(about = "List workspaces")]
    Workspaces,
    #[command(about = "Focus workspace N (1-based)")]
    Workspace {
        #[arg(value_parser = clap::value_parser!(u32).range(1..))]
        n: u32,
    },
    #[command(about = "Send a desktop action to the shell")]
    Action {
        name: ActionName,
        #[arg(help = "Workspace number for `workspace`")]
        n: Option<u32>,
    },
    #[command(about = "Stream daemon events")]
    Events {
        #[arg(long = "topic", value_enum, help = "Limit to these topics (repeatable)")]
        topics: Vec<TopicArg>,
    },
    #[command(about = "Show host information and a system sample")]
    Sysinfo,
    #[command(about = "Print the design tokens of a phase")]
    Theme {
        #[arg(long)]
        phase: Option<Phase>,
        #[arg(long, value_enum)]
        format: Option<ThemeFormat>,
    },
    #[command(about = "Render the configured wallpaper (scene or image) to a PNG")]
    Wallpaper {
        #[arg(long)]
        phase: Option<Phase>,
        #[arg(long, help = "Minute of day for the sun position")]
        minute: Option<f64>,
        #[arg(long, value_name = "SLUG", help = "Render this scene instead of the configured wallpaper")]
        scene: Option<mojave_core::wallpaper::SceneId>,
        #[arg(long, default_value_t = 0.0, value_name = "SECONDS", help = "Animation time of a scene")]
        time: f64,
        #[arg(long, value_parser = parse_size, default_value = "1920x1080", value_name = "WxH")]
        size: (u32, u32),
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
    },
    #[command(about = "Generate bspwm, sxhkd, picom or Xresources configuration")]
    Generate {
        target: Target,
        #[arg(long, help = "Write into the Mojave config directory instead of printing")]
        write: bool,
    },
    #[command(about = "Check the system setup: packages, doas rules, Wi-Fi, brightness, session")]
    Doctor,
}

#[derive(Subcommand)]
enum PhaseCmd {
    #[command(about = "adaptive, dawn, daylight, dusk or night")]
    Set { mode: AppearanceMode },
    #[command(about = "Pin the phase after the current one")]
    Next,
    #[command(about = "Run the daemon clock SCALE times faster (1 = real time)")]
    Speed { scale: f64 },
}

#[derive(Subcommand)]
enum NotificationsCmd {
    List,
    Clear,
    Dismiss {
        id: u32,
    },
    #[command(about = "Do not disturb")]
    Dnd {
        state: OnOff,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Path,
    Get { key: Option<String> },
    Set { key: String, value: String },
    Reload,
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum ActionName {
    Launcher,
    ControlCenter,
    Notifications,
    Shortcuts,
    SwitchWindow,
    Settings,
    Files,
    Monitor,
    Terminal,
    Close,
    Monocle,
    NextPhase,
    Logout,
    Lock,
    VolumeUp,
    VolumeDown,
    Mute,
    BrightnessUp,
    BrightnessDown,
    PlayPause,
    Next,
    Previous,
    ScreenshotScreen,
    ScreenshotWindow,
    ScreenshotArea,
    Workspace,
}

#[derive(Clone, Copy, ValueEnum)]
enum TopicArg {
    Appearance,
    Notifications,
    Config,
    Workspaces,
    System,
    Actions,
    Tray,
    Osd,
}

impl From<TopicArg> for Topic {
    fn from(t: TopicArg) -> Self {
        match t {
            TopicArg::Appearance => Topic::Appearance,
            TopicArg::Notifications => Topic::Notifications,
            TopicArg::Config => Topic::Config,
            TopicArg::Workspaces => Topic::Workspaces,
            TopicArg::System => Topic::System,
            TopicArg::Actions => Topic::Actions,
            TopicArg::Tray => Topic::Tray,
            TopicArg::Osd => Topic::Osd,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ThemeFormat {
    Css,
    Json,
    Hex,
}

#[derive(Clone, Copy, ValueEnum)]
enum Target {
    Bspwm,
    Sxhkd,
    Picom,
    Xresources,
    #[value(help = "alacritty colours, font and opacity (alacritty/; your own alacritty.toml wins)")]
    Alacritty,
}

type Res<T = ()> = Result<T, String>;

fn parse_size(s: &str) -> Res<(u32, u32)> {
    let bad = || format!("expected WxH (e.g. 1920x1080), got `{s}`");
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(bad)?;
    let (w, h): (u32, u32) = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
    if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
        return Err(format!("size {w}x{h} out of range (1-16384)"));
    }
    Ok((w, h))
}

fn action(name: ActionName, n: Option<u32>) -> Res<Action> {
    if n.is_some() && !matches!(name, ActionName::Workspace) {
        return Err("only `action workspace` takes a number".into());
    }
    Ok(match name {
        ActionName::Launcher => Action::Launcher,
        ActionName::ControlCenter => Action::ControlCenter,
        ActionName::Notifications => Action::Notifications,
        ActionName::Shortcuts => Action::Shortcuts,
        ActionName::SwitchWindow => Action::SwitchWindow,
        ActionName::Settings => Action::Settings,
        ActionName::Files => Action::Files,
        ActionName::Monitor => Action::Monitor,
        ActionName::Terminal => Action::Terminal,
        ActionName::Close => Action::Close,
        ActionName::Monocle => Action::ToggleMonocle,
        ActionName::NextPhase => Action::NextPhase,
        ActionName::Logout => Action::Logout,
        ActionName::Lock => Action::Lock,
        ActionName::VolumeUp => Action::VolumeUp,
        ActionName::VolumeDown => Action::VolumeDown,
        ActionName::Mute => Action::ToggleMute,
        ActionName::BrightnessUp => Action::BrightnessUp,
        ActionName::BrightnessDown => Action::BrightnessDown,
        ActionName::PlayPause => Action::MediaPlayPause,
        ActionName::Next => Action::MediaNext,
        ActionName::Previous => Action::MediaPrevious,
        ActionName::ScreenshotScreen => Action::Screenshot(ScreenshotMode::Screen),
        ActionName::ScreenshotWindow => Action::Screenshot(ScreenshotMode::Window),
        ActionName::ScreenshotArea => Action::Screenshot(ScreenshotMode::Area),
        ActionName::Workspace => match n {
            Some(n @ 1..) => Action::Workspace(n),
            _ => return Err("usage: mojavectl action workspace N (N ≥ 1)".into()),
        },
    })
}

struct Ctl {
    socket: PathBuf,
    json: bool,
}

impl Ctl {
    fn try_connect(&self) -> Res<Option<Client>> {
        match Client::connect_to(&self.socket) {
            Ok(c) => {
                c.set_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
                Ok(Some(c))
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => Ok(None),
            Err(e) => Err(format!("cannot connect to {}: {e}", self.socket.display())),
        }
    }

    fn connect(&self) -> Res<Client> {
        self.try_connect()?.ok_or_else(|| self.not_running())
    }

    fn not_running(&self) -> String {
        format!("mojaved is not running (socket {})", self.socket.display())
    }

    fn request(&self, request: Request) -> Res<Response> {
        call(&mut self.connect()?, request)
    }

    fn run(&self, request: Request, human: impl FnOnce(&Response) -> String) -> Res {
        let response = self.request(request)?;
        if self.json {
            print_json(&response);
        } else {
            let text = human(&response);
            if !text.is_empty() {
                println!("{text}");
            }
        }
        Ok(())
    }

    fn config(&self, client: Option<&mut Client>) -> Res<Config> {
        match client {
            Some(c) => match call(c, Request::GetConfig { key: None })? {
                Response::Config { value } => Config::from_toml(&value).map_err(|e| e.to_string()),
                other => Err(unexpected(&other)),
            },
            None => Config::load(&paths::config_file()).map_err(|e| e.to_string()),
        }
    }

    fn current_look(&self, client: Option<&mut Client>, config: &Config) -> Res<Appearance> {
        if let Some(c) = client {
            return match call(c, Request::Appearance)? {
                Response::Appearance(a) => Ok(Appearance::resolve(a.state, a.sun)),
                other => Err(unexpected(&other)),
            };
        }
        let now = now();
        Ok(local::at(config, &now, now.minute_of_day()))
    }
}

fn call(client: &mut Client, request: Request) -> Res<Response> {
    match client.call(request) {
        Ok(Response::Error { message }) => Err(message),
        Ok(r) => Ok(r),
        Err(e) => Err(format!("mojaved: {e}")),
    }
}

fn unexpected(r: &Response) -> String {
    format!("unexpected reply from mojaved: {}", serde_json::to_string(r).unwrap_or_default())
}

fn print_json<T: Serialize>(value: &T) {
    match serde_json::to_string(value) {
        Ok(s) => println!("{s}"),
        Err(e) => eprintln!("mojavectl: {e}"),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let ctl = Ctl { socket: cli.socket.unwrap_or_else(paths::socket_path), json: cli.json };
    match dispatch(&ctl, cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mojavectl: {}", e.trim_end());
            ExitCode::FAILURE
        }
    }
}

fn dispatch(ctl: &Ctl, command: Command) -> Res {
    match command {
        Command::Status => ctl.run(Request::Status, |r| match r {
            Response::Status(s) => show::status(s),
            other => unexpected(other),
        }),
        Command::Ping => ctl.run(Request::Ping, |r| match r {
            Response::Pong { version } => format!("pong (protocol {version})"),
            other => unexpected(other),
        }),
        Command::Phase { action } => phase(ctl, action),
        Command::Notify { summary, body, app, urgency, icon } => {
            let n =
                NewNotification { app, summary, body: body.unwrap_or_default(), urgency, icon, ..Default::default() };
            ctl.run(Request::Notify(n), |r| match r {
                Response::Notified { id } => id.to_string(),
                other => unexpected(other),
            })
        }
        Command::Notifications { action } => notifications(ctl, action.unwrap_or(NotificationsCmd::List)),
        Command::Config { action } => config(ctl, action),
        Command::Workspaces => ctl.run(Request::Workspaces, |r| match r {
            Response::Workspaces(ws) => show::workspaces(ws),
            other => unexpected(other),
        }),
        Command::Workspace { n } => ctl.run(Request::FocusWorkspace { index: n - 1 }, |_| String::new()),
        Command::Action { name, n } => {
            let action = action(name, n)?;
            let mut c = ctl.connect()?;
            if matches!(action, Action::Screenshot(_)) {
                c.set_timeout(None).map_err(|e| e.to_string())?;
            }
            let response = call(&mut c, Request::Action(action))?;
            if ctl.json {
                print_json(&response);
            }
            Ok(())
        }
        Command::Events { topics } => events(ctl, topics),
        Command::Sysinfo => sysinfo(ctl),
        Command::Theme { phase, format } => theme(ctl, phase, format),
        Command::Wallpaper { phase, minute, scene, time, size, output } => {
            wallpaper(phase, minute, scene, time, size, &output)
        }
        Command::Generate { target, write } => generate(ctl, target, write),
        Command::Doctor => doctor::doctor(ctl),
    }
}

fn phase(ctl: &Ctl, action: Option<PhaseCmd>) -> Res {
    match action {
        None => ctl.run(Request::Appearance, |r| match r {
            Response::Appearance(a) => show::appearance(a),
            other => unexpected(other),
        }),
        Some(PhaseCmd::Set { mode }) => ctl.run(Request::SetMode { mode }, |_| format!("mode: {mode}")),
        Some(PhaseCmd::Next) => {
            let mut c = ctl.connect()?;
            let Response::Appearance(a) = call(&mut c, Request::Appearance)? else {
                return Err("unexpected reply from mojaved".into());
            };
            let next = a.state.dominant().next();
            let response = call(&mut c, Request::SetMode { mode: AppearanceMode::Fixed(next) })?;
            if ctl.json {
                print_json(&response);
            } else {
                println!("mode: {}", next.id());
            }
            Ok(())
        }
        Some(PhaseCmd::Speed { scale }) => ctl.run(Request::SetTimeScale { scale }, |_| {
            if scale == 1.0 { "phase clock: real time".into() } else { format!("phase clock: {scale}× real time") }
        }),
    }
}

fn notifications(ctl: &Ctl, action: NotificationsCmd) -> Res {
    match action {
        NotificationsCmd::List => ctl.run(Request::Notifications, |r| match r {
            Response::Notifications(list) => show::notifications(list, unix_now()),
            other => unexpected(other),
        }),
        NotificationsCmd::Clear => ctl.run(Request::ClearNotifications, |_| "cleared".into()),
        NotificationsCmd::Dismiss { id } => ctl.run(Request::Dismiss { id }, |_| format!("dismissed {id}")),
        NotificationsCmd::Dnd { state } => {
            let enabled = matches!(state, OnOff::On);
            ctl.run(Request::SetDoNotDisturb { enabled }, |_| {
                format!("do not disturb: {}", if enabled { "on" } else { "off" })
            })
        }
    }
}

fn config(ctl: &Ctl, action: ConfigCmd) -> Res {
    let client = ctl.try_connect()?;
    match (action, client) {
        (ConfigCmd::Path, Some(mut c)) => {
            let Response::Status(s) = call(&mut c, Request::Status)? else {
                return Err("unexpected reply from mojaved".into());
            };
            println!("{}", s.config_path);
        }
        (ConfigCmd::Path, None) => println!("{}", paths::config_file().display()),
        (ConfigCmd::Get { key }, Some(mut c)) => {
            let response = call(&mut c, Request::GetConfig { key })?;
            print_config(ctl, &response);
        }
        (ConfigCmd::Get { key }, None) => {
            let config = Config::load(&paths::config_file()).map_err(|e| e.to_string())?;
            let value = match key {
                Some(k) => config.get_key(&k).map_err(|e| e.to_string())?,
                None => config.to_toml(),
            };
            print_config(ctl, &Response::Config { value });
        }
        (ConfigCmd::Set { key, value }, Some(mut c)) => {
            let response = call(&mut c, Request::SetConfig { key: key.clone(), value })?;
            if ctl.json {
                print_json(&response);
            } else if let Response::Config { value } = call(&mut c, Request::GetConfig { key: Some(key.clone()) })? {
                println!("{key} = {value}");
            }
        }
        (ConfigCmd::Set { key, value }, None) => {
            let path = paths::config_file();
            let mut config = Config::load(&path).map_err(|e| e.to_string())?;
            config.set_key(&key, &value).map_err(|e| e.to_string())?;
            config.save(&path).map_err(|e| e.to_string())?;
            if ctl.json {
                print_json(&Response::Ok);
            } else {
                println!("{key} = {}", config.get_key(&key).map_err(|e| e.to_string())?);
            }
        }
        (ConfigCmd::Reload, Some(mut c)) => {
            let response = call(&mut c, Request::ReloadConfig)?;
            if ctl.json {
                print_json(&response);
            } else {
                println!("config reloaded");
            }
        }
        (ConfigCmd::Reload, None) => return Err(ctl.not_running()),
    }
    Ok(())
}

fn print_config(ctl: &Ctl, response: &Response) {
    match response {
        _ if ctl.json => print_json(response),
        Response::Config { value } if value.ends_with('\n') => print!("{value}"),
        Response::Config { value } => println!("{value}"),
        other => eprintln!("mojavectl: {}", unexpected(other)),
    }
}

fn events(ctl: &Ctl, topics: Vec<TopicArg>) -> Res {
    let topics: Vec<Topic> = if topics.is_empty() {
        vec![
            Topic::Appearance,
            Topic::Notifications,
            Topic::Config,
            Topic::Workspaces,
            Topic::System,
            Topic::Actions,
            Topic::Tray,
            Topic::Osd,
        ]
    } else {
        topics.into_iter().map(Topic::from).collect()
    };
    let mut c = ctl.connect()?;
    call(&mut c, Request::Subscribe { topics })?;
    c.set_timeout(None).map_err(|e| e.to_string())?;
    let mut out = io::stdout().lock();
    loop {
        let event = c.next_event().map_err(|e| format!("mojaved: {e}"))?;
        let line =
            if ctl.json { serde_json::to_string(&event).map_err(|e| e.to_string())? } else { show::event(&event) };

        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            return Ok(());
        }
    }
}

fn sysinfo(ctl: &Ctl) -> Res {
    if let Some(mut c) = ctl.try_connect()? {
        let response = call(&mut c, Request::System)?;
        match &response {
            _ if ctl.json => print_json(&response),
            Response::System(s) => println!("{}", show::sysinfo(None, s)),
            other => return Err(unexpected(other)),
        }
        return Ok(());
    }
    let platform = Platform::native();
    let host = platform.system.host();

    platform.system.sample();
    std::thread::sleep(Duration::from_millis(500));
    let sample = platform.system.sample();
    if ctl.json {
        #[derive(Serialize)]
        struct Local<'a> {
            host: &'a mojave_core::system::HostInfo,
            sample: &'a mojave_core::system::SystemSample,
        }
        print_json(&Local { host: &host, sample: &sample });
    } else {
        println!("{}", show::sysinfo(Some(&host), &sample));
    }
    Ok(())
}

fn theme(ctl: &Ctl, phase: Option<Phase>, format: Option<ThemeFormat>) -> Res {
    let format = format.unwrap_or(if ctl.json { ThemeFormat::Json } else { ThemeFormat::Css });
    let mut client = ctl.try_connect()?;
    let config = ctl.config(client.as_mut())?;
    let look = match phase {
        Some(p) => local::fixed(&config, &now(), p),
        None => ctl.current_look(client.as_mut(), &config)?,
    };
    let tokens = look.tokens();
    match format {
        ThemeFormat::Css => print!("{}", tokens.gtk_css()),
        ThemeFormat::Json => {
            let map: serde_json::Map<String, serde_json::Value> =
                tokens.entries().iter().map(|(name, c)| ((*name).to_string(), c.to_hex().into())).collect();
            print_json(&map);
        }
        ThemeFormat::Hex => {
            let width = tokens.entries().iter().map(|(n, _)| n.len()).max().unwrap_or(0);
            for (name, c) in tokens.entries() {
                println!("{name:<width$}  {}", c.to_hex());
            }
        }
    }
    Ok(())
}

fn wallpaper(
    phase: Option<Phase>,
    minute: Option<f64>,
    scene: Option<mojave_core::wallpaper::SceneId>,
    time: f64,
    (w, h): (u32, u32),
    output: &Path,
) -> Res {
    use mojave_core::wallpaper::WallpaperSource;
    use mojave_theme::library::{self, Library};

    if let Some(m) = minute
        && !(0.0..1440.0).contains(&m)
    {
        return Err(format!("--minute must be in 0..1440, got {m}"));
    }
    if !time.is_finite() || time < 0.0 {
        return Err(format!("--time must be a number of seconds, got {time}"));
    }
    let config = Config::load(&paths::config_file()).map_err(|e| e.to_string())?;
    let now = now();
    let look = match (phase, minute) {
        (Some(p), Some(m)) => local::pinned_at(&config, &now, p, m),
        (Some(p), None) => local::fixed(&config, &now, p),
        (None, Some(m)) => local::adaptive_at(&config, &now, m),
        (None, None) => local::at(&config, &now, now.minute_of_day()),
    };
    let env = mojave_theme::wallpaper::Environment::new(look.state, look.sun);
    let source = scene.map_or_else(|| config.wallpaper.source.clone(), WallpaperSource::Scene);
    let shown = match &source {
        WallpaperSource::Scene(id) => {
            mojave_theme::wallpaper::write_png(*id, &env, time, w, h, output)
                .map_err(|e| format!("{}: {e}", output.display()))?;
            id.id().to_owned()
        }
        WallpaperSource::Imported(_) | WallpaperSource::File(_) => {
            let path = match &source {
                WallpaperSource::Imported(id) => {
                    Library::open_default()
                        .get(id)
                        .ok_or_else(|| format!("imported wallpaper {id} is not in the library"))?
                        .path
                }
                WallpaperSource::File(path) => path.clone(),
                WallpaperSource::Scene(_) => unreachable!("scenes are rendered above"),
            };
            let picture = library::decode(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut rgba = Vec::new();
            library::compose(&picture, config.wallpaper.scaling, w, h, &mut rgba);
            mojave_theme::wallpaper::save_png(&rgba, w, h, output).map_err(|e| format!("{}: {e}", output.display()))?;
            format!("{} ({})", path.display(), config.wallpaper.scaling.id())
        }
    };
    println!("wrote {} ({w}x{h}, {shown}, {})", output.display(), show::phase(&look.state));
    Ok(())
}

fn generate(ctl: &Ctl, target: Target, write: bool) -> Res {
    let mut client = ctl.try_connect()?;
    let config = ctl.config(client.as_mut())?;
    let mut tokens = || ctl.current_look(client.as_mut(), &config).map(|l| l.tokens());
    let path = |name: &str| paths::config_dir().join(name);
    let files = match target {
        Target::Bspwm => vec![(path("bspwmrc"), export::bspwmrc(&config, &tokens()?))],
        Target::Sxhkd => vec![(path("sxhkdrc"), export::sxhkdrc(&config))],
        Target::Picom => vec![(path("picom.conf"), export::picom_conf(&config))],
        Target::Xresources => vec![(path("Xresources"), export::xresources(&tokens()?))],
        Target::Alacritty => vec![
            (paths::alacritty_theme(), export::alacritty_theme(&config, &tokens()?)),
            (
                paths::alacritty_config(),
                export::alacritty_config(&paths::alacritty_theme(), &paths::alacritty_user_configs()),
            ),
        ],
    };
    if !write {
        for (_, text) in &files {
            print!("{text}");
        }
        return Ok(());
    }
    for (path, text) in files {
        let io_err = |e: io::Error| format!("{}: {e}", path.display());
        std::fs::create_dir_all(path.parent().expect("inside the config dir")).map_err(io_err)?;
        std::fs::write(&path, text).map_err(io_err)?;
        if matches!(target, Target::Bspwm) {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).map_err(io_err)?;
        }
        println!("wrote {}", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("640x400"), Ok((640, 400)));
        assert!(parse_size("640").is_err());
        assert!(parse_size("0x400").is_err());
    }

    #[test]
    fn actions_map() {
        assert_eq!(action(ActionName::Monocle, None), Ok(Action::ToggleMonocle));
        assert_eq!(action(ActionName::Logout, None), Ok(Action::Logout));
        assert_eq!(action(ActionName::Workspace, Some(3)), Ok(Action::Workspace(3)));
        assert!(action(ActionName::Workspace, None).is_err());
        assert!(action(ActionName::Workspace, Some(0)).is_err());
        assert!(action(ActionName::Launcher, Some(2)).is_err());
    }

    #[test]
    fn parses_phase_and_notify_arguments() {
        let cli = Cli::try_parse_from(["mojavectl", "--json", "phase", "set", "dusk"]).unwrap();
        assert!(cli.json);
        assert!(matches!(
            cli.command,
            Command::Phase { action: Some(PhaseCmd::Set { mode: AppearanceMode::Fixed(Phase::Dusk) }) }
        ));
        let cli = Cli::try_parse_from(["mojavectl", "notify", "hi", "there", "--urgency", "critical"]).unwrap();
        assert!(matches!(cli.command, Command::Notify { urgency: Urgency::Critical, body: Some(_), .. }));
        assert!(Cli::try_parse_from(["mojavectl", "workspace", "0"]).is_err());
    }
}
