use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mojave_core::config::Config;
use mojave_core::ipc::{AppearanceInfo, Event, Request, Response};
use mojave_core::paths;
use mojave_core::phase::{AppearanceMode, DaySchedule, PhaseState};
use mojave_core::system::Screen;
use mojave_core::wallpaper::WallpaperSource;
use mojave_platform::{Platform, PlatformError};
use mojave_theme::library::Library;
use mojave_theme::{Appearance, export};

use crate::clock::Clock;
use crate::daemon::{Caller, Daemon};
use crate::engine::{self, Plan};

const REAL_TICK: Duration = Duration::from_secs(30);
const FAST_TICK: Duration = Duration::from_millis(250);

const EVENT_STEP: f32 = 0.02;

const RENDER_STEP: f32 = 0.05;
const RENDER_INTERVAL: Duration = Duration::from_secs(60);

const IMPORT_RETRY: Duration = Duration::from_secs(60);

pub fn compute(config: &Config, clock: &Clock) -> AppearanceInfo {
    compute_at(config, clock.now(), clock.scale())
}

fn compute_at(config: &Config, unix: f64, time_scale: f64) -> AppearanceInfo {
    let local = mojave_platform::clock::from_unix(unix.floor() as i64);
    let minute = local.minute_of_day() + unix.fract() / 60.0;
    let a = &config.appearance;
    let sched = DaySchedule::for_location(a.location(), &local, f64::from(a.transition_minutes));
    let (state, sun, next) = match a.mode {
        AppearanceMode::Adaptive => (sched.state_at(minute), sched.sun_at(minute), Some(sched.next_change(minute))),
        AppearanceMode::Fixed(p) => (PhaseState::fixed(p), sched.sun_at(sched.representative_minute(p)), None),
    };
    AppearanceInfo { mode: a.mode, state, sun, minute, time_scale, next }
}

fn distance(a: &AppearanceInfo, b: &AppearanceInfo) -> f32 {
    (a.state.t - b.state.t)
        .abs()
        .max((a.sun.elevation - b.sun.elevation).abs())
        .max((a.sun.progress - b.sun.progress).abs())
}

fn noticeable(old: &AppearanceInfo, new: &AppearanceInfo) -> bool {
    old.mode != new.mode
        || old.time_scale != new.time_scale
        || old.state.from != new.state.from
        || old.state.to != new.state.to
        || distance(old, new) >= EVENT_STEP
}

pub fn look_due(last: Option<(&AppearanceInfo, Instant)>, info: &AppearanceInfo, now: Instant) -> bool {
    match last {
        None => true,
        Some((last, at)) => {
            last.state.dominant() != info.state.dominant()
                || (distance(last, info) >= RENDER_STEP && now.duration_since(at) >= RENDER_INTERVAL)
        }
    }
}

pub async fn task(daemon: Arc<Daemon>) {
    let mut last: Option<AppearanceInfo> = None;
    let live = daemon.platform.name == "freebsd" || {
        let p = daemon.platform.clone();
        tokio::task::spawn_blocking(move || p.display.screen().is_ok()).await.unwrap_or(false)
    };
    let mut desktop = live.then(|| Desktop::new(&daemon.platform));
    let screen_changed = Arc::new(AtomicBool::new(true));
    if desktop.is_some() {
        watch_screen(&daemon, &screen_changed);
    }
    loop {
        let (info, config) = {
            let st = daemon.lock();
            (compute(&st.config, &st.clock), desktop.is_some().then(|| st.config.clone()))
        };
        if last.as_ref().is_none_or(|l| noticeable(l, &info)) {
            daemon.hub.broadcast(Event::Appearance(info.clone()));
            last = Some(info.clone());
        }
        if let (Some(desktop), Some(mut config)) = (desktop.as_mut(), config) {
            if let WallpaperSource::File(path) = config.wallpaper.source.clone()
                && let Some(id) = desktop.adopt_legacy(&daemon, &path).await
            {
                config.wallpaper.source = WallpaperSource::Imported(id);
            }
            let changed = screen_changed.swap(false, Ordering::Relaxed);
            desktop.update(&daemon.platform, &info, config, changed).await;
        }
        let tick = if info.time_scale > 1.0 { FAST_TICK } else { REAL_TICK };
        tokio::select! {
            () = tokio::time::sleep(tick) => {}
            () = daemon.appearance_wake.notified() => {}
        }
    }
}

