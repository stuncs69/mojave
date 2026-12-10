use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mojave_core::config::Config;
use mojave_core::ipc::{AppearanceInfo, Event};
use mojave_core::paths;
use mojave_core::phase::{AppearanceMode, DaySchedule, PhaseState};
use mojave_core::system::Screen;
use mojave_platform::{Platform, PlatformError};
use mojave_theme::{Appearance, export};

use crate::clock::Clock;
use crate::daemon::Daemon;
use crate::wallpaper;

const REAL_TICK: Duration = Duration::from_secs(30);
const FAST_TICK: Duration = Duration::from_millis(250);

const EVENT_STEP: f32 = 0.02;

const RENDER_STEP: f32 = 0.05;
const RENDER_INTERVAL: Duration = Duration::from_secs(60);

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

pub async fn task(daemon: Arc<Daemon>) {
    let mut last: Option<AppearanceInfo> = None;
    let mut desktop = (daemon.platform.name == "freebsd").then(Desktop::default);
    let screen_changed = Arc::new(AtomicBool::new(true));
    if desktop.is_some() {
        watch_screen(&daemon, &screen_changed);
    }
    loop {
        let (info, wallpaper, config) = {
            let st = daemon.lock();
            let a = &st.config.appearance;
            let wallpaper =
                if a.adaptive_wallpaper { Wallpaper::Adaptive } else { Wallpaper::Static(a.wallpaper.clone()) };
            (compute(&st.config, &st.clock), wallpaper, desktop.is_some().then(|| st.config.clone()))
        };
        if last.as_ref().is_none_or(|l| noticeable(l, &info)) {
            daemon.hub.broadcast(Event::Appearance(info.clone()));
            last = Some(info.clone());
        }
        if let (Some(desktop), Some(config)) = (desktop.as_mut(), config) {
            let changed = screen_changed.swap(false, Ordering::Relaxed);
            desktop.update(&daemon.platform, &info, wallpaper, config, changed).await;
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

#[derive(Debug, Clone, PartialEq)]
enum Wallpaper {
    Adaptive,
    Static(Option<PathBuf>),
}

#[derive(Default)]
struct Desktop {
    rendered: Option<(AppearanceInfo, Instant)>,
    shown: Option<(Wallpaper, Screen)>,
    screen: Option<Screen>,
    xterm: Option<String>,
}

impl Desktop {
    fn due(&self, info: &AppearanceInfo, now: Instant) -> bool {
        match &self.rendered {
            None => true,
            Some((last, at)) => {
                last.state.dominant() != info.state.dominant()
                    || (distance(last, info) >= RENDER_STEP && now.duration_since(*at) >= RENDER_INTERVAL)
            }
        }
    }

    fn wallpaper_due(&self, wanted: &Wallpaper, screen: &Screen, look_due: bool) -> bool {
        let same = self.shown.as_ref().is_some_and(|(w, s)| w == wanted && s == screen);
        match wanted {
            Wallpaper::Adaptive => look_due || !same,
            Wallpaper::Static(Some(_)) => !same,
            Wallpaper::Static(None) => false,
        }
    }

    async fn update(
        &mut self,
        platform: &Platform,
        info: &AppearanceInfo,
        wallpaper: Wallpaper,
        config: Config,
        screen_changed: bool,
    ) {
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
        let now = Instant::now();
        let look_due = self.due(info, now);
        let job = match &self.screen {
            Some(screen) if self.wallpaper_due(&wallpaper, screen, look_due) => Some((wallpaper, screen.clone())),
            _ => None,
        };
        if let Some((wanted, screen)) = &job {
            self.shown = Some((wanted.clone(), screen.clone()));
        }
        if !look_due && job.is_none() {
            return;
        }
        if look_due {
            self.rendered = Some((info.clone(), now));
        }
        let look = Appearance::resolve(info.state, info.sun);
        let xterm = look_due
            .then(|| export::xterm_defaults(&config, &look.tokens()))
            .filter(|text| self.xterm.as_ref() != Some(text));
        if let Some(text) = &xterm {
            self.xterm = Some(text.clone());
        }
        let platform = platform.clone();
        let _ = tokio::task::spawn_blocking(move || push(&platform, look, look_due, job, xterm)).await;
    }
}

fn push(platform: &Platform, look: Appearance, borders: bool, job: Option<(Wallpaper, Screen)>, xterm: Option<String>) {
    if borders {
        let tokens = look.tokens();
        if let Err(e) = platform.wm.set_border_colors(&tokens.border.to_hex(), &tokens.accent.to_hex()) {
            eprintln!("mojaved: border colours: {e}");
        }
    }
    if let Some(text) = xterm {
        let path = paths::config_dir().join("app-defaults").join("XTerm");
        if let Err(e) = write_if_changed(&path, &text) {
            eprintln!("mojaved: terminal colours {}: {e}", path.display());
        }
    }
    let result = match job {
        Some((Wallpaper::Adaptive, screen)) => adaptive(platform, &look, &screen),
        Some((Wallpaper::Static(Some(path)), screen)) => picture(platform, &look, &path, &screen),
        Some((Wallpaper::Static(None), _)) | None => Ok(()),
    };
    if let Err(e) = result {
        eprintln!("mojaved: wallpaper: {e}");
    }
}

fn adaptive(platform: &Platform, look: &Appearance, screen: &Screen) -> Result<(), String> {
    let image = wallpaper::adaptive(look, screen);
    platform.display.set_root_image(image.width, image.height, &image.rgba).map_err(|e| e.to_string())?;
    let cache = paths::cache_dir().join("wallpaper.png");
    std::fs::create_dir_all(paths::cache_dir())
        .and_then(|()| mojave_theme::wallpaper::save_png(&image.rgba, image.width, image.height, &cache))
        .map_err(|e| format!("{}: {e}", cache.display()))
}

fn picture(platform: &Platform, look: &Appearance, path: &Path, screen: &Screen) -> Result<(), String> {
    let shown = match wallpaper::read_png(path) {
        Ok(Some(picture)) => {
            let image = wallpaper::zoomed(&picture, screen, look.palette.bg);
            platform.display.set_root_image(image.width, image.height, &image.rgba)
        }
        Ok(None) => platform.display.set_wallpaper(path),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    shown.map_err(|e| format!("{}: {e}", path.display()))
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
    fn small_drifts_are_not_events() {
        let a = info(Phase::Daylight, Phase::Dusk, 0.30, 0.2);
        assert!(!noticeable(&a, &info(Phase::Daylight, Phase::Dusk, 0.31, 0.2)));
        assert!(noticeable(&a, &info(Phase::Daylight, Phase::Dusk, 0.33, 0.2)));
        assert!(noticeable(&a, &info(Phase::Dusk, Phase::Dusk, 0.0, 0.2)));
        assert!(noticeable(&a, &info(Phase::Daylight, Phase::Dusk, 0.30, 0.25)));
    }

    #[test]
    fn wallpaper_render_is_throttled() {
        let t0 = Instant::now();
        let mut d = Desktop::default();
        let a = info(Phase::Daylight, Phase::Dusk, 0.10, 0.2);
        assert!(d.due(&a, t0));
        d.rendered = Some((a, t0));
        let moved = info(Phase::Daylight, Phase::Dusk, 0.20, 0.2);
        assert!(!d.due(&moved, t0 + Duration::from_secs(10)), "too soon");
        assert!(d.due(&moved, t0 + Duration::from_secs(61)));
        assert!(!d.due(&info(Phase::Daylight, Phase::Dusk, 0.12, 0.2), t0 + Duration::from_secs(120)));
        assert!(d.due(&info(Phase::Daylight, Phase::Dusk, 0.6, 0.2), t0 + Duration::from_secs(1)), "phase flip");
    }

    #[test]
    fn wallpaper_follows_selection_and_screen_changes() {
        let mut d = Desktop::default();
        let small = Screen::single(1920, 1080);
        let vm = Screen::single(2358, 1280);
        let photo = Wallpaper::Static(Some("/home/tim/photo.jpg".into()));
        assert!(d.wallpaper_due(&Wallpaper::Adaptive, &small, false), "nothing shown yet");
        d.shown = Some((Wallpaper::Adaptive, small.clone()));
        assert!(!d.wallpaper_due(&Wallpaper::Adaptive, &small, false));
        assert!(d.wallpaper_due(&Wallpaper::Adaptive, &small, true), "the sky moved on");
        assert!(d.wallpaper_due(&Wallpaper::Adaptive, &vm, false), "resolution changed");
        assert!(d.wallpaper_due(&photo, &small, false), "a picture was chosen");
        d.shown = Some((photo.clone(), small.clone()));
        assert!(!d.wallpaper_due(&photo, &small, true), "pictures don't follow the phase");
        assert!(d.wallpaper_due(&photo, &vm, false));
        assert!(d.wallpaper_due(&Wallpaper::Adaptive, &small, false), "back to adaptive");
        assert!(!d.wallpaper_due(&Wallpaper::Static(None), &vm, true), "no picture set: leave the screen alone");
    }

    #[test]
    fn terminal_defaults_are_written_only_when_they_change() {
        let dir = std::env::temp_dir().join(format!("mojaved-xterm-{}", std::process::id()));
        let path = dir.join("app-defaults").join("XTerm");
        write_if_changed(&path, "XTerm*foreground: #ffffff\n").unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        write_if_changed(&path, "XTerm*foreground: #ffffff\n").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), modified);
        write_if_changed(&path, "XTerm*foreground: #000000\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "XTerm*foreground: #000000\n");
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
