use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mojave_core::config::Config;
use mojave_core::ipc::{AppearanceInfo, Event};
use mojave_core::phase::{AppearanceMode, DaySchedule, PhaseState};
use mojave_platform::Platform;
use mojave_theme::Appearance;

use crate::clock::Clock;
use crate::daemon::Daemon;

const REAL_TICK: Duration = Duration::from_secs(30);
const FAST_TICK: Duration = Duration::from_millis(250);

const EVENT_STEP: f32 = 0.02;

const RENDER_STEP: f32 = 0.05;
const RENDER_INTERVAL: Duration = Duration::from_secs(60);
const DEFAULT_SIZE: (u32, u32) = (1920, 1080);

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
    loop {
        let (info, wallpaper) = {
            let st = daemon.lock();
            let a = &st.config.appearance;
            let wallpaper =
                if a.adaptive_wallpaper { Wallpaper::Adaptive } else { Wallpaper::Static(a.wallpaper.clone()) };
            (compute(&st.config, &st.clock), wallpaper)
        };
        if last.as_ref().is_none_or(|l| noticeable(l, &info)) {
            daemon.hub.broadcast(Event::Appearance(info.clone()));
            last = Some(info.clone());
        }
        if let Some(desktop) = desktop.as_mut() {
            desktop.update(&daemon.platform, &info, wallpaper).await;
        }
        let tick = if info.time_scale > 1.0 { FAST_TICK } else { REAL_TICK };
        tokio::select! {
            () = tokio::time::sleep(tick) => {}
            () = daemon.appearance_wake.notified() => {}
        }
    }
}

enum Wallpaper {
    Adaptive,
    Static(Option<PathBuf>),
}

#[derive(Default)]
struct Desktop {
    rendered: Option<(AppearanceInfo, Instant)>,
    static_path: Option<PathBuf>,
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

    async fn update(&mut self, platform: &Platform, info: &AppearanceInfo, wallpaper: Wallpaper) {
        let now = Instant::now();
        let look = self.due(info, now).then(|| Appearance::resolve(info.state, info.sun));
        let job = match wallpaper {
            Wallpaper::Adaptive => {
                self.static_path = None;
                look.map(|look| Job::Render(look, mojave_core::paths::cache_dir().join("wallpaper.png")))
            }
            Wallpaper::Static(Some(path)) if self.static_path.as_ref() != Some(&path) => {
                self.static_path = Some(path.clone());
                Some(Job::Set(path))
            }
            Wallpaper::Static(_) => None,
        };
        if look.is_none() && job.is_none() {
            return;
        }
        if look.is_some() {
            self.rendered = Some((info.clone(), now));
        }
        let platform = platform.clone();
        let _ = tokio::task::spawn_blocking(move || push(&platform, look, job)).await;
    }
}

enum Job {
    Render(Appearance, PathBuf),
    Set(PathBuf),
}

fn push(platform: &Platform, look: Option<Appearance>, job: Option<Job>) {
    if let Some(look) = look {
        let tokens = look.tokens();
        if let Err(e) = platform.wm.set_border_colors(&tokens.border.to_hex(), &tokens.accent.to_hex()) {
            eprintln!("mojaved: border colours: {e}");
        }
    }
    match job {
        Some(Job::Render(look, path)) => {
            let (w, h) = wallpaper_size();
            let tmp = path.with_extension("png.tmp");
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| mojave_theme::wallpaper::write_png(&look, w, h, &tmp))
                .and_then(|()| std::fs::rename(&tmp, &path));
            match written {
                Ok(()) => set_wallpaper(platform, &path),
                Err(e) => eprintln!("mojaved: wallpaper {}: {e}", path.display()),
            }
        }
        Some(Job::Set(path)) => set_wallpaper(platform, &path),
        None => {}
    }
}

fn set_wallpaper(platform: &Platform, path: &Path) {
    if let Err(e) = platform.display.set_wallpaper(path) {
        eprintln!("mojaved: set wallpaper {}: {e}", path.display());
    }
}

fn wallpaper_size() -> (u32, u32) {
    std::env::var("MOJAVE_WALLPAPER_SIZE").ok().and_then(|s| parse_size(&s)).unwrap_or(DEFAULT_SIZE)
}

fn parse_size(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.trim().split_once(['x', 'X'])?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    ((1..=16384).contains(&w) && (1..=16384).contains(&h)).then_some((w, h))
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
    fn sizes() {
        assert_eq!(parse_size("640x400"), Some((640, 400)));
        assert_eq!(parse_size("0x400"), None);
        assert_eq!(parse_size("wide"), None);
    }
}