fn watch_screen(daemon: &Arc<Daemon>, changed: &Arc<AtomicBool>) {
    let (daemon, changed) = (daemon.clone(), changed.clone());
    let spawned = std::thread::Builder::new().name("screen-watch".into()).spawn(move || {
        let platform = daemon.platform.clone();
        let result = platform.display.watch_screen(&mut || {
            changed.store(true, Ordering::Relaxed);
            daemon.appearance_wake.notify_one();
        });
        match result {
            Ok(()) | Err(PlatformError::Unsupported(_)) => {}
            Err(e) => eprintln!("mojaved: watching the screen for changes: {e}"),
        }
    });
    if let Err(e) = spawned {
        eprintln!("mojaved: cannot watch the screen for changes: {e}");
    }
}

struct Legacy {
    path: PathBuf,
    id: Option<String>,
    at: Instant,
}

struct Desktop {
    rendered: Option<(AppearanceInfo, Instant)>,
    look: Option<Appearance>,
    screen: Option<Screen>,
    terminal: Option<String>,
    wallpaper: Option<engine::Handle>,
    legacy: Option<Legacy>,
}

impl Desktop {
    fn new(platform: &Platform) -> Desktop {
        Desktop {
            rendered: None,
            look: None,
            screen: None,
            terminal: None,
            wallpaper: engine::spawn(platform.clone()),
            legacy: None,
        }
    }

    fn due(&self, info: &AppearanceInfo, now: Instant) -> bool {
        look_due(self.rendered.as_ref().map(|(last, at)| (last, *at)), info, now)
    }

    async fn adopt_legacy(&mut self, daemon: &Arc<Daemon>, path: &Path) -> Option<String> {
        if let Some(l) = self.legacy.as_ref().filter(|l| l.path == path) {
            match &l.id {
                Some(id) => return Some(id.clone()),
                None if l.at.elapsed() < IMPORT_RETRY => return None,
                None => {}
            }
        }
        let from = path.to_owned();
        let imported = tokio::task::spawn_blocking(move || Library::open_default().import(&from)).await;
        let mut legacy = Legacy { path: path.to_owned(), id: None, at: Instant::now() };
        let found = match imported {
            Ok(Ok(found)) => found,
            Ok(Err(e)) => {
                if self.legacy.as_ref().is_none_or(|l| l.path != path) {
                    eprintln!(
                        "mojaved: wallpaper {} cannot be imported ({e}); using the default scene",
                        path.display()
                    );
                }
                self.legacy = Some(legacy);
                return None;
            }
            Err(_) => return None,
        };
        legacy.id = Some(found.id.clone());
        self.legacy = Some(legacy);
        let value = WallpaperSource::Imported(found.id.clone()).to_string();
        let mut caller = Caller { id: 0, queue: None };
        match daemon.handle(Request::SetConfig { key: "wallpaper.source".into(), value }, &mut caller).await {
            Response::Error { message } => eprintln!("mojaved: saving the imported wallpaper choice: {message}"),
            _ => eprintln!("mojaved: wallpaper {} imported into the library as imported:{}", path.display(), found.id),
        }
        Some(found.id)
    }

    async fn update(&mut self, platform: &Platform, info: &AppearanceInfo, config: Config, screen_changed: bool) {
        if screen_changed || self.screen.is_none() {
            let p = platform.clone();
            self.screen = match tokio::task::spawn_blocking(move || p.display.screen()).await {
                Ok(Ok(screen)) => Some(screen),
                Ok(Err(e)) => {
                    if screen_changed {
                        eprintln!("mojaved: reading the screen layout: {e}");
                    }
                    None
                }
                Err(_) => None,
            };
        }
        if let (Some(engine), Some(screen)) = (&self.wallpaper, &self.screen) {
            engine.send(Plan { wallpaper: config.wallpaper.clone(), info: info.clone(), screen: screen.clone() });
        }
        let now = Instant::now();
        let due = self.due(info, now);
        if due {
            self.rendered = Some((info.clone(), now));
            self.look = Some(Appearance::resolve(info.state, info.sun));
        }
        let Some(look) = self.look else { return };
        let terminal =
            Some(export::alacritty_theme(&config, &look.tokens())).filter(|text| self.terminal.as_ref() != Some(text));
        if let Some(text) = &terminal {
            self.terminal = Some(text.clone());
        }
        if !due && terminal.is_none() {
            return;
        }
        let platform = platform.clone();
        let _ = tokio::task::spawn_blocking(move || push(&platform, due.then_some(look), terminal)).await;
    }
}

fn push(platform: &Platform, borders: Option<Appearance>, terminal: Option<String>) {
    if let Some(look) = borders {
        let tokens = look.tokens();
        if let Err(e) = platform.wm.set_border_colors(&tokens.border.to_hex(), &tokens.accent.to_hex()) {
            eprintln!("mojaved: border colours: {e}");
        }
    }
    if let Some(theme) = terminal {
        let config = export::alacritty_config(&paths::alacritty_theme(), &paths::alacritty_user_configs());
        for (path, text) in [(paths::alacritty_theme(), theme), (paths::alacritty_config(), config)] {
            if let Err(e) = write_if_changed(&path, &text) {
                eprintln!("mojaved: terminal theme {}: {e}", path.display());
            }
        }
    }
}

fn write_if_changed(path: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::phase::{Phase, Sun};

    fn info(from: Phase, to: Phase, t: f32, elevation: f32) -> AppearanceInfo {
        AppearanceInfo {
            mode: AppearanceMode::Adaptive,
            state: PhaseState { from, to, t },
            sun: Sun { elevation, progress: 0.5 },
            minute: 0.0,
            time_scale: 1.0,
            next: None,
        }
    }

    #[test]
    fn fixed_mode_pins_phase_and_has_no_next_change() {
        let mut c = Config::default();
        c.appearance.mode = AppearanceMode::Fixed(Phase::Dusk);
        let i = compute_at(&c, 1_765_000_000.0, 1.0);
        assert_eq!(i.state, PhaseState::fixed(Phase::Dusk));
        assert!(i.next.is_none());
        assert!(i.sun.elevation > 0.0 && i.sun.elevation < 0.5, "low evening sun");

        c.appearance.mode = AppearanceMode::Adaptive;
        let i = compute_at(&c, 1_765_000_000.0, 600.0);
        assert!(i.next.is_some());
        assert_eq!(i.time_scale, 600.0);
    }

    #[test]
    fn the_phase_does_not_depend_on_the_interface_style() {
        let mut c = Config::default();
        let reference = compute_at(&c, 1_765_000_000.0, 1.0);
        for style in mojave_core::UiStyle::ALL {
            c.appearance.style = style;
            assert_eq!(compute_at(&c, 1_765_000_000.0, 1.0), reference, "{style:?}");
        }
    }

    #[test]
    fn small_drifts_are_not_events() {
        let a = info(Phase::Daylight, Phase::Dusk, 0.30, 0.2);
        assert!(!noticeable(&a, &info(Phase::Daylight, Phase::Dusk, 0.31, 0.2)));
        assert!(noticeable(&a, &info(Phase::Daylight, Phase::Dusk, 0.33, 0.2)));
        assert!(noticeable(&a, &info(Phase::Dusk, Phase::Dusk, 0.0, 0.2)));
        assert!(noticeable(&a, &info(Phase::Daylight, Phase::Dusk, 0.30, 0.25)));
    }

    #[test]
    fn look_render_is_throttled() {
        let t0 = Instant::now();
        let a = info(Phase::Daylight, Phase::Dusk, 0.10, 0.2);
        assert!(look_due(None, &a, t0));
        let last = Some((&a, t0));
        let moved = info(Phase::Daylight, Phase::Dusk, 0.20, 0.2);
        assert!(!look_due(last, &moved, t0 + Duration::from_secs(10)), "too soon");
        assert!(look_due(last, &moved, t0 + Duration::from_secs(61)));
        assert!(!look_due(last, &info(Phase::Daylight, Phase::Dusk, 0.12, 0.2), t0 + Duration::from_secs(120)));
        assert!(
            look_due(last, &info(Phase::Daylight, Phase::Dusk, 0.6, 0.2), t0 + Duration::from_secs(1)),
            "phase flip"
        );
    }

    #[test]
    fn terminal_theme_is_written_only_when_it_changes() {
        let dir = std::env::temp_dir().join(format!("mojaved-terminal-{}", std::process::id()));
        let path = dir.join("alacritty").join("phase.toml");
        write_if_changed(&path, "[colors.primary]\nforeground = \"#ffffff\"\n").unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        write_if_changed(&path, "[colors.primary]\nforeground = \"#ffffff\"\n").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), modified);
        write_if_changed(&path, "[colors.primary]\nforeground = \"#000000\"\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[colors.primary]\nforeground = \"#000000\"\n");
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
